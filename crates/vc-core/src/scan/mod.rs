//! Scan pipeline and job queue (PLAN section 4, Indexing): index a root's loose files and zips (one level of nesting)
//! safely and incrementally, embedding each piece of content once.
//!
//! # Pipeline (one scan = one root = one volume)
//! ```text
//! reader (this thread)            decode pool (~half the cores)     inference (1 thread)      writer (1 thread)
//! walk, list zips, identities, -> decode, resample, windows,     -> batches of ~32 windows -> per group: audio +
//! group, read bytes to embed      mel features                      through the encoder       locations + vectors +
//!        |                                                                                    group in one commit,
//!        +-------------------------- group plans (nothing to embed, or waiting) ------------> then the search index
//! ```
//! * Backpressure is by size, not item count: loaded bytes between reader and decode pool are bounded by
//!   [`ScanConfig::byte_budget`] (a file larger than the budget decodes alone) and feature windows between decode and
//!   inference by [`ScanConfig::window_budget`] (each decoded track holds up to 24 windows).
//! * **Plan (cheap):** the walk lists folders without following symlinks / junctions / mount points and drops junk
//!   silently. A loose file whose `(size, mtime)` matches its location is not read; a zip whose `(size, mtime)` matches
//!   its last *completed* scan is not opened (unless something embedded inside it lacks vectors for the model, e.g. a
//!   demoted song's versions or a new model). Zip entries carry `(size, CRC32)` in the central directory; inner zips
//!   are spooled only when their own entry `(size, CRC32)` changed. New or changed loose files are read once (bytes
//!   kept only if they must be embedded; song versions are only hashed).
//! * **Embed:** only `Main` of a song, every take and every single, and only content with no vectors for the model
//!   that no other location of this scan already scheduled: identical audio found as a loose file, a zip entry and a
//!   nested entry is decoded once and gets three locations.
//! * **Commit:** each group (song / takes / single) is one store transaction once its members are embedded; a zip is
//!   marked complete only after all its groups (and inner zips) committed without transient errors, so a cancelled or
//!   interrupted zip is re-read next time. After each commit the [`SharedIndex`] is updated through its serialized
//!   updater (vectors, then a catalog delta for every member of the upserted group and any audio a re-pointed
//!   location held before), so search works during a scan.
//! * **Prune:** only after the whole root was walked and committed: [`Store::finish_root_scan`], then the root's
//!   *current* availability decides ([`RootState::availability`]): online and present prunes what the scan did not
//!   see; a vanished root on an online volume is [`ScanOutcome::RootMissing`] (ask the user; nothing deleted); offline
//!   or a look-alike volume not confirmed yet keeps everything. Cancel or a fatal error never prunes.
//! * **Re-index / re-plan (VC-21):** a scan embeds whatever lacks vectors for the embedder's model, so a scan with a
//!   new model *is* the re-index of a root (unchanged zips are re-opened when something inside lacks vectors, song
//!   versions are never embedded) and an interrupted one resumes from what was committed. A root last grouped with an
//!   older [`RULES_VERSION`] is re-planned: unchanged zips are opened and unchanged groups committed again, without
//!   re-embedding. A completed scan records the model and rules version in the root's index state.
//! * **Errors:** per file / entry / zip / folder into the store's scan errors (junk is never an error). Errors found in
//!   a zip are filed under it and kept while it is skipped as unchanged. Every error path marks what was stored there
//!   as seen, so a file that merely failed to read is never pruned.
//!
//! # Queue
//! [`ScanQueue`] owns a worker thread: one scan at a time, others wait in order, the same root is never queued twice;
//! cancel stops after the current items (nothing half-written: groups are atomic); closing mid-scan is safe and the
//! next scan resumes cheaply through skip-unchanged. Events ([`ScanEvent`]) carry queue snapshots, progress
//! (throttled to at most 10 per second) and a [`ScanReport`] per finished scan.
//!
//! # Garbage collection
//! Audio left without locations is collected by the prune of the root that orphaned it (scoped, see `store`), never by
//! a scan of another root. [`Store::gc_orphans`] (global) is **not** run automatically: an audio that a cancelled scan
//! re-pointed away from waits for that root's next completed prune, which keeps its vectors if the content merely
//! moved. It is a maintenance call for the CLI.

mod budget;
mod pipeline;
mod plan;
mod progress;
mod queue;
mod reader;
#[cfg(test)]
mod smoke;
#[cfg(test)]
mod tests;
mod writer;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::archive::Spool;
use crate::archive::grouping::RULES_VERSION;
use crate::audio::AudioOptions;
use crate::model::{AudioEncoder, MelExtractor, ModelError};
use crate::search::SharedIndex;
use crate::store::{RootAvailability, RootId, Store};
use crate::volumes::{RootState, VolumeProvider, root_status, suppress_error_dialogs};

pub use progress::{ScanPhase, ScanProgress};
pub use queue::{Enqueued, MissingRoot, QueueSnapshot, ResolveMissingError, ScanEvent, ScanQueue};

/// Windows per inference run (fastest on DirectML in VC-04's measurements).
pub const DEFAULT_BATCH_WINDOWS: usize = 32;
/// Feature windows in flight between the decode pool and the inference thread.
pub const DEFAULT_WINDOW_BUDGET: usize = 64;
/// Loaded audio bytes in flight between the reader and the decode pool.
pub const DEFAULT_BYTE_BUDGET: u64 = 512 << 20;

/// The audio encoder as the scan uses it: features in, L2-normalised 512-dim rows out. Implemented by
/// [`ClapAudioEmbedder`]; tests use a deterministic fake.
pub trait AudioEmbedder: Send {
    /// Model id recorded with every vector (vectors of different models are never mixed). Read once per scan, after
    /// [`AudioEmbedder::begin_scan`].
    fn model_id(&self) -> &str;
    /// Called by every scan once it holds the encoder, before it reads [`AudioEmbedder::model_id`]: an encoder that
    /// follows the app's model (re-index to a new model, VC-21) switches here. An error fails the scan. Default:
    /// nothing.
    fn begin_scan(&mut self) -> Result<(), ModelError> {
        Ok(())
    }
    /// The device inference runs on, for display (it can change after a DirectML failure).
    fn device(&self) -> String;
    /// Embeds `features.len() / FEATURE_LEN` feature matrices ([`crate::model::FEATURE_LEN`] floats each, back to
    /// back) in one run; returns one row per matrix.
    fn embed(&mut self, features: &[f32]) -> Result<Vec<Vec<f32>>, ModelError>;
}

/// [`AudioEmbedder`] over the ONNX [`AudioEncoder`].
#[derive(Debug)]
pub struct ClapAudioEmbedder {
    encoder: AudioEncoder,
    model_id: String,
}

impl ClapAudioEmbedder {
    /// Wraps a loaded encoder; `model_id` names the model and revision (e.g. `xenova-clap-htsat-unfused@<rev>`).
    pub fn new(encoder: AudioEncoder, model_id: impl Into<String>) -> Self {
        Self {
            encoder,
            model_id: model_id.into(),
        }
    }

    /// The encoder back.
    pub fn into_inner(self) -> AudioEncoder {
        self.encoder
    }
}

impl AudioEmbedder for ClapAudioEmbedder {
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn device(&self) -> String {
        self.encoder.device().to_string()
    }

    fn embed(&mut self, features: &[f32]) -> Result<Vec<Vec<f32>>, ModelError> {
        let e = self.encoder.embed_features(features)?;
        Ok(e.rows().map(<[f32]>::to_vec).collect())
    }
}

/// Tuning of the pipeline.
#[derive(Debug, Clone)]
pub struct ScanConfig {
    /// Decode / feature threads (default: half the cores, at least 1).
    pub decode_threads: usize,
    /// Windows per inference run.
    pub batch_windows: usize,
    /// Feature windows in flight (see the module docs).
    pub window_budget: usize,
    /// Loaded bytes in flight (see the module docs).
    pub byte_budget: u64,
    /// Decoding and windowing options (input / duration limits, window layout).
    pub audio: AudioOptions,
    /// Minimum time between progress events.
    pub progress_interval: Duration,
}

impl Default for ScanConfig {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        Self {
            decode_threads: (cores / 2).max(1),
            batch_windows: DEFAULT_BATCH_WINDOWS,
            window_budget: DEFAULT_WINDOW_BUDGET,
            byte_budget: DEFAULT_BYTE_BUDGET,
            audio: AudioOptions::default(),
            progress_interval: Duration::from_millis(100),
        }
    }
}

/// Everything a scan needs. Cheap to share: the queue keeps one for its lifetime.
pub struct ScanContext {
    /// The library database (each scan opens its own connection; WAL lets the app keep reading).
    pub db_path: PathBuf,
    /// Volume detection.
    pub volumes: Arc<dyn VolumeProvider>,
    /// The audio encoder. Locked by a scan for its whole duration.
    pub embedder: Arc<Mutex<Box<dyn AudioEmbedder>>>,
    /// The app's search index, updated as tracks are committed (`None`: no live index, e.g. the CLI).
    pub index: Option<Arc<SharedIndex>>,
    /// Where inner zips are spooled (internal drive, never the library).
    pub spool: Spool,
    /// Pipeline tuning.
    pub config: ScanConfig,
}

impl std::fmt::Debug for ScanContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScanContext")
            .field("db_path", &self.db_path)
            .field("spool", &self.spool)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// What pruning did at the end of a completed scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PruneOutcome {
    /// Rows the scan did not see were removed.
    Pruned {
        /// Locations removed.
        locations_removed: usize,
        /// Zips (on-disk and inner) removed.
        containers_removed: usize,
        /// Audio collected with its vectors.
        audio_deleted: usize,
        /// Groups deleted.
        groups_deleted: usize,
    },
    /// Nothing was removed because the root is not fully available right now (offline, missing, or a look-alike
    /// volume awaiting confirmation).
    Skipped(RootAvailability),
}

/// How a scan ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanOutcome {
    /// The whole root was walked and committed.
    Completed {
        /// What pruning did.
        prune: PruneOutcome,
    },
    /// Cancelled: what was committed stays, nothing was pruned; the next scan resumes cheaply.
    Cancelled,
    /// The volume is online but the root folder is gone: ask the user (remove the root, or keep it). Nothing changed.
    RootMissing {
        /// Where the folder was expected.
        path: PathBuf,
    },
    /// The root's volume is offline or unreadable: nothing changed.
    Offline,
    /// The scan could not run or stopped on a fatal error (database, model missing, unknown root).
    Failed {
        /// What went wrong.
        error: String,
    },
}

/// The result of one scan.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanReport {
    /// The root.
    pub root_id: RootId,
    /// How it ended.
    pub outcome: ScanOutcome,
    /// Final counters.
    pub progress: ScanProgress,
    /// Wall time.
    pub elapsed: Duration,
    /// Set when the root's folder was found missing on an online volume (at the start, or at the end so nothing was
    /// pruned): the user must decide ([`ScanQueue::resolve_missing_root`]).
    pub missing_path: Option<PathBuf>,
}

fn report(tracker: &progress::Tracker<'_>, started: Instant, outcome: ScanOutcome) -> ScanReport {
    tracker.update(|p| {
        p.phase = ScanPhase::Done;
        p.current = None;
    });
    tracker.flush();
    let progress = tracker.snapshot();
    let missing_path = match &outcome {
        ScanOutcome::RootMissing { path } => Some(path.clone()),
        _ => None,
    };
    ScanReport {
        root_id: progress.root_id,
        outcome,
        progress,
        elapsed: started.elapsed(),
        missing_path,
    }
}

/// Scans one root synchronously on the calling thread (which becomes the reader; the pipeline threads are scoped to
/// this call). Progress goes to `on_progress` (throttled by [`ScanConfig::progress_interval`]); setting `cancel`
/// stops after the items in flight. Never panics on bad input; every outcome is in the report.
pub fn scan_root(
    ctx: &ScanContext,
    root_id: RootId,
    cancel: &AtomicBool,
    on_progress: &(dyn Fn(&ScanProgress) + Sync),
) -> ScanReport {
    let started = Instant::now();
    let tracker = progress::Tracker::new(root_id, ctx.config.progress_interval, on_progress);
    suppress_error_dialogs();
    let failed = |tracker: &progress::Tracker<'_>, error: String| {
        report(tracker, started, ScanOutcome::Failed { error })
    };

    let store = match Store::open(&ctx.db_path) {
        Ok(s) => s,
        Err(e) => return failed(&tracker, format!("cannot open the library: {e}")),
    };
    let path = match root_status(&store, ctx.volumes.as_ref(), root_id) {
        Err(e) => return failed(&tracker, e.to_string()),
        Ok(None) => return failed(&tracker, format!("root {} does not exist", root_id.0)),
        Ok(Some(status)) => match status.state {
            RootState::Online { path } | RootState::Unconfirmed { path, .. } => path,
            RootState::Missing { path } => {
                return report(&tracker, started, ScanOutcome::RootMissing { path });
            }
            RootState::Offline | RootState::Unreadable { .. } => {
                return report(&tracker, started, ScanOutcome::Offline);
            }
        },
    };

    let mut embedder = ctx.embedder.lock().unwrap_or_else(|p| p.into_inner());
    if let Err(e) = embedder.begin_scan() {
        return failed(&tracker, format!("the audio encoder is not available: {e}"));
    }
    let model_id = embedder.model_id().to_owned();
    // Grouped with older rules (or before they were tracked): re-plan every group this time.
    let replan = match store.root_index_state(root_id) {
        Ok(state) => state.is_none_or(|s| s.rules_version < RULES_VERSION),
        Err(e) => return failed(&tracker, format!("database error: {e}")),
    };
    let generation = match store
        .begin_generation()
        .and_then(|g| store.clear_loose_scan_errors(root_id).map(|_| g))
    {
        Ok(g) => g,
        Err(e) => return failed(&tracker, format!("database error: {e}")),
    };
    let sh = plan::ScanShared::new(
        store,
        root_id,
        generation,
        model_id,
        &ctx.config,
        tracker,
        cancel,
    )
    .with_replan(replan);
    let mel = MelExtractor::new();
    let index = ctx.index.as_deref();
    let threads = ctx.config.decode_threads.max(1);
    let (to_decode, decode_rx) = mpsc::sync_channel(threads * 2);
    let decode_rx = Mutex::new(decode_rx);
    let bytes = budget::Budget::new(ctx.config.byte_budget);
    let windows = budget::Budget::new(ctx.config.window_budget as u64);
    std::thread::scope(|scope| {
        let (to_writer, writer_rx) = mpsc::channel();
        let (to_embed, embed_rx) = mpsc::channel();
        let sh = &sh;
        scope.spawn(move || writer::Writer::new(sh, index).run(writer_rx));
        let embedder: &mut dyn AudioEmbedder = &mut **embedder;
        let inference_writer = to_writer.clone();
        scope.spawn(move || pipeline::inference_worker(sh, embed_rx, inference_writer, embedder));
        for _ in 0..threads {
            let (to_embed, to_writer) = (to_embed.clone(), to_writer.clone());
            let (decode_rx, windows, mel) = (&decode_rx, &windows, &mel);
            scope.spawn(move || {
                pipeline::decode_worker(sh, decode_rx, to_embed, to_writer, windows, mel);
            });
        }
        drop(to_embed);
        reader::Reader::new(sh, path, &ctx.spool, to_writer, to_decode, bytes).run();
    });

    if let Some(error) = sh.fatal() {
        return failed(&sh.tracker, error);
    }
    if sh.user_cancelled() {
        return report(&sh.tracker, started, ScanOutcome::Cancelled);
    }
    sh.tracker.update(|p| p.phase = ScanPhase::Pruning);
    sh.tracker.flush();
    let store = sh.store();
    // Every embedded track the walk reached now has vectors for the model (or a recorded error), grouped with the
    // current rules: the root is done for this model (re-index) and rules version (re-plan).
    let finished = store
        .finish_root_scan(root_id, generation)
        .and_then(|()| store.set_root_scanned(root_id, plan::unix_now()))
        .and_then(|()| {
            store.set_root_indexed(root_id, &sh.model_id, RULES_VERSION, plan::unix_now())
        });
    if let Err(e) = finished {
        drop(store);
        return failed(&sh.tracker, format!("database error: {e}"));
    }
    // Availability *now*: the drive may have gone or the folder vanished while scanning.
    let (availability, missing_path) = match root_status(&store, ctx.volumes.as_ref(), root_id) {
        Ok(Some(status)) => {
            let missing = match &status.state {
                RootState::Missing { path } => Some(path.clone()),
                _ => None,
            };
            (status.state.availability(), missing)
        }
        Ok(None) => (RootAvailability::RootMissing, None),
        Err(_) => (RootAvailability::VolumeOffline, None),
    };
    let prune = if availability == RootAvailability::Available {
        match store.prune_unseen(root_id, generation, availability) {
            Ok(r) => {
                if let Some(index) = index {
                    let _ = index.commit_gc(&store, &r.gc);
                }
                PruneOutcome::Pruned {
                    locations_removed: r.locations_removed,
                    containers_removed: r.containers_removed,
                    audio_deleted: r.gc.audio_deleted,
                    groups_deleted: r.gc.groups_deleted,
                }
            }
            Err(e) => {
                drop(store);
                return failed(&sh.tracker, format!("database error: {e}"));
            }
        }
    } else {
        PruneOutcome::Skipped(availability)
    };
    drop(store);
    let mut done = report(&sh.tracker, started, ScanOutcome::Completed { prune });
    done.missing_path = missing_path;
    done
}

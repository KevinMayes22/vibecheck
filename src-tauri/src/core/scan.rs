//! Scans: the queue wiring, the audio encoder (loaded by the first batch that needs it, never at startup or for a
//! scan that embeds nothing, and dropped when the queue runs dry), and what the scan commands do. Removing a root and confirming a missing one go through the queue so it never keeps a root
//! the library no longer has.
//!
//! # Locks
//! The queue's listener (`on_scan_event`) runs on the scan worker thread and only takes the roots cache, the host
//! and side connections; it never takes `store`, so queue calls made while holding `store` cannot deadlock with it.

use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use vc_core::archive::Spool;
use vc_core::model::{AudioEncoder, ModelError, ModelFiles};
use vc_core::scan::{
    AudioEmbedder, ClapAudioEmbedder, Enqueued, ResolveMissingError, ScanConfig, ScanContext,
    ScanEvent, ScanOutcome, ScanQueue, ScanReport,
};
use vc_core::store::RootId;
use vc_core::volumes::RootState;

use super::{Core, lock, read, spawn_named};
use crate::dto::{AppError, EnqueuedDto, ScanQueueDto};
use crate::events::{
    AppEvent, LibraryChange, LibraryChanged, ScanFinished, ScanProgress,
    ScanQueue as ScanQueueEvent,
};

/// How often (at most) a running scan tells the UI that new tracks are searchable.
const SCAN_REFRESH_EVERY: Duration = Duration::from_secs(5);

/// How long removing a root waits for its running scan to stop.
const STOP_WAIT: Duration = Duration::from_secs(30);

/// Keeps scans of some roots from being queued while they are removed or merged (see [`Core::begin_removal`]).
pub(crate) struct RemovalGuard<'a> {
    core: &'a Core,
    roots: Vec<RootId>,
}

impl Drop for RemovalGuard<'_> {
    fn drop(&mut self) {
        let mut removing = lock(&self.core.removing);
        for root in &self.roots {
            removing.remove(root);
        }
    }
}

/// The scan queue's encoder. Each scan starts by following the app's scan model ([`Core::scan_model_id`]: the
/// update being re-indexed to once it is downloaded, else the active model; VC-21); the audio graph is built the first
/// time a batch needs it and kept until the queue runs dry, the device setting changes or the scan model changes.
struct LazyEmbedder {
    core: Weak<Core>,
    slot: Arc<Mutex<Option<ClapAudioEmbedder>>>,
    model_id: String,
}

impl AudioEmbedder for LazyEmbedder {
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn begin_scan(&mut self) -> Result<(), ModelError> {
        let core = self
            .core
            .upgrade()
            .ok_or_else(|| ModelError::Runtime("the app is closing".to_owned()))?;
        let model = core.scan_model_id();
        // Cheap (sizes and verification records); the encoder itself is built by the first batch that needs it.
        if !core.models.ready_dir(&model).is_ok_and(|d| d.is_some()) {
            return Err(ModelError::Runtime(format!(
                "the model {model} is not installed"
            )));
        }
        let mut slot = lock(&self.slot);
        if slot.as_ref().is_some_and(|e| e.model_id() != model) {
            *slot = None;
        }
        if model != self.model_id {
            tracing::info!(from = %self.model_id, to = %model, "scans now embed with another model");
            self.model_id = model;
        }
        Ok(())
    }

    fn device(&self) -> String {
        lock(&self.slot)
            .as_ref()
            .map_or_else(|| "not loaded".to_owned(), AudioEmbedder::device)
    }

    fn embed(&mut self, features: &[f32]) -> Result<Vec<Vec<f32>>, ModelError> {
        let mut slot = lock(&self.slot);
        if slot.is_none() {
            let core = self
                .core
                .upgrade()
                .ok_or_else(|| ModelError::Runtime("the app is closing".to_owned()))?;
            *slot = Some(
                core.build_audio_embedder(&self.model_id)
                    .map_err(|e| ModelError::Runtime(e.to_string()))?,
            );
        }
        match slot.as_mut() {
            Some(embedder) => embedder.embed(features),
            None => Err(ModelError::Runtime(
                "the audio encoder is not loaded".to_owned(),
            )),
        }
    }
}

impl Core {
    /// Creates the scan queue (one worker thread; it clears spool files a crash left behind). Called once by
    /// [`Core::new`].
    pub(crate) fn start_scan_queue(self: &Arc<Self>) {
        let embedder: Box<dyn AudioEmbedder> = Box::new(LazyEmbedder {
            core: Arc::downgrade(self),
            slot: Arc::clone(&self.audio),
            model_id: self.active_model_id(),
        });
        let ctx = ScanContext {
            db_path: self.paths.database(),
            volumes: Arc::clone(&self.volumes),
            embedder: Arc::new(Mutex::new(embedder)),
            index: Some(Arc::clone(&self.index)),
            spool: Spool::new(self.paths.spool()),
            config: ScanConfig::default(),
        };
        let weak = Arc::downgrade(self);
        let queue = ScanQueue::start(ctx, move |event| {
            if let Some(core) = weak.upgrade() {
                core.on_scan_event(event);
            }
        });
        // `set` only fails if called twice; the first queue stays.
        let _ = self.scan.set(queue);
    }

    pub(crate) fn queue(&self) -> Result<&ScanQueue, AppError> {
        self.scan
            .get()
            .ok_or_else(|| AppError::other("the scan queue is not running"))
    }

    // ---- the audio encoder ----------------------------------------------------------------------------------------

    /// Builds the audio encoder of `model_id` on the preferred device. `NoModel` unless the model is fully installed.
    fn build_audio_embedder(&self, model_id: &str) -> Result<ClapAudioEmbedder, AppError> {
        let dir = self.models.ready_dir(model_id)?.ok_or(AppError::NoModel)?;
        let files = ModelFiles::in_dir(&dir);
        if !files.missing().is_empty() {
            return Err(AppError::NoModel);
        }
        files.check_preprocessor()?;
        let preference = lock(&self.settings).device.into();
        let started = Instant::now();
        let encoder = AudioEncoder::load(&files.audio, preference)?;
        tracing::info!(
            device = %encoder.device(),
            ms = started.elapsed().as_millis() as u64,
            "audio encoder loaded"
        );
        Ok(ClapAudioEmbedder::new(encoder, model_id))
    }

    /// `NoModel` unless the model scans embed with is installed. Cheap (file sizes and verification records): the
    /// encoder itself is only loaded by the first batch that needs it.
    pub(crate) fn check_scan_model(&self) -> Result<(), AppError> {
        self.models
            .ready_dir(&self.scan_model_id())?
            .map(|_| ())
            .ok_or(AppError::NoModel)
    }

    /// Frees the audio encoder (and its GPU memory); the next batch that needs it builds it again (on the current
    /// device, for the current scan model).
    pub(crate) fn drop_audio_encoder(&self) {
        *lock(&self.audio) = None;
    }

    // ---- commands -------------------------------------------------------------------------------------------------

    /// Queues a scan of `root_id` (the Re-scan button). A scan of an unconfirmed look-alike drive reads but never
    /// prunes.
    pub fn scan_root(&self, root_id: i64) -> Result<EnqueuedDto, AppError> {
        self.ensure_roots_loaded()?;
        if !read(&self.roots)
            .statuses
            .iter()
            .any(|s| s.root.id.0 == root_id)
        {
            return Err(AppError::not_found("root"));
        }
        self.check_scan_model()?;
        lock(&self.paused_roots).remove(&RootId(root_id));
        Ok(self.enqueue_scan(RootId(root_id))?.into())
    }

    /// Queues every root whose files can be read now; returns how many were added to the queue.
    pub fn scan_all(&self) -> Result<u32, AppError> {
        Ok(u32::try_from(self.queue_available_roots()?.len()).unwrap_or(u32::MAX))
    }

    /// Queues a scan of every readable root (not those being removed); returns the roots that were added.
    fn queue_available_roots(&self) -> Result<Vec<RootId>, AppError> {
        self.ensure_roots_loaded()?;
        let mut ids: Vec<RootId> = self.available_root_ids().into_iter().collect();
        ids.sort_by_key(|r| r.0);
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.check_scan_model()?;
        lock(&self.paused_roots).clear();
        let mut queued = Vec::new();
        for id in ids {
            if self.enqueue_scan(id).is_ok_and(|e| e == Enqueued::Queued) {
                queued.push(id);
            }
        }
        Ok(queued)
    }

    /// The one way a scan is queued: refused while the root is being removed or merged into another one, so a scan
    /// cannot start for a root that is about to disappear.
    pub(crate) fn enqueue_scan(&self, root: RootId) -> Result<Enqueued, AppError> {
        let removing = lock(&self.removing);
        if removing.contains(&root) {
            return Err(AppError::not_found("root"));
        }
        Ok(self.queue()?.enqueue(root))
    }

    /// Marks `roots` as going away until the guard drops: no scan of them can be queued meanwhile.
    pub(crate) fn begin_removal(&self, roots: &[RootId]) -> RemovalGuard<'_> {
        lock(&self.removing).extend(roots.iter().copied());
        RemovalGuard {
            core: self,
            roots: roots.to_vec(),
        }
    }

    // ---- automatic re-scans ---------------------------------------------------------------------------------------

    /// Startup: re-scan the online roots when the setting is on and the model is installed. Runs after the engine load
    /// so the first search is not slowed by a scan starting.
    pub(crate) fn auto_rescan(&self) {
        if !self.settings().auto_rescan {
            tracing::info!("startup re-scan is off");
            return;
        }
        match self.queue_available_roots() {
            Ok(queued) => {
                let now = Instant::now();
                let mut gate = lock(&self.rescan);
                for root in &queued {
                    gate.queued(*root, now);
                }
                tracing::info!(queued = queued.len(), "startup re-scan queued");
            }
            Err(AppError::NoModel) => {
                tracing::info!("startup re-scan skipped: no model installed");
            }
            Err(e) => tracing::warn!(error = %e, "cannot queue the startup re-scan"),
        }
    }

    /// A root's drive reconnected: after it has stayed online for the settle time, queue one re-scan (auto-rescan on or a model update accepted, not
    /// already queued or running, none queued for it within the cooldown). A drive that flaps costs one scan.
    pub(crate) fn schedule_reconnect_rescan(self: &Arc<Self>, root: RootId) {
        if !self.background_index_work_allowed() {
            return;
        }
        let (token, settle) = {
            let mut gate = lock(&self.rescan);
            (gate.online(root), gate.settle)
        };
        let weak = Arc::downgrade(self);
        spawn_named("vc-rescan-settle", move || {
            std::thread::sleep(settle);
            if let Some(core) = weak.upgrade() {
                core.reconnect_rescan(root, token);
            }
        });
    }

    fn reconnect_rescan(&self, root: RootId, token: u64) {
        if !self.background_index_work_allowed()
            || !lock(&self.rescan).due(root, token, Instant::now())
        {
            return;
        }
        if !self.available_root_ids().contains(&root) {
            return;
        }
        let queued = self
            .check_scan_model()
            .and_then(|()| self.enqueue_scan(root));
        match queued {
            Ok(outcome) => {
                lock(&self.rescan).queued(root, Instant::now());
                tracing::info!(root = root.0, ?outcome, "re-scan after drive reconnect");
            }
            Err(AppError::NoModel) => {
                tracing::info!(
                    root = root.0,
                    "re-scan after reconnect skipped: no model installed"
                );
            }
            Err(e) => tracing::warn!(root = root.0, error = %e, "cannot queue the re-scan"),
        }
    }

    /// The folder of `root` is gone from a connected drive (found by the drive watcher): raise the same question a
    /// scan that finds it missing raises.
    pub(crate) fn note_missing_root(&self, root: RootId, path: std::path::PathBuf) {
        match self.queue() {
            Ok(queue) => {
                queue.note_missing_root(root, path);
            }
            Err(e) => tracing::warn!(error = %e, "cannot raise the missing-folder question"),
        }
    }

    /// The drive or folder state changed under a pending missing-folder question: it no longer applies.
    pub(crate) fn clear_missing_prompt(&self, root: RootId) {
        let Ok(queue) = self.queue() else { return };
        if queue
            .snapshot()
            .awaiting_confirmation
            .iter()
            .any(|m| m.root_id == root)
        {
            // Decided meanwhile is fine too: nothing left to clear.
            let _ = queue.resolve_missing_root(root, false);
        }
    }

    /// Cancels the scan of a root (queued or running). Returns whether anything was cancelled. Background re-index /
    /// re-plan work leaves the root alone until it is scanned again by hand (or the next start).
    pub fn scan_cancel(&self, root_id: i64) -> Result<bool, AppError> {
        lock(&self.paused_roots).insert(RootId(root_id));
        Ok(self.queue()?.cancel(RootId(root_id)))
    }

    /// Empties the queue and cancels the running scan (and pauses background re-index work for every root, as
    /// [`Core::scan_cancel`]).
    pub fn scan_cancel_all(&self) -> Result<(), AppError> {
        let queue = self.queue()?;
        let snapshot = queue.snapshot();
        lock(&self.paused_roots).extend(snapshot.running.into_iter().chain(snapshot.pending));
        queue.cancel_all();
        Ok(())
    }

    /// The queue as it is now.
    pub fn scan_queue(&self) -> Result<ScanQueueDto, AppError> {
        Ok((&self.queue()?.snapshot()).into())
    }

    /// "Keep it" on the missing-folder prompt: nothing is deleted; the root stays with its tracks.
    pub fn root_keep_missing(&self, root_id: i64) -> Result<(), AppError> {
        match self.queue()?.resolve_missing_root(RootId(root_id), false) {
            // Not awaiting a decision (the prompt came from the drive watcher): nothing to clear.
            Ok(_) | Err(ResolveMissingError::NotAwaiting) => Ok(()),
            Err(e) => Err(resolve_error(e)),
        }
    }

    /// Takes `root` out of the scan queue before it is deleted: a queued scan is dropped, a running one is stopped
    /// (and waited for, so it cannot write locations for a root that no longer exists), and a pending missing-root
    /// decision is cleared.
    pub(crate) fn detach_root_from_queue(&self, root: RootId) -> Result<(), AppError> {
        let queue = self.queue()?;
        queue.cancel(root);
        let deadline = Instant::now() + STOP_WAIT;
        while queue.snapshot().running == Some(root) {
            if Instant::now() >= deadline {
                return Err(AppError::other(
                    "a scan of this folder is still stopping; try again in a moment",
                ));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if queue
            .snapshot()
            .awaiting_confirmation
            .iter()
            .any(|m| m.root_id == root)
        {
            queue
                .resolve_missing_root(root, false)
                .map_err(resolve_error)?;
        }
        Ok(())
    }

    /// The one way a root whose folder vanished is removed after the user confirmed: the queue re-checks that the
    /// folder is still missing, deletes the root and its tracks only it held, and updates the search index.
    pub(crate) fn remove_missing_root(
        &self,
        root: RootId,
        path: std::path::PathBuf,
    ) -> Result<(), AppError> {
        let queue = self.queue()?;
        // Registers the decision when the queue did not find the root missing itself (the drive watcher did).
        queue.note_missing_root(root, path);
        let report = queue
            .resolve_missing_root(root, true)
            .map_err(resolve_error)?;
        if let Some(report) = report {
            tracing::info!(
                root = root.0,
                audio_deleted = report.audio_deleted,
                "missing root removed"
            );
        }
        Ok(())
    }

    // ---- queue events ---------------------------------------------------------------------------------------------

    /// Forwards a queue event to the UI; a finished scan also refreshes the roots and, if the index fell behind the
    /// store, schedules a full reload.
    fn on_scan_event(self: &Arc<Self>, event: ScanEvent) {
        match event {
            ScanEvent::Queue(snapshot) => self.emit(AppEvent::ScanQueue(ScanQueueEvent {
                queue: (&snapshot).into(),
            })),
            ScanEvent::Progress(progress) => {
                self.announce_new_tracks(&progress);
                self.emit(AppEvent::ScanProgress(ScanProgress {
                    progress: (&progress).into(),
                }));
            }
            ScanEvent::Finished(report) => self.on_scan_finished(&report),
        }
    }

    /// Search works during a scan, so the UI is told now and then (not per file) that more tracks are searchable and
    /// the results on screen should be re-run.
    fn announce_new_tracks(&self, progress: &vc_core::scan::ScanProgress) {
        let now = Instant::now();
        {
            let mut last = lock(&self.scan_refresh);
            if !announce_due(*last, now, progress.root_id, progress.embedded) {
                return;
            }
            *last = Some((now, progress.root_id, progress.embedded));
        }
        if progress.embedded > 0 {
            self.emit(AppEvent::LibraryChanged(LibraryChanged {
                reason: LibraryChange::NewTracks,
            }));
        }
    }

    fn on_scan_finished(self: &Arc<Self>, report: &ScanReport) {
        let p = &report.progress;
        tracing::info!(
            root = report.root_id.0,
            outcome = ?outcome_name(&report.outcome),
            files = p.files_done,
            skipped = p.skipped,
            embedded = p.embedded,
            duplicates = p.duplicates,
            errors = p.errors,
            secs = report.elapsed.as_secs_f32(),
            "scan finished"
        );
        if let ScanOutcome::Failed { error } = &report.outcome {
            tracing::warn!(root = report.root_id.0, error = %error, "scan failed");
        }
        *lock(&self.scan_refresh) = None;
        self.reload_index_if_behind();
        if let Err(e) = self.refresh_roots() {
            tracing::warn!(error = %e, "cannot refresh the state of the library roots");
        }
        // Only a completed scan moves the re-index on: a failed or cancelled one must not be retried in a loop.
        if matches!(report.outcome, ScanOutcome::Completed { .. }) {
            self.after_completed_scan();
        }
        // Nothing left to embed: give the encoder's (GPU) memory back.
        if let Ok(queue) = self.queue() {
            let snapshot = queue.snapshot();
            if snapshot.pending.is_empty() && snapshot.running.is_none() {
                self.drop_audio_encoder();
            }
        }
        self.emit(AppEvent::ScanFinished(ScanFinished {
            result: report.into(),
        }));
        self.emit(AppEvent::LibraryChanged(LibraryChanged {
            reason: LibraryChange::Scan,
        }));
    }

    /// A commit or prune that failed to reach the in-memory index (the store is right) is logged and repaired by
    /// re-reading everything in the background.
    pub(crate) fn reload_index_if_behind(self: &Arc<Self>) {
        let Some(why) = self.index.take_failure() else {
            return;
        };
        tracing::warn!(error = %why, "the search index fell behind the library; reloading it");
        let core = Arc::clone(self);
        spawn_named("vc-index-reload", move || {
            if let Err(e) = core.load_index() {
                tracing::error!(error = %e, "cannot reload the search index");
            }
        });
    }

    /// The path of a root that is `Missing` right now, from a fresh read of its drive.
    pub(crate) fn missing_path(&self, root_id: i64) -> Result<std::path::PathBuf, AppError> {
        let side = self.side_store()?;
        let status = vc_core::volumes::root_status(&side, &*self.volumes, RootId(root_id))?
            .ok_or_else(|| AppError::not_found("root"))?;
        match status.state {
            RootState::Missing { path } => Ok(path),
            _ => Err(AppError::invalid(
                "the folder is not missing: its drive is offline or the folder is back",
            )),
        }
    }
}

/// Whether a running scan should tell the UI now that more tracks are searchable: it has embedded something, and
/// either this is another scan than the last announcement was for or [`SCAN_REFRESH_EVERY`] passed with news.
fn announce_due(
    last: Option<(Instant, RootId, u64)>,
    now: Instant,
    root: RootId,
    embedded: u64,
) -> bool {
    match last {
        Some((at, last_root, last_embedded)) => {
            last_root != root
                || (embedded > last_embedded
                    && now.saturating_duration_since(at) >= SCAN_REFRESH_EVERY)
        }
        None => embedded > 0,
    }
}

fn outcome_name(outcome: &ScanOutcome) -> &'static str {
    match outcome {
        ScanOutcome::Completed { .. } => "completed",
        ScanOutcome::Cancelled => "cancelled",
        ScanOutcome::RootMissing { .. } => "root_missing",
        ScanOutcome::Offline => "offline",
        ScanOutcome::Failed { .. } => "failed",
    }
}

fn resolve_error(e: ResolveMissingError) -> AppError {
    match e {
        ResolveMissingError::Busy => {
            AppError::invalid("the folder is queued or being scanned; stop the scan first")
        }
        ResolveMissingError::NotAwaiting => {
            AppError::invalid("nothing is waiting for a decision on this folder")
        }
        ResolveMissingError::NotMissing => AppError::invalid(
            "the folder is not missing: its drive is offline or the folder is back",
        ),
        ResolveMissingError::Volume(e) => e.into(),
        ResolveMissingError::Store(e) => e.into(),
    }
}

#[cfg(test)]
mod announce_tests {
    use super::*;

    #[test]
    fn a_scan_announces_new_tracks_at_most_every_few_seconds() {
        let t0 = Instant::now();
        let root = RootId(1);
        assert!(!announce_due(None, t0, root, 0), "nothing embedded yet");
        assert!(announce_due(None, t0, root, 1));
        let last = Some((t0, root, 5));
        let soon = t0 + Duration::from_secs(1);
        let later = t0 + SCAN_REFRESH_EVERY;
        assert!(!announce_due(last, soon, root, 9), "too soon");
        assert!(!announce_due(last, later, root, 5), "no news");
        assert!(announce_due(last, later, root, 6));
        // Another root's scan starts its own series.
        assert!(announce_due(last, soon, RootId(2), 1));
    }
}

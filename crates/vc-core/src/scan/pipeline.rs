//! The decode pool (decode, resample, window, mel features: CPU work, ~half the cores) and the single inference thread
//! (batches of ~32 windows through the audio encoder). Both only compute; results go to the writer.

use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};

use super::AudioEmbedder;
use super::budget::Budget;
use super::plan::{DecodeJob, Decoded, EmbedJob, ItemError, MemberResult, ScanShared, ToWriter};
use crate::audio::{self, ResamplePath, Resampler, TARGET_SAMPLE_RATE};
use crate::model::{FEATURE_LEN, MelExtractor, fit_window};
use crate::store::{EMBEDDING_DIM, WindowEmbedding};

fn send_result(to_writer: &Sender<ToWriter>, group: u64, member: usize, result: MemberResult) {
    // The writer only goes away after a fatal error, which stopped the scan anyway.
    let _ = to_writer.send(ToWriter::Member {
        group,
        member,
        result,
    });
}

/// One decode thread: takes jobs until the reader is done.
pub(crate) fn decode_worker(
    sh: &ScanShared<'_>,
    jobs: &Mutex<Receiver<DecodeJob>>,
    to_embed: Sender<EmbedJob>,
    to_writer: Sender<ToWriter>,
    windows: &Arc<Budget>,
    mel: &MelExtractor,
) {
    loop {
        let job = {
            let rx = jobs.lock().unwrap_or_else(|p| p.into_inner());
            match rx.recv() {
                Ok(job) => job,
                Err(_) => return,
            }
        };
        let DecodeJob {
            group,
            member,
            loaded,
            ext,
            permit,
        } = job;
        if sh.stopped() {
            send_result(&to_writer, group, member, MemberResult::Cancelled);
            continue;
        }
        // The decoders are guarded against panics inside `audio` (a corrupt file is an error, not a crash).
        let analyzed = audio::analyze_loaded(&loaded, ext.as_deref(), &sh.config.audio);
        drop(loaded);
        drop(permit);
        let analyzed = match analyzed {
            Ok(a) => a,
            Err(e) => {
                send_result(
                    &to_writer,
                    group,
                    member,
                    MemberResult::Failed(ItemError::from_audio(&e)),
                );
                continue;
            }
        };
        if Resampler::new(analyzed.info.sample_rate, TARGET_SAMPLE_RATE)
            .is_ok_and(|r| matches!(r.path(), ResamplePath::Approximate { .. }))
        {
            sh.tracker.update(|p| p.approximate_resample += 1);
        }
        let n = analyzed.windows.len();
        let permit = windows.acquire(n as u64);
        let mut features = vec![0.0f32; n * FEATURE_LEN];
        let mut failed = None;
        for (w, out) in analyzed
            .windows
            .iter()
            .zip(features.chunks_exact_mut(FEATURE_LEN))
        {
            let done =
                fit_window(&w.samples).and_then(|(fitted, _)| mel.extract_into(&fitted, out));
            if let Err(e) = done {
                failed = Some(ItemError::new(format!("features: {e}"), false).content());
                break;
            }
        }
        if let Some(e) = failed {
            send_result(&to_writer, group, member, MemberResult::Failed(e));
            continue;
        }
        let job = EmbedJob {
            group,
            member,
            duration_secs: analyzed.info.duration_secs,
            sample_rate: analyzed.info.sample_rate,
            tags: analyzed.tags,
            starts: analyzed
                .windows
                .iter()
                .map(|w| w.start_sec as f32)
                .collect(),
            features,
            permit,
        };
        if to_embed.send(job).is_err() {
            return;
        }
    }
}

/// Runs `features` (`windows` feature matrices) through the embedder in batches of at most `batch` windows.
fn embed_all(
    embedder: &mut dyn AudioEmbedder,
    features: &[f32],
    batch: usize,
) -> Result<Vec<Vec<f32>>, ItemError> {
    let mut rows = Vec::with_capacity(features.len() / FEATURE_LEN);
    for chunk in features.chunks(batch * FEATURE_LEN) {
        let want = chunk.len() / FEATURE_LEN;
        let out = embedder
            .embed(chunk)
            .map_err(|e| ItemError::new(format!("inference: {e}"), false))?;
        if out.len() != want || out.iter().any(|r| r.len() != EMBEDDING_DIM) {
            return Err(ItemError::new(
                format!(
                    "inference returned {} rows of {:?} values for {want} windows (expected {EMBEDDING_DIM})",
                    out.len(),
                    out.first().map(Vec::len)
                ),
                false,
            ));
        }
        rows.extend(out);
    }
    Ok(rows)
}

/// Window embeddings for one member, refusing non-finite output (e.g. a DirectML fp16 overflow).
fn to_windows(starts: &[f32], rows: Vec<Vec<f32>>) -> Result<Vec<WindowEmbedding>, ItemError> {
    let windows: Vec<WindowEmbedding> = starts
        .iter()
        .zip(&rows)
        .map(|(start, row)| WindowEmbedding::from_f32(*start, row))
        .collect();
    let finite = windows
        .iter()
        .all(|w| w.start_sec.is_finite() && w.vector.iter().all(|v| v.is_finite()));
    if !finite {
        return Err(ItemError::new(
            "inference produced non-finite values (not stored)",
            false,
        ));
    }
    Ok(windows)
}

/// The inference thread: batches windows from several tracks, embeds them, hands each track to the writer.
pub(crate) fn inference_worker(
    sh: &ScanShared<'_>,
    jobs: Receiver<EmbedJob>,
    to_writer: Sender<ToWriter>,
    embedder: &mut dyn AudioEmbedder,
) {
    let batch = sh.config.batch_windows.max(1);
    let device = embedder.device();
    sh.tracker.update(|p| p.device = Some(device));
    while let Ok(first) = jobs.recv() {
        let mut taken = first.starts.len();
        let mut group = vec![first];
        while taken < batch {
            match jobs.try_recv() {
                Ok(job) => {
                    taken += job.starts.len();
                    group.push(job);
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        if sh.stopped() {
            for job in group {
                send_result(&to_writer, job.group, job.member, MemberResult::Cancelled);
            }
            continue;
        }
        let features: Vec<f32> = group
            .iter()
            .flat_map(|j| j.features.iter().copied())
            .collect();
        let results: Vec<Result<Vec<Vec<f32>>, ItemError>> =
            match embed_all(embedder, &features, batch) {
                Ok(mut rows) => group
                    .iter()
                    .map(|j| Ok(rows.drain(..j.starts.len()).collect()))
                    .collect(),
                // One bad track (or a device hiccup) must not fail the others: retry them one by one.
                Err(_) => group
                    .iter()
                    .map(|j| embed_all(embedder, &j.features, batch))
                    .collect(),
            };
        drop(features);
        let device = embedder.device();
        sh.tracker.update(|p| p.device = Some(device));
        for (job, rows) in group.into_iter().zip(results) {
            let EmbedJob {
                group,
                member,
                duration_secs,
                sample_rate,
                tags,
                starts,
                features,
                permit,
            } = job;
            drop(features);
            drop(permit);
            let result = match rows.and_then(|rows| to_windows(&starts, rows)) {
                Ok(windows) => MemberResult::Embedded(Decoded {
                    duration_secs,
                    sample_rate,
                    tags,
                    windows,
                }),
                Err(e) => MemberResult::Failed(e),
            };
            send_result(&to_writer, group, member, result);
        }
    }
}

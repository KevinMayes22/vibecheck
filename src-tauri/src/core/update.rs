//! Model updates and grouping-rules re-plans (VC-21; the rules are in `vc_core::reindex`).
//!
//! * **Prompt:** the manifest pins a model the library is not searched with: [`Core::model_update_state`] says
//!   `available` with its size; "Update" ([`Core::model_update_start`], the consent) makes it the target and
//!   downloads it; "Later" hides the prompt for the session.
//! * **Re-index:** once the target is downloaded, scans embed with it ([`Core::scan_model_id`]); the online roots
//!   that are not done are queued ([`Core::resume_index_work`]) at startup, after the download and after every
//!   completed scan; a drive that reconnects is re-scanned through the settle / cooldown gate.
//!   Without the auto-rescan setting this only runs for an accepted update. Search keeps the active model's text encoder and vectors meanwhile. A root
//!   the user cancelled is left alone until scanned by hand.
//! * **Swap:** when every root is done (or, by "switch now", every online one) [`Core::swap_model`] loads the new
//!   text encoder, then under the index updater loads the new model's index, commits the swap to the store and
//!   installs index and text encoder together while holding the engine lock: a query is never ranked against the
//!   other model's vectors (`SearchIndex::ensure_model` refuses the one race left). Then the old vectors and the old
//!   model's files are deleted in the background.
//! * **Re-plan:** roots grouped with older rules are queued the same way; no prompt, no download.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use vc_core::audio::WindowConfig;
use vc_core::reindex::IndexStatus;
use vc_core::scan::Enqueued;
use vc_core::store::RootId;

use super::{Core, lock, read, spawn_named, write};
use crate::dto::{ActiveDeviceDto, AppError, EnginePhase, ModelUpdateDto, ModelUpdatePhase};
use crate::events::{
    AppEvent, LibraryChange, LibraryChanged, ModelStatusChanged, ModelUpdateChanged,
};

/// `meta` key naming the old model whose files a swap left to delete (cleared once they are gone).
const PENDING_CLEANUP_KEY: &str = "model_files_pending_cleanup";

impl Core {
    fn model_ready(&self, id: &str) -> bool {
        self.models.status(id).is_ok_and(|s| s.is_ready())
    }

    /// The model scans embed with now: the accepted update once its files are ready, else the active model.
    pub(crate) fn scan_model_id(&self) -> String {
        let target = self
            .side_store()
            .ok()
            .and_then(|s| s.target_model().ok().flatten());
        match target {
            Some(t) if self.model_ready(&t.id) => t.id,
            _ => self.active_model_id(),
        }
    }

    /// Where the library stands, and whether the target's files are ready. A target this build's manifest no longer
    /// knows is dropped (it can never be downloaded).
    pub(crate) fn index_status(&self) -> Result<(IndexStatus, bool), AppError> {
        let side = self.side_store()?;
        if let Some(target) = side.target_model()?
            && self.models.manifest().model(&target.id).is_err()
        {
            tracing::warn!(model = %target.id, "the accepted model update is not in the manifest any more");
            side.set_target_model(None)?;
        }
        let target_ready = side
            .target_model()?
            .is_some_and(|t| self.model_ready(&t.id));
        let available = self.available_root_ids();
        let status = IndexStatus::read(&side, self.models.manifest(), target_ready, &available)?;
        Ok((status, target_ready))
    }

    /// Whether background index work (re-plan, re-index, catching up a reconnected drive) may queue scans on its own:
    /// the auto-rescan setting is on, or the user accepted a model update (that click is the consent to re-index).
    /// With both off nothing is queued without a click, so an upgraded library waits for its first manual scan.
    pub(crate) fn background_index_work_allowed(&self) -> bool {
        self.settings().auto_rescan
            || self
                .side_store()
                .ok()
                .and_then(|s| s.target_model().ok().flatten())
                .is_some()
    }

    /// Queues the scans background work needs: re-index to the downloaded target, re-plan roots grouped with older
    /// rules. Skips roots the user cancelled, roots being removed, and does nothing without an installed scan model
    /// or when [`Core::background_index_work_allowed`] says no. A drive that comes back is not handled here: its
    /// re-scan goes through the settle time and cooldown (`schedule_reconnect_rescan`).
    pub(crate) fn resume_index_work(&self) {
        if !self.background_index_work_allowed() {
            return;
        }
        let status = match self.index_status() {
            Ok((status, _)) => status,
            Err(e) => {
                tracing::warn!(error = %e, "cannot read the indexing state");
                return;
            }
        };
        let paused = lock(&self.paused_roots).clone();
        let roots: Vec<RootId> = status
            .roots_to_scan()
            .into_iter()
            .filter(|r| !paused.contains(r))
            .collect();
        if roots.is_empty() || self.check_scan_model().is_err() {
            return;
        }
        // The one queueing path: it refuses a root that is being removed or merged.
        let queued = roots
            .iter()
            .filter(|r| self.enqueue_scan(**r).is_ok_and(|e| e == Enqueued::Queued))
            .count();
        if queued > 0 {
            tracing::info!(queued, model = %status.scan_model, "queued re-index / re-plan scans");
        }
    }

    /// Moves an update on: swap when every root is done, else queue what is left.
    pub(crate) fn advance_update(self: &Arc<Self>) {
        match self.index_status() {
            Ok((status, ready)) if status.target_complete(ready) => {
                let core = Arc::clone(self);
                spawn_named("vc-model-swap", move || {
                    if let Err(e) = core.swap_model(false) {
                        tracing::warn!(error = %e, "cannot switch to the new model");
                    }
                });
            }
            Ok(_) => self.resume_index_work(),
            Err(e) => tracing::warn!(error = %e, "cannot read the indexing state"),
        }
    }

    /// A scan completed (queue worker thread): continue the re-index or swap; tell the UI.
    pub(crate) fn after_completed_scan(self: &Arc<Self>) {
        self.advance_update();
        self.emit_update();
    }

    /// Startup: deletes vectors of models that are neither active nor the accepted update (left by an earlier swap
    /// whose cleanup did not finish, or by a scan that was still running with the old model during a swap).
    pub(crate) fn purge_stale_vectors(&self) {
        let result = self.side_store().and_then(|side| {
            let target = side.target_model()?.map(|t| t.id);
            let active = self.active_model_id();
            let mut keep = vec![active.as_str()];
            keep.extend(target.as_deref());
            Ok(side.delete_embeddings_except(&keep)?)
        });
        match result {
            Ok(0) => {}
            Ok(removed) => tracing::info!(removed, "deleted vectors of models no longer in use"),
            Err(e) => tracing::warn!(error = %e, "cannot delete vectors of old models"),
        }
    }

    // ---- the swap -------------------------------------------------------------------------------------------------

    /// Swaps the accepted update in (see the module docs). `force` ("switch now") only needs the online roots done;
    /// otherwise every root must be. Blocking: loads a text encoder and the whole index.
    pub(crate) fn swap_model(self: &Arc<Self>, force: bool) -> Result<(), AppError> {
        if self
            .switching
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(AppError::Busy);
        }
        self.emit_update();
        let result = self.swap_model_locked(force);
        self.switching.store(false, Ordering::SeqCst);
        self.emit_update();
        result
    }

    fn swap_model_locked(self: &Arc<Self>, force: bool) -> Result<(), AppError> {
        let _serial = lock(&self.load_lock);
        let (status, ready) = self.index_status()?;
        let Some(target) = status.target.clone() else {
            return Err(AppError::invalid("no model update is in progress"));
        };
        let allowed = if force {
            status.online_complete(ready)
        } else {
            status.target_complete(ready)
        };
        if !allowed {
            return Err(AppError::invalid(
                "the library is still being re-indexed with the new model",
            ));
        }
        let dir = self
            .models
            .ready_dir(&target.id)?
            .ok_or(AppError::NoModel)?;
        // Built before anything changes: a failure here leaves everything on the old model.
        let encoder = self.build_text_encoder(&dir)?;
        let device = ActiveDeviceDto::from(encoder.device());
        let side = self.side_store()?;
        let (old, mut engine) =
            self.index
                .reload_with(&side, &target.id, WindowConfig::default(), || {
                    let old = side.swap_active_model(&target)?;
                    // In the same step as the commit: a scan starting from here on embeds with the new model, not
                    // the old one the in-memory copy still named.
                    *write(&self.active) = target.clone();
                    // The old files are deleted in the background; if that fails the next start retries.
                    if let Some(old) = old.as_ref().filter(|m| m.id != target.id)
                        && let Err(e) = side.set_meta(PENDING_CLEANUP_KEY, &old.id)
                    {
                        tracing::warn!(error = %e, "cannot note the old model's files for cleanup");
                    }
                    Ok((old, lock(&self.engine)))
                })?;
        engine.text = Some(encoder);
        target.id.clone_into(&mut engine.text_model);
        drop(engine);
        self.index_loaded.store(true, Ordering::SeqCst);
        // Earlier queries were embedded by the old model.
        lock(&self.recent).clear();
        self.drop_audio_encoder();
        let (audio, windows) = {
            let index = self.index.read();
            (index.audio_count(), index.window_count())
        };
        self.set_engine_state(|s| {
            s.phase = EnginePhase::Ready;
            s.stage = None;
            s.message = None;
            s.model_id.clone_from(&target.id);
            s.device = Some(device);
            s.indexed_audio = u32::try_from(audio).unwrap_or(u32::MAX);
            s.indexed_windows = u32::try_from(windows).unwrap_or(u32::MAX);
        });
        tracing::info!(
            from = old.as_ref().map_or("", |m| m.id.as_str()),
            to = %target.id,
            forced = force,
            audio,
            windows,
            "switched to the new model"
        );
        self.emit(AppEvent::LibraryChanged(LibraryChanged {
            reason: LibraryChange::ModelSwapped,
        }));
        let old_id = old.map(|m| m.id).filter(|id| *id != target.id);
        let core = Arc::clone(self);
        spawn_named("vc-model-cleanup", move || core.cleanup_after_swap(old_id));
        Ok(())
    }

    /// After a swap: the old model's vectors (and any abandoned target's), then its files.
    pub(crate) fn cleanup_after_swap(&self, old: Option<String>) {
        self.purge_stale_vectors();
        let Some(old) = old else { return };
        self.delete_old_model_files(&old);
    }

    /// Startup: a swap whose file cleanup did not finish (the files were open, the app closed) is retried. Only the
    /// model a swap noted is ever deleted, never one the user downloaded by hand.
    pub(crate) fn retry_model_cleanup(&self) {
        let Some(old) = self
            .side_store()
            .ok()
            .and_then(|s| s.get_meta(PENDING_CLEANUP_KEY).ok().flatten())
            .filter(|id| !id.is_empty())
        else {
            return;
        };
        let keep = self.active_model_id() == old
            || self
                .side_store()
                .ok()
                .and_then(|s| s.target_model().ok().flatten())
                .is_some_and(|t| t.id == old);
        if keep {
            // Became the active model or the accepted update again: nothing to delete any more.
            self.clear_pending_cleanup();
            return;
        }
        self.delete_old_model_files(&old);
    }

    fn delete_old_model_files(&self, old: &str) {
        if self.models.manifest().model(old).is_err() {
            self.clear_pending_cleanup();
            return;
        }
        match self.models.delete_model(old) {
            Ok(()) => {
                tracing::info!(model = %old, "deleted the old model's files");
                self.clear_pending_cleanup();
            }
            Err(e) => {
                tracing::warn!(model = %old, error = %e, "cannot delete the old model's files; will retry at the next start")
            }
        }
        if let Ok(status) = self.models.status(old) {
            self.emit(AppEvent::ModelStatus(ModelStatusChanged {
                status: status.into(),
            }));
        }
    }

    fn clear_pending_cleanup(&self) {
        if let Ok(side) = self.side_store()
            && let Err(e) = side.set_meta(PENDING_CLEANUP_KEY, "")
        {
            tracing::warn!(error = %e, "cannot clear the model cleanup note");
        }
    }

    // ---- commands -------------------------------------------------------------------------------------------------

    /// The prompt and its progress.
    pub fn model_update_state(&self) -> Result<ModelUpdateDto, AppError> {
        let (status, ready) = self.index_status()?;
        let manifest = self.models.manifest();
        let name = |id: &str| {
            manifest
                .model(id)
                .map_or_else(|_| id.to_owned(), |m| m.display_name.clone())
        };
        let to = status.target.clone().or_else(|| status.offer.clone());
        let phase = if self.switching.load(Ordering::SeqCst) {
            ModelUpdatePhase::Switching
        } else {
            match &status.target {
                None if status.offer.is_some() => ModelUpdatePhase::Available,
                None => ModelUpdatePhase::None,
                Some(t) if !ready => {
                    if lock(&self.ops).contains_key(&t.id) {
                        ModelUpdatePhase::Downloading
                    } else {
                        ModelUpdatePhase::Paused
                    }
                }
                Some(_) if status.online_complete(ready) => ModelUpdatePhase::WaitingForDrives,
                Some(_) => ModelUpdatePhase::Reindexing,
            }
        };
        let download_bytes = to
            .as_ref()
            .and_then(|m| self.models.status(&m.id).ok())
            .map_or(0, |s| s.bytes_to_download);
        let pending = status.offline_pending();
        let offline_drives: BTreeSet<String> = {
            let cache = read(&self.roots);
            cache
                .statuses
                .iter()
                .filter(|s| pending.contains(&s.root.id))
                .map(|s| s.volume_label.clone())
                .collect()
        };
        let has_target = status.target.is_some();
        Ok(ModelUpdateDto {
            phase,
            dismissed: self.update_dismissed.load(Ordering::SeqCst),
            active_display_name: name(&status.active.id),
            active_model_id: status.active.id.clone(),
            to_display_name: to.as_ref().map(|m| name(&m.id)),
            to_model_id: to.map(|m| m.id),
            download_bytes,
            roots_total: u32::try_from(status.roots.len()).unwrap_or(u32::MAX),
            roots_done: if has_target {
                u32::try_from(status.roots.iter().filter(|r| r.reindexed).count())
                    .unwrap_or(u32::MAX)
            } else {
                0
            },
            tracks_left: status.roots.iter().map(|r| r.tracks_left).sum(),
            offline_drives: offline_drives.into_iter().collect(),
        })
    }

    /// Tells the UI where the update stands.
    pub(crate) fn emit_update(&self) {
        match self.model_update_state() {
            Ok(update) => self.emit(AppEvent::ModelUpdate(ModelUpdateChanged { update })),
            Err(e) => tracing::warn!(error = %e, "cannot read the model update state"),
        }
    }

    /// "Update" (or "Resume"): the offered model becomes the target (replacing an older accepted one) and is
    /// downloaded; blocks until the download ends. Then the re-index starts in the background.
    pub fn model_update_start(self: &Arc<Self>) -> Result<ModelUpdateDto, AppError> {
        let (status, _) = self.index_status()?;
        let Some(target) = status.offer.or(status.target) else {
            return Err(AppError::invalid("no model update is available"));
        };
        self.side_store()?.set_target_model(Some(&target))?;
        self.update_dismissed.store(false, Ordering::SeqCst);
        tracing::info!(from = %status.active.id, to = %target.id, "model update accepted");
        let downloaded = self.model_download(&target.id);
        self.emit_update();
        downloaded?;
        self.advance_update();
        self.model_update_state()
    }

    /// "Later": hide the prompt until the next start.
    pub fn model_update_later(&self) -> Result<ModelUpdateDto, AppError> {
        self.update_dismissed.store(true, Ordering::SeqCst);
        self.emit_update();
        self.model_update_state()
    }

    /// "Switch now, re-index offline drives later".
    pub fn model_update_switch_now(self: &Arc<Self>) -> Result<ModelUpdateDto, AppError> {
        self.swap_model(true)?;
        self.model_update_state()
    }
}

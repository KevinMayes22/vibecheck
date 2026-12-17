//! Model status / download / cancel / import, the Hugging Face token, device and settings.

use std::path::PathBuf;
use std::sync::Arc;

use vc_core::models::{CancelToken, ModelStatus, Progress, Secret};

use super::{Core, lock, spawn_named};
use crate::dto::{
    AppError, ImportOutcomeDto, ModelProgressDto, ModelStatusDto, ModelsOverviewDto, path_string,
};
use crate::events::{AppEvent, ModelDownloadProgress, ModelStatusChanged};
use crate::settings::{DeviceSetting, Settings};

/// Removes a model's cancel token when its operation ends, however it ends.
struct OpGuard<'a> {
    core: &'a Core,
    id: String,
}

impl Drop for OpGuard<'_> {
    fn drop(&mut self) {
        lock(&self.core.ops).remove(&self.id);
    }
}

impl Core {
    pub(crate) fn emit_progress(&self, progress: &Progress) {
        self.emit(AppEvent::ModelProgress(ModelDownloadProgress {
            progress: ModelProgressDto::from(progress),
        }));
    }

    fn emit_status(&self, status: ModelStatus) -> ModelStatusDto {
        let dto = ModelStatusDto::from(status);
        self.emit(AppEvent::ModelStatus(ModelStatusChanged {
            status: dto.clone(),
        }));
        dto
    }

    /// Registers a cancel token for `id`; `Busy` when an operation on it is already running here.
    fn begin_op(&self, id: &str) -> Result<(OpGuard<'_>, CancelToken), AppError> {
        let mut ops = lock(&self.ops);
        if ops.contains_key(id) {
            return Err(AppError::Busy);
        }
        let token = CancelToken::new();
        ops.insert(id.to_owned(), token.clone());
        Ok((
            OpGuard {
                core: self,
                id: id.to_owned(),
            },
            token,
        ))
    }

    /// Status of every model, the models folder, and whether a token is stored. Cheap: never hashes, never uses the
    /// network.
    pub fn models_overview(&self) -> Result<ModelsOverviewDto, AppError> {
        Ok(ModelsOverviewDto {
            default_model_id: self.active_model_id(),
            models_dir: path_string(&self.paths.models()),
            token_set: self.token.get().map(|t| t.is_some()).unwrap_or(false),
            models: self
                .models
                .status_all()?
                .into_iter()
                .map(Into::into)
                .collect(),
        })
    }

    /// Opens the model's Hugging Face page (where its terms are accepted) in the browser.
    pub fn open_model_page(&self, id: &str) -> Result<(), AppError> {
        let url = self
            .models
            .manifest()
            .model(id)?
            .model_page_url
            .clone()
            .ok_or_else(|| AppError::invalid(format!("{id} has no model page")))?;
        self.host
            .open_url(&url)
            .map_err(|e| AppError::other(format!("cannot open the model page: {e}")))
    }

    /// Opens the models folder in Explorer.
    pub fn open_models_folder(&self) -> Result<(), AppError> {
        self.host
            .open_folder(&self.paths.models())
            .map_err(|e| AppError::other(format!("cannot open the models folder: {e}")))
    }

    /// Status of one model.
    pub fn model_status(&self, id: &str) -> Result<ModelStatusDto, AppError> {
        Ok(self.models.status(id)?.into())
    }

    /// Downloads what is missing or corrupt (the only call that uses the network; the user clicked it). Blocks until
    /// done, cancelled or failed, sending progress events; when the model ends up ready the engine loads in the
    /// background. The stored token, if any, goes only to huggingface.co (vc-core enforces that).
    pub fn model_download(self: &Arc<Self>, id: &str) -> Result<ModelStatusDto, AppError> {
        let (_guard, cancel) = self.begin_op(id)?;
        let token = self.token.get().ok().flatten();
        tracing::info!(
            model = id,
            token = token.is_some(),
            "model download requested"
        );
        let result = self
            .models
            .download_missing(id, token.as_ref(), &cancel, &mut |p| self.emit_progress(p));
        match result {
            Ok(status) => Ok(self.finish_model_op(status)),
            Err(e) => Err(self.note_failure(id, e.into())),
        }
    }

    /// Re-hashes the files (`full`) or just the unhashed ones.
    pub fn model_verify(
        self: &Arc<Self>,
        id: &str,
        full: bool,
    ) -> Result<ModelStatusDto, AppError> {
        let (_guard, cancel) = self.begin_op(id)?;
        let result = self
            .models
            .verify(id, full, &cancel, &mut |p| self.emit_progress(p));
        match result {
            Ok(status) => Ok(self.finish_model_op(status)),
            Err(e) => Err(self.note_failure(id, e.into())),
        }
    }

    /// Imports model files the user already has (the offline fallback).
    pub fn model_import(
        self: &Arc<Self>,
        id: &str,
        sources: &[String],
    ) -> Result<ImportOutcomeDto, AppError> {
        let (_guard, cancel) = self.begin_op(id)?;
        let sources: Vec<PathBuf> = sources.iter().map(PathBuf::from).collect();
        let result = self
            .models
            .import(id, &sources, &cancel, &mut |p| self.emit_progress(p));
        let (report, status) = match result {
            Ok(done) => done,
            Err(e) => return Err(self.note_failure(id, e.into())),
        };
        let outcome = ImportOutcomeDto::new(report, status.clone());
        self.finish_model_op(status);
        Ok(outcome)
    }

    /// After a model operation succeeded: tell the UI the new status; start the engine if the active model is ready
    /// now, or move a model update on if its new model is (VC-21).
    fn finish_model_op(self: &Arc<Self>, status: ModelStatus) -> ModelStatusDto {
        let ready = status.is_ready();
        let is_active = status.id == self.active_model_id();
        let id = status.id.clone();
        let dto = self.emit_status(status);
        if ready && is_active {
            let core = Arc::clone(self);
            spawn_named("vc-engine-load", move || core.load_engine(false));
        } else if ready {
            let core = Arc::clone(self);
            spawn_named("vc-model-update", move || {
                let is_target = core
                    .side_store()
                    .ok()
                    .and_then(|s| s.target_model().ok().flatten())
                    .is_some_and(|t| t.id == id);
                if is_target {
                    core.advance_update();
                    core.emit_update();
                }
            });
        }
        dto
    }

    /// After a model operation failed: a partial download or a refused file changes the shown status too.
    fn note_failure(&self, id: &str, error: AppError) -> AppError {
        if let Ok(status) = self.models.status(id) {
            self.emit_status(status);
        }
        tracing::warn!(model = id, error = %error, "model operation did not complete");
        error
    }

    /// Cancels the running download / verification / import of a model (a partial download is kept and resumes).
    pub fn model_cancel(&self, id: &str) {
        if let Some(token) = lock(&self.ops).get(id) {
            token.cancel();
        }
    }

    /// Stores the Hugging Face token in Credential Manager. Never logged, never returned, never in settings.
    pub fn token_set(&self, token: &str) -> Result<(), AppError> {
        let secret = Secret::new(token)?;
        self.token.set(&secret)?;
        tracing::info!("hugging face token stored");
        Ok(())
    }

    /// Removes the stored token.
    pub fn token_clear(&self) -> Result<(), AppError> {
        self.token.clear()?;
        tracing::info!("hugging face token cleared");
        Ok(())
    }

    // ---- settings and device --------------------------------------------------------------------------------------

    /// Saves new settings. A device change reloads the text encoder in the background; a new extract-cache limit is
    /// applied (and trimmed to) immediately. Returns the settings as stored (out-of-range values clamped).
    pub fn settings_set(self: &Arc<Self>, new: Settings) -> Result<Settings, AppError> {
        let new = new.sanitized();
        let old = {
            let mut current = lock(&self.settings);
            new.save(&self.paths.settings())
                .map_err(|e| AppError::other(format!("cannot save the settings: {e}")))?;
            std::mem::replace(&mut *current, new.clone())
        };
        if old.extract_cache_limit_mb != new.extract_cache_limit_mb {
            self.extract.set_limit(new.cache_limit_bytes());
            if let Err(e) = self.extract.evict_to_limit() {
                tracing::warn!(error = %e, "cannot trim the extract cache");
            }
        }
        if old.device != new.device {
            // The scan encoder is rebuilt on the new device by the next batch.
            self.drop_audio_encoder();
            self.reload_encoder_async();
        }
        Ok(new)
    }

    /// Changes only the device override.
    pub fn device_set(
        self: &Arc<Self>,
        device: DeviceSetting,
    ) -> Result<crate::dto::DeviceInfoDto, AppError> {
        let mut settings = self.settings();
        settings.device = device;
        self.settings_set(settings)?;
        Ok(self.device_info())
    }
}

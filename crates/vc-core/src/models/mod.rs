//! Model manifest, consent-only resumable verified downloads, offline import and the optional Hugging Face token (VC-12).
//!
//! * [`Manifest`] pins, per model, a revision and per file the URL, SHA-256, size and role. The files land in
//!   `<models root>/<model dir>/` in exactly the layout of [`crate::model::ModelFiles::in_dir`], so
//!   [`ModelManager::ready_dir`] can be handed straight to [`crate::model::ClapModel::load`].
//! * [`ModelManager`] reports a [`FileState`] per file (`Missing | Downloading | Verifying | Ready | Corrupt`),
//!   downloads missing/corrupt files ([`ModelManager::download_missing`]), re-hashes ([`ModelManager::verify`]) and
//!   imports files from disk ([`ModelManager::import`]). **Nothing touches the network unless
//!   `download_missing` is called**; constructing the manager and asking for status never does.
//! * Everything here is blocking and `Send + Sync`; the app runs it on a worker thread and forwards [`Progress`]
//!   to the UI. [`CancelToken`] stops it between chunks; interrupted downloads keep their `.part` file and resume.
//! * The token ([`Secret`], [`TokenStore`]) lives in Windows Credential Manager only. It is sent as `Bearer` solely to
//!   `huggingface.co` (and subdomains, on any port) over https. Redirects are followed by hand, so it is dropped the moment a
//!   redirect leaves those hosts (HF redirects LFS files to `*.hf.co` CDNs, which need no token).

mod download;
mod error;
mod import;
mod manifest;
mod state;
mod token;

#[cfg(test)]
mod test_server;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub use download::HttpConfig;
pub use error::ModelsError;
pub use import::{ImportRejection, ImportReport};
pub use manifest::{COMPILED_MANIFEST_JSON, FileRole, FileSpec, Manifest, ModelSpec};
pub use state::{CancelToken, FileState, FileStatus, ModelStatus, Phase, Progress};
pub use token::{CredentialManagerStore, MemoryTokenStore, Secret, TokenStore};

use download::Fetcher;
use state::{ActiveOp, Records, Reporter, file_path, quick_state, sha256_file, status_of};

/// Status, download, verify and import for the models of one [`Manifest`] under one models directory.
pub struct ModelManager {
    root: PathBuf,
    manifest: Manifest,
    http: HttpConfig,
    active: Mutex<HashMap<String, Arc<ActiveOp>>>,
}

/// Holds the "one operation per model" slot; releases it on drop.
struct OpGuard<'a> {
    manager: &'a ModelManager,
    id: String,
    op: Arc<ActiveOp>,
}

impl Drop for OpGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.manager.active.lock() {
            map.remove(&self.id);
        }
    }
}

impl ModelManager {
    /// Manager for the compiled-in manifest. `models_root` is `%LOCALAPPDATA%\VibeCheck\models` in the app.
    pub fn new(models_root: impl Into<PathBuf>) -> Result<Self, ModelsError> {
        Ok(Self::with_manifest(models_root, Manifest::compiled()?))
    }

    /// Manager for another (validated) manifest.
    pub fn with_manifest(models_root: impl Into<PathBuf>, manifest: Manifest) -> Self {
        Self {
            root: models_root.into(),
            manifest,
            http: HttpConfig::default(),
            active: Mutex::new(HashMap::new()),
        }
    }

    /// Replaces the network settings (tests; the defaults are right for the app).
    #[must_use]
    pub fn with_http(mut self, http: HttpConfig) -> Self {
        self.http = http;
        self
    }

    /// The manifest in use.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The directory of a model (it may not exist yet).
    pub fn model_dir(&self, id: &str) -> Result<PathBuf, ModelsError> {
        Ok(self.root.join(self.manifest.model(id)?.dir_name()))
    }

    /// The directory to pass to `ClapModel::load`, only if every file is `Ready` (hash-verified).
    pub fn ready_dir(&self, id: &str) -> Result<Option<PathBuf>, ModelsError> {
        let spec = self.manifest.model(id)?;
        Ok(self
            .status(id)?
            .is_ready()
            .then(|| self.root.join(spec.dir_name())))
    }

    /// Status of one model. Cheap: it looks at sizes and the verification records, never hashes and never uses the
    /// network. Files that are on disk with the right size but not yet hashed show as `Verifying`: call
    /// [`ModelManager::verify`].
    pub fn status(&self, id: &str) -> Result<ModelStatus, ModelsError> {
        let spec = self.manifest.model(id)?;
        let dir = self.root.join(spec.dir_name());
        let records = Records::load(&dir);
        let current = self
            .active
            .lock()
            .ok()
            .and_then(|m| m.get(id).and_then(|op| op.current()));
        let files = spec
            .files
            .iter()
            .map(|f| {
                let (mut state, partial_bytes) = quick_state(&dir, f, &records);
                if let Some((path, live)) = &current
                    && *path == f.path
                {
                    state = *live;
                }
                FileStatus {
                    role: f.role,
                    path: f.path.clone(),
                    size: f.size,
                    state,
                    partial_bytes,
                }
            })
            .collect();
        Ok(status_of(spec, files))
    }

    /// Status of every model in the manifest.
    pub fn status_all(&self) -> Result<Vec<ModelStatus>, ModelsError> {
        self.manifest
            .models
            .iter()
            .map(|m| self.status(&m.id))
            .collect()
    }

    fn begin(&self, id: &str) -> Result<OpGuard<'_>, ModelsError> {
        let mut map = self
            .active
            .lock()
            .map_err(|_| ModelsError::Network("model manager lock poisoned".into()))?;
        if map.contains_key(id) {
            return Err(ModelsError::Busy {
                model_id: id.to_owned(),
            });
        }
        let op = Arc::new(ActiveOp::default());
        map.insert(id.to_owned(), Arc::clone(&op));
        Ok(OpGuard {
            manager: self,
            id: id.to_owned(),
            op,
        })
    }

    /// Deletes a model's directory with everything in it (the old model after a swap, VC-21). Refused with
    /// [`ModelsError::Busy`] while a download, verification or import of the model runs in this manager; a file held
    /// open elsewhere fails it with an I/O error (some files may be gone already; call it again later).
    /// A directory that does not exist is fine. Never touches the network.
    pub fn delete_model(&self, id: &str) -> Result<(), ModelsError> {
        let spec = self.manifest.model(id)?;
        let guard = self.begin(id)?;
        let dir = self.root.join(spec.dir_name());
        let result = match fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(ModelsError::io(&dir, e)),
        };
        drop(guard);
        result
    }

    /// Hashes files and settles them into `Ready` or `Corrupt`. With `full == false` only files that have not been
    /// hashed yet are read; with `full == true` every file present is re-hashed.
    pub fn verify(
        &self,
        id: &str,
        full: bool,
        cancel: &CancelToken,
        on_progress: &mut dyn FnMut(&Progress),
    ) -> Result<ModelStatus, ModelsError> {
        let spec = self.manifest.model(id)?;
        let guard = self.begin(id)?;
        let dir = self.root.join(spec.dir_name());
        let mut report = Reporter::new(on_progress, Some(&guard.op), id);
        self.hash_pending(spec, &dir, full, cancel, &mut report)?;
        drop(report);
        drop(guard);
        self.status(id)
    }

    /// Hashes the files that need it (unhashed, or all with `full`) and records the result.
    fn hash_pending(
        &self,
        spec: &ModelSpec,
        dir: &Path,
        full: bool,
        cancel: &CancelToken,
        report: &mut Reporter<'_>,
    ) -> Result<(), ModelsError> {
        let mut records = Records::load(dir);
        let todo: Vec<&FileSpec> = spec
            .files
            .iter()
            .filter(|f| match quick_state(dir, f, &records).0 {
                FileState::Verifying => true,
                FileState::Ready | FileState::Corrupt => full && file_path(dir, f).is_file(),
                _ => false,
            })
            .filter(|f| fs::metadata(file_path(dir, f)).is_ok_and(|m| m.len() == f.size))
            .collect();
        report.plan(todo.iter().map(|f| f.size).sum());
        for f in todo {
            let path = file_path(dir, f);
            report.begin(&f.path, f.size, Phase::Verifying, 0, true);
            let digest = sha256_file(&path, cancel, |n| report.tick(n))?;
            records.observe(dir, f, &path, &digest)?;
            report.end_file();
        }
        Ok(())
    }

    /// Downloads every file that is `Missing` or `Corrupt` (and hashes unhashed ones first, so a file placed by hand is
    /// kept). This is the only call that uses the network. `token` is sent only to huggingface.co. Resumes `.part`
    /// files; retries network errors a few times. Returns the new status.
    ///
    /// Errors: [`ModelsError::NeedsTermsOrToken`] on a 401/403 from huggingface.co, [`ModelsError::Cancelled`] (the
    /// partial file is kept), [`ModelsError::HashMismatch`]/[`ModelsError::SizeMismatch`] for bad data (the partial file
    /// is discarded; a resumed partial file that fails its hash is deleted and the file fetched once more),
    /// [`ModelsError::Refused`] for a non-https URL or an unusable/looping redirect (never retried),
    /// [`ModelsError::Busy`] if this model is already being worked on, here or by another process holding the `.part`
    /// file's lock.
    pub fn download_missing(
        &self,
        id: &str,
        token: Option<&Secret>,
        cancel: &CancelToken,
        on_progress: &mut dyn FnMut(&Progress),
    ) -> Result<ModelStatus, ModelsError> {
        let spec = self.manifest.model(id)?;
        let guard = self.begin(id)?;
        let dir = self.root.join(spec.dir_name());
        fs::create_dir_all(&dir).map_err(|e| ModelsError::io(&dir, e))?;
        let mut report = Reporter::new(on_progress, Some(&guard.op), id);

        self.hash_pending(spec, &dir, false, cancel, &mut report)?;
        let mut records = Records::load(&dir);
        let todo: Vec<&FileSpec> = spec
            .files
            .iter()
            .filter(|f| quick_state(&dir, f, &records).0 != FileState::Ready)
            .collect();
        if !todo.is_empty() {
            let fetcher = Fetcher::new(&self.http, token, cancel)?;
            report.plan(todo.iter().map(|f| f.size).sum());
            for f in todo {
                let dest = file_path(&dir, f);
                fetcher.download_file(spec, f, &dest, &mut report)?;
                // `download_file` verified the hash before the rename.
                records.observe(&dir, f, &dest, &f.sha256)?;
                report.end_file();
            }
        }
        drop(report);
        drop(guard);
        self.status(id)
    }

    /// Imports model files from `sources` (each a file, a folder in the model layout, or a flat folder holding the
    /// files). Only files whose size and SHA-256 match the manifest are copied in; files already `Ready` are left alone.
    pub fn import(
        &self,
        id: &str,
        sources: &[PathBuf],
        cancel: &CancelToken,
        on_progress: &mut dyn FnMut(&Progress),
    ) -> Result<(ImportReport, ModelStatus), ModelsError> {
        let spec = self.manifest.model(id)?;
        let guard = self.begin(id)?;
        let dir = self.root.join(spec.dir_name());
        fs::create_dir_all(&dir).map_err(|e| ModelsError::io(&dir, e))?;
        let mut report = Reporter::new(on_progress, Some(&guard.op), id);
        let mut records = Records::load(&dir);
        let mut result = ImportReport::default();

        let todo: Vec<&FileSpec> = spec
            .files
            .iter()
            .filter(|f| {
                let ready = quick_state(&dir, f, &records).0 == FileState::Ready;
                if ready {
                    result.already_ready.push(f.path.clone());
                }
                !ready
            })
            .collect();
        report.plan(todo.iter().map(|f| f.size).sum());
        for f in todo {
            if let Some(digest) =
                import::import_file(f, &dir, sources, cancel, &mut report, &mut result)?
            {
                records.observe(&dir, f, &file_path(&dir, f), &digest)?;
                result.imported.push(f.path.clone());
            }
        }
        drop(report);
        drop(guard);
        Ok((result, self.status(id)?))
    }
}

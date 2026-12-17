//! Shared setup: database and model paths, model resolution, scanning a root into a database.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use vc_core::archive::{Spool, default_app_dir};
use vc_core::audio::{AudioOptions, WindowConfig};
use vc_core::eval::windowing_key;
use vc_core::model::{AudioEncoder, DevicePreference, ModelFiles};
use vc_core::models::Manifest;
use vc_core::scan::{
    AudioEmbedder, ClapAudioEmbedder, ScanConfig, ScanContext, ScanOutcome, ScanProgress,
    ScanReport, scan_root,
};
use vc_core::store::{RootId, Store};
use vc_core::volumes::{RootAdded, SystemVolumes, VolumeProvider, add_root};

use crate::cli::{Device, WindowArgs};

pub type Result<T = (), E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

/// Builds an error from text.
pub fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(msg.into().into())
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

pub fn preference(device: Device) -> DevicePreference {
    match device {
        Device::Auto => DevicePreference::Auto,
        Device::Cpu => DevicePreference::Cpu,
    }
}

/// The app's data directory (`%LOCALAPPDATA%\VibeCheck`).
pub fn app_dir() -> Result<PathBuf> {
    default_app_dir().map_or_else(
        || fail("LOCALAPPDATA is not set; pass --db and --models-dir"),
        Ok,
    )
}

pub fn default_db() -> Result<PathBuf> {
    Ok(app_dir()?.join("library.db"))
}

pub fn models_root(arg: Option<&Path>) -> Result<PathBuf> {
    match arg {
        Some(p) => Ok(p.to_path_buf()),
        None => Ok(app_dir()?.join("models")),
    }
}

/// Refuses a database path inside a folder that is read (a library root): the library is read-only, and a scan would
/// index its own files. Call it before [`open_store`], which creates the file and its folders. The database's
/// folder may not exist yet, so its nearest existing ancestor is compared; an unreadable `folder` is not refused.
pub fn check_db_outside(db: &Path, folder: &Path) -> Result {
    let Ok(folder) = std::fs::canonicalize(folder) else {
        return Ok(());
    };
    let db = std::path::absolute(db)?;
    let Some(existing) = db.ancestors().skip(1).find(|p| p.exists()) else {
        return Ok(());
    };
    if std::fs::canonicalize(existing)?.starts_with(&folder) {
        return fail(format!(
            "the database {} must not live inside the library folder {} (the library is read-only)",
            db.display(),
            folder.display()
        ));
    }
    Ok(())
}

/// Opens (creating) the database at `path` and says so on stderr.
pub fn open_store(path: &Path) -> Result<Store> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    eprintln!("db: {}", path.display());
    Ok(Store::open(path)?)
}

pub fn window_config(stride: f64, cap: usize) -> Result<WindowConfig> {
    if !(stride.is_finite() && stride > 0.0) || cap == 0 {
        return fail("--stride must be > 0 and --cap >= 1");
    }
    Ok(WindowConfig {
        stride_secs: stride,
        max_windows: cap,
        ..WindowConfig::default()
    })
}

impl WindowArgs {
    pub fn config(&self) -> Result<WindowConfig> {
        window_config(self.stride, self.cap)
    }
}

/// A resolved model: the id its embeddings are stored under and its folder.
#[derive(Debug, Clone)]
pub struct ModelRef {
    pub id: String,
    pub dir: PathBuf,
}

impl ModelRef {
    /// The model files, or an error naming what is missing.
    pub fn files(&self) -> Result<ModelFiles> {
        let files = ModelFiles::in_dir(&self.dir);
        if let Some(first) = files.missing().first() {
            return fail(format!(
                "model {}: missing {} (models dir: see `vc-cli models list`)",
                self.id,
                first.display()
            ));
        }
        Ok(files)
    }
}

/// Resolves `--model`: a path to a model folder, a manifest id, or a folder name under the models directory;
/// `None` is the manifest's default model.
pub fn resolve_model(arg: Option<&str>, models_dir: &Path) -> Result<ModelRef> {
    let manifest = Manifest::compiled()?;
    let Some(arg) = arg else {
        let spec = manifest.default_spec()?;
        return Ok(ModelRef {
            id: spec.id.clone(),
            dir: models_dir.join(spec.dir_name()),
        });
    };
    let as_path = Path::new(arg);
    if as_path.is_dir() {
        let canon = std::fs::canonicalize(as_path)?;
        let id = canon
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned)
            .ok_or("cannot derive a model id from that path")?;
        return Ok(ModelRef { id, dir: canon });
    }
    if let Ok(spec) = manifest.model(arg) {
        return Ok(ModelRef {
            id: spec.id.clone(),
            dir: models_dir.join(spec.dir_name()),
        });
    }
    let dir = models_dir.join(arg);
    if dir.is_dir() {
        return Ok(ModelRef {
            id: arg.to_owned(),
            dir,
        });
    }
    fail(format!(
        "unknown model {arg:?}: not a folder, a manifest id or a folder under {}",
        models_dir.display()
    ))
}

/// A database holds vectors made with one windowing; refuse to mix (stride / cap change the stored windows).
pub fn check_windowing(store: &Store, windows: &WindowConfig) -> Result {
    let key = windowing_key(windows);
    match store.get_meta("windowing")? {
        None => Ok(store.set_meta("windowing", &key)?),
        Some(stored) if stored == key => Ok(()),
        Some(stored) => fail(format!(
            "this database was scanned with windowing {stored}, not {key}: use another --db for another --stride / --cap"
        )),
    }
}

/// Adds `folder` as a root (or finds it) and returns its id.
pub fn ensure_root(store: &Store, folder: &Path) -> Result<RootId> {
    match add_root(store, &SystemVolumes, folder, now())? {
        RootAdded::Added { root_id, .. } | RootAdded::AlreadyAdded { root_id, .. } => Ok(root_id),
        RootAdded::RebindProposed { path, .. } => fail(format!(
            "{} is on a volume that looks like a stored one with a new id; resolve that in the app first",
            path.display()
        )),
    }
}

/// Scan settings shared by `scan` and `eval`.
pub struct ScanSetup<'a> {
    pub db: &'a Path,
    pub model: &'a ModelRef,
    pub windows: &'a WindowConfig,
    pub device: Device,
    pub quiet: bool,
}

/// Scans `roots` into the database with the model; prints progress and a report per root.
pub fn scan_roots(setup: &ScanSetup<'_>, roots: &[RootId]) -> Result {
    let files = setup.model.files()?;
    let spool_dir = setup.db.with_file_name(format!(
        "{}.spool",
        setup
            .db
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("library")
    ));
    let spool = Spool::new(spool_dir);
    let cleared = spool.clear_stale()?;
    if cleared > 0 {
        eprintln!("removed {cleared} stale spool file(s)");
    }
    let encoder = AudioEncoder::load(&files.audio, preference(setup.device))?;
    let embedder: Box<dyn AudioEmbedder> =
        Box::new(ClapAudioEmbedder::new(encoder, setup.model.id.clone()));
    let volumes: Arc<dyn VolumeProvider> = Arc::new(SystemVolumes);
    let ctx = ScanContext {
        db_path: setup.db.to_path_buf(),
        volumes,
        embedder: Arc::new(Mutex::new(embedder)),
        index: None,
        spool,
        config: ScanConfig {
            audio: AudioOptions {
                windows: setup.windows.clone(),
                ..AudioOptions::default()
            },
            ..ScanConfig::default()
        },
    };
    let cancel = AtomicBool::new(false);
    let last = Mutex::new(Instant::now());
    let quiet = setup.quiet;
    let progress = move |p: &ScanProgress| {
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        if !quiet && last.elapsed() >= Duration::from_secs(5) {
            *last = Instant::now();
            eprintln!(
                "  {:?}: {}/{} files, {} embedded ({} windows), {} errors | {}",
                p.phase,
                p.files_done,
                p.files_found,
                p.embedded,
                p.windows,
                p.errors,
                p.current.as_deref().unwrap_or("")
            );
        }
    };
    for &root in roots {
        eprintln!("scanning root {} with {}", root.0, setup.model.id);
        let report = scan_root(&ctx, root, &cancel, &progress);
        print_report(&report);
        if let ScanOutcome::Failed { error } = &report.outcome {
            return fail(format!("scan of root {} failed: {error}", root.0));
        }
    }
    Ok(())
}

fn print_report(r: &ScanReport) {
    let p = &r.progress;
    eprintln!(
        "  {:?} in {:.1?}: {} files ({} skipped unchanged, {} duplicates), {} embedded / {} windows, {} errors, device {}",
        r.outcome,
        r.elapsed,
        p.files_found,
        p.skipped,
        p.duplicates,
        p.embedded,
        p.windows,
        p.errors,
        p.device.as_deref().unwrap_or("-")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_inside_the_library_is_refused_even_before_its_folder_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        std::fs::create_dir_all(lib.join("Pack")).unwrap();
        assert!(check_db_outside(&lib.join("x.db"), &lib).is_err());
        assert!(check_db_outside(&lib.join("new").join("deeper").join("x.db"), &lib).is_err());
        assert!(check_db_outside(&lib.join("Pack").join("x.db"), &lib).is_err());
        assert!(!lib.join("new").exists(), "the check creates nothing");
        assert!(check_db_outside(&tmp.path().join("eval").join("x.db"), &lib).is_ok());
        assert!(check_db_outside(&tmp.path().join("lib2.db"), &lib).is_ok());
        assert!(check_db_outside(&lib.join("x.db"), &tmp.path().join("missing")).is_ok());
    }
}

//! Status, progress and cancellation types, plus the on-disk record of which files were hash-verified.

use std::collections::BTreeMap;
use std::fs::{self, File, Metadata};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::error::ModelsError;
use super::manifest::{FileRole, FileSpec, ModelSpec};

/// State of one model file (PLAN section 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileState {
    /// Not on disk (a `.part` file may exist: see [`FileStatus::partial_bytes`]).
    Missing,
    /// A download of this file is running.
    Downloading,
    /// This file is being hashed. [`ModelManager::status`](super::ModelManager::status) also reports this for a file
    /// that is on disk with the right size but has not been hashed yet (for example one copied in by hand): call
    /// [`ModelManager::verify`](super::ModelManager::verify) to settle it into `Ready` or `Corrupt`.
    Verifying,
    /// On disk, right size, SHA-256 matches the manifest.
    Ready,
    /// On disk but the wrong size or hash; downloading again replaces it.
    Corrupt,
}

/// One file of a model as the Setup screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStatus {
    /// Role of the file.
    pub role: FileRole,
    /// Path relative to the model directory.
    pub path: String,
    /// Size the manifest pins.
    pub size: u64,
    /// Current state.
    pub state: FileState,
    /// Bytes of an interrupted download that the next download resumes from (0 when none).
    pub partial_bytes: u64,
}

/// Status of a whole model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelStatus {
    /// Manifest id.
    pub id: String,
    /// Name shown in the UI.
    pub display_name: String,
    /// Pinned revision.
    pub revision: String,
    /// Total size of all files.
    pub total_size: u64,
    /// Bytes still to download for files that are not `Ready` (partial downloads count as already fetched).
    pub bytes_to_download: u64,
    /// Worst state across the files: Downloading, Verifying, Corrupt, Missing, else Ready.
    pub state: FileState,
    /// The files, in manifest order.
    pub files: Vec<FileStatus>,
}

impl ModelStatus {
    /// `true` when every file is `Ready`.
    pub fn is_ready(&self) -> bool {
        self.state == FileState::Ready
    }

    pub(crate) fn overall(files: &[FileStatus]) -> FileState {
        for s in [
            FileState::Downloading,
            FileState::Verifying,
            FileState::Corrupt,
            FileState::Missing,
        ] {
            if files.iter().any(|f| f.state == s) {
                return s;
            }
        }
        FileState::Ready
    }
}

/// What a [`Progress`] report is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// Bytes arriving from the network.
    Downloading,
    /// Hashing a file.
    Verifying,
    /// Copying an imported file into the models directory (hashing as it goes).
    Importing,
}

/// A progress report, throttled to about 10 per second plus one at every file boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// Model being processed.
    pub model_id: String,
    /// File being processed (manifest path).
    pub path: String,
    /// What is happening to it.
    pub phase: Phase,
    /// Bytes of this file done in this phase.
    pub file_done: u64,
    /// Size of this file.
    pub file_total: u64,
    /// Bytes done across all files of this operation.
    pub overall_done: u64,
    /// Bytes the whole operation covers.
    pub overall_total: u64,
}

/// Cooperative cancellation; clones share the flag.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// A fresh, not-cancelled token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks every operation holding a clone to stop.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether [`CancelToken::cancel`] was called.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    pub(crate) fn check(&self) -> Result<(), ModelsError> {
        if self.is_cancelled() {
            Err(ModelsError::Cancelled)
        } else {
            Ok(())
        }
    }
}

const REPORT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// Throttles progress callbacks and tells the manager which file is in flight.
pub(crate) struct Reporter<'a> {
    cb: &'a mut dyn FnMut(&Progress),
    active: Option<&'a ActiveOp>,
    p: Progress,
    counts_toward_overall: bool,
    overall_base: u64,
    last: Option<Instant>,
}

impl<'a> Reporter<'a> {
    pub(crate) fn new(
        cb: &'a mut dyn FnMut(&Progress),
        active: Option<&'a ActiveOp>,
        model_id: &str,
    ) -> Self {
        Self {
            cb,
            active,
            p: Progress {
                model_id: model_id.to_owned(),
                path: String::new(),
                phase: Phase::Downloading,
                file_done: 0,
                file_total: 0,
                overall_done: 0,
                overall_total: 0,
            },
            counts_toward_overall: true,
            overall_base: 0,
            last: None,
        }
    }

    /// Starts a new overall total (bytes the next files will cover).
    pub(crate) fn plan(&mut self, overall_total: u64) {
        self.p.overall_total = overall_total;
        self.p.overall_done = 0;
        self.overall_base = 0;
    }

    /// Starts a file or a new phase of it. `counts` says whether the bytes of this phase advance the overall total.
    pub(crate) fn begin(&mut self, path: &str, total: u64, phase: Phase, done: u64, counts: bool) {
        self.p.path = path.to_owned();
        self.p.phase = phase;
        self.p.file_total = total;
        self.counts_toward_overall = counts;
        if let Some(a) = self.active {
            a.set_current(path, state_of(phase));
        }
        self.set(done);
        self.emit();
    }

    /// Ends the current file: its full size now counts toward the overall base.
    pub(crate) fn end_file(&mut self) {
        self.overall_base += self.p.file_total;
        self.p.overall_done = self.overall_base;
        if let Some(a) = self.active {
            a.clear_current();
        }
        self.emit();
    }

    pub(crate) fn tick(&mut self, done: u64) {
        self.set(done);
        if self.last.is_none_or(|t| t.elapsed() >= REPORT_INTERVAL) {
            self.emit();
        }
    }

    fn set(&mut self, done: u64) {
        self.p.file_done = done;
        let in_file = if self.counts_toward_overall {
            done
        } else {
            self.p.file_total
        };
        self.p.overall_done = self.overall_base + in_file;
    }

    pub(crate) fn emit(&mut self) {
        self.last = Some(Instant::now());
        (self.cb)(&self.p);
    }
}

fn state_of(phase: Phase) -> FileState {
    match phase {
        Phase::Downloading | Phase::Importing => FileState::Downloading,
        Phase::Verifying => FileState::Verifying,
    }
}

/// The file an operation is working on right now, for the status overlay.
#[derive(Default)]
pub(crate) struct ActiveOp {
    current: std::sync::Mutex<Option<(String, FileState)>>,
}

impl ActiveOp {
    pub(crate) fn set_current(&self, path: &str, state: FileState) {
        if let Ok(mut g) = self.current.lock() {
            *g = Some((path.to_owned(), state));
        }
    }

    pub(crate) fn clear_current(&self) {
        if let Ok(mut g) = self.current.lock() {
            *g = None;
        }
    }

    pub(crate) fn current(&self) -> Option<(String, FileState)> {
        self.current.lock().ok().and_then(|g| g.clone())
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Verification records

const RECORD_FILE: &str = ".verified.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    /// SHA-256 observed when the file was hashed (equal to the manifest's when the file is good).
    sha256: String,
    size: u64,
    mtime_ms: u64,
}

/// Which files of a model directory were hashed, with the (size, mtime) they had then, so that status checks do not
/// re-hash 500 MB every time. A changed size or mtime invalidates the record.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Records {
    files: BTreeMap<String, Record>,
}

/// What the records say about a file on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Known {
    Good,
    Bad,
    Unknown,
}

fn stamp(meta: &Metadata) -> (u64, u64) {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    (meta.len(), mtime)
}

impl Records {
    pub(crate) fn load(model_dir: &Path) -> Self {
        fs::read_to_string(model_dir.join(RECORD_FILE))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub(crate) fn known(&self, spec: &FileSpec, meta: &Metadata) -> Known {
        let (size, mtime_ms) = stamp(meta);
        match self.files.get(&spec.path) {
            Some(r) if r.size == size && r.mtime_ms == mtime_ms => {
                if r.sha256 == spec.sha256 {
                    Known::Good
                } else {
                    Known::Bad
                }
            }
            _ => Known::Unknown,
        }
    }

    /// Records the digest observed for the file at `path` as it is on disk now, and saves.
    pub(crate) fn observe(
        &mut self,
        model_dir: &Path,
        spec: &FileSpec,
        path: &Path,
        observed_sha256: &str,
    ) -> Result<(), ModelsError> {
        let meta = fs::metadata(path).map_err(|e| ModelsError::io(path, e))?;
        let (size, mtime_ms) = stamp(&meta);
        self.files.insert(
            spec.path.clone(),
            Record {
                sha256: observed_sha256.to_owned(),
                size,
                mtime_ms,
            },
        );
        self.save(model_dir)
    }

    pub(crate) fn save(&self, model_dir: &Path) -> Result<(), ModelsError> {
        let path = model_dir.join(RECORD_FILE);
        let tmp = model_dir.join(format!("{RECORD_FILE}.tmp"));
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| ModelsError::io(&path, std::io::Error::other(e)))?;
        fs::write(&tmp, json).map_err(|e| ModelsError::io(&tmp, e))?;
        fs::rename(&tmp, &path).map_err(|e| ModelsError::io(&path, e))
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Files

pub(crate) fn file_path(model_dir: &Path, spec: &FileSpec) -> PathBuf {
    spec.path
        .split('/')
        .fold(model_dir.to_path_buf(), |p, c| p.join(c))
}

pub(crate) fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}

/// Scratch file of an import: never the downloader's `.part`, so an import cannot clobber a resumable download.
pub(crate) fn import_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".import");
    dest.with_file_name(name)
}

pub(crate) fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |m| m.len())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// SHA-256 of a file; `on_bytes` gets the running total. Checks `cancel` between chunks.
pub(crate) fn sha256_file(
    path: &Path,
    cancel: &CancelToken,
    on_bytes: impl FnMut(u64),
) -> Result<String, ModelsError> {
    let mut f = File::open(path).map_err(|e| ModelsError::io(path, e))?;
    sha256_reader(&mut f, path, cancel, on_bytes)
}

/// SHA-256 of what is left to read in `f` (`path` is only for error messages).
pub(crate) fn sha256_reader(
    f: &mut File,
    path: &Path,
    cancel: &CancelToken,
    mut on_bytes: impl FnMut(u64),
) -> Result<String, ModelsError> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        cancel.check()?;
        let n = f.read(&mut buf).map_err(|e| ModelsError::io(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        done += n as u64;
        on_bytes(done);
    }
    Ok(hex(&hasher.finalize()))
}

/// Copies `src` to `dst` (created/truncated) while hashing; returns (sha256, bytes).
pub(crate) fn copy_hashed(
    src: &Path,
    dst: &Path,
    cancel: &CancelToken,
    mut on_bytes: impl FnMut(u64),
) -> Result<(String, u64), ModelsError> {
    let mut input = File::open(src).map_err(|e| ModelsError::io(src, e))?;
    let mut out = File::create(dst).map_err(|e| ModelsError::io(dst, e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        cancel.check()?;
        let n = input.read(&mut buf).map_err(|e| ModelsError::io(src, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|e| ModelsError::io(dst, e))?;
        done += n as u64;
        on_bytes(done);
    }
    out.sync_all().map_err(|e| ModelsError::io(dst, e))?;
    Ok((hex(&hasher.finalize()), done))
}

/// Quick state of a file on disk: no hashing, only size and the verification records.
pub(crate) fn quick_state(
    model_dir: &Path,
    spec: &FileSpec,
    records: &Records,
) -> (FileState, u64) {
    let path = file_path(model_dir, spec);
    let partial = file_len(&part_path(&path));
    let state = match fs::metadata(&path) {
        Err(_) => FileState::Missing,
        Ok(m) if !m.is_file() || m.len() != spec.size => FileState::Corrupt,
        Ok(m) => match records.known(spec, &m) {
            Known::Good => FileState::Ready,
            Known::Bad => FileState::Corrupt,
            Known::Unknown => FileState::Verifying,
        },
    };
    (state, partial)
}

pub(crate) fn status_of(spec: &ModelSpec, files: Vec<FileStatus>) -> ModelStatus {
    let bytes_to_download = files
        .iter()
        .filter(|f| f.state != FileState::Ready && f.state != FileState::Verifying)
        .map(|f| f.size.saturating_sub(f.partial_bytes))
        .sum();
    ModelStatus {
        id: spec.id.clone(),
        display_name: spec.display_name.clone(),
        revision: spec.revision.clone(),
        total_size: spec.total_size(),
        bytes_to_download,
        state: ModelStatus::overall(&files),
        files,
    }
}

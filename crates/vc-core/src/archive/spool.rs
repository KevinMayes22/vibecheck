//! Spooling inner (nested) zips to the internal drive so they can be opened as zips (PLAN section 2: `spool\`).
//!
//! An inner zip is a deflate stream inside the outer zip and a zip reader needs random access, so the scanner copies
//! it (`io::copy`, size + CRC32 verified) to `%LOCALAPPDATA%\VibeCheck\spool\`, opens the copy, and the copy is
//! deleted when the [`SpooledZip`] is dropped. Nothing is ever written next to the outer zip.

use std::fs::{self, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::models::CancelToken;

use super::entry::{FileZipReader, ZipEntry, ZipReader};
use super::error::{ArchiveError, CancelledIo};

/// Free space kept in reserve on the internal drive beyond the bytes being written: 256 MiB.
pub const DEFAULT_HEADROOM: u64 = 256 << 20;

/// File-name prefix of everything this module creates, so [`Spool::clear_stale`] only touches its own files.
const PREFIX: &str = "vc-spool-";

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// `%LOCALAPPDATA%\VibeCheck`, if the variable is set.
pub fn default_app_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(crate::APP_NAME))
}

/// `%LOCALAPPDATA%\VibeCheck\spool`.
pub fn default_spool_dir() -> Option<PathBuf> {
    default_app_dir().map(|d| d.join("spool"))
}

/// Fails with [`ArchiveError::InsufficientSpace`] unless `dir`'s volume has `bytes + headroom` free for this user.
/// `dir` must exist.
pub fn ensure_free_space(dir: &Path, bytes: u64, headroom: u64) -> Result<(), ArchiveError> {
    check_free_space(dir, bytes, headroom, fs4::available_space(dir)?)
}

/// [`ensure_free_space`] with the free space already measured (`available` bytes).
pub(crate) fn check_free_space(
    dir: &Path,
    bytes: u64,
    headroom: u64,
    available: u64,
) -> Result<(), ArchiveError> {
    let needed = bytes.saturating_add(headroom);
    if available < needed {
        return Err(ArchiveError::InsufficientSpace {
            dir: dir.to_path_buf(),
            needed,
            available,
        });
    }
    Ok(())
}

/// A unique, not yet existing file name in `dir` for temporary data.
pub(crate) fn temp_path(dir: &Path, tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{PREFIX}{}-{n}-{tag}.part", std::process::id()))
}

/// A temporary file that is deleted when dropped (including while unwinding from a panic) unless
/// [`TempFile::keep`] was called.
#[derive(Debug)]
pub(crate) struct TempFile(Option<PathBuf>);

impl TempFile {
    /// Guards `path`: it is deleted when the guard drops unless [`TempFile::keep`] was called.
    pub(crate) fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    pub(crate) fn path(&self) -> &Path {
        self.0.as_deref().unwrap_or(Path::new(""))
    }

    /// Stops deleting the file (it was renamed into place).
    pub(crate) fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

/// Fails every write with a [`CancelledIo`] marker once `cancel` is set, so a long `io::copy` stops within one chunk.
struct CancelWriter<'a, W> {
    inner: W,
    cancel: Option<&'a CancelToken>,
}

impl<W: Write> Write for CancelWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(io::Error::other(CancelledIo));
        }
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Copies `entry` of `source` into a new file at `dest` (which must not exist), verifying size and CRC32. The file
/// is guarded from the moment it is created: on any failure, or a panic mid-copy, it is removed. On success the
/// returned guard owns it. When `cancel` is set the copy stops with [`ArchiveError::Cancelled`] and the file is
/// removed.
pub(crate) fn copy_entry_to_new_file<R: Read + Seek>(
    source: &mut ZipReader<R>,
    entry: &ZipEntry,
    dest: &Path,
    cancel: Option<&CancelToken>,
    progress: &mut dyn FnMut(u64),
) -> Result<TempFile, ArchiveError> {
    let file = OpenOptions::new().write(true).create_new(true).open(dest)?;
    // Declared before the writer so the handle is closed before the guard deletes the file (Windows cannot delete an
    // open file).
    let guard = TempFile(Some(dest.to_path_buf()));
    let mut out = CancelWriter {
        inner: BufWriter::with_capacity(1 << 20, file),
        cancel,
    };
    source.copy_entry(entry, &mut out, progress)?;
    out.flush()?;
    drop(out);
    Ok(guard)
}

/// The spool directory.
#[derive(Debug, Clone)]
pub struct Spool {
    dir: PathBuf,
    headroom: u64,
}

impl Spool {
    /// A spool in `dir` (created on first use) with [`DEFAULT_HEADROOM`].
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            headroom: DEFAULT_HEADROOM,
        }
    }

    /// Sets the free-space reserve kept beyond the spooled bytes.
    pub fn with_headroom(mut self, bytes: u64) -> Self {
        self.headroom = bytes;
        self
    }

    /// The spool directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Removes leftovers of a previous run (crash or kill mid-scan). Call once at startup, before any scan.
    /// Returns how many files were removed. Only files this module created are touched.
    pub fn clear_stale(&self) -> io::Result<usize> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e),
        };
        let mut removed = 0;
        for entry in entries {
            let entry = entry?;
            let ours = entry.file_name().to_string_lossy().starts_with(PREFIX);
            if ours && entry.file_type()?.is_file() && fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Spools the inner zip `entry` of the on-disk zip `outer` and opens it. `progress` receives bytes copied so far
    /// (of `entry.size`). Fails with [`ArchiveError::TooDeep`] if `outer` is itself an inner zip, with
    /// [`ArchiveError::InsufficientSpace`] before writing anything if the internal drive is short of space, and
    /// with a CRC/size mismatch if the copy does not verify. The spooled file is deleted when the result drops.
    pub fn spool<R: Read + Seek>(
        &self,
        outer: &mut ZipReader<R>,
        entry: &ZipEntry,
        progress: &mut dyn FnMut(u64),
    ) -> Result<SpooledZip, ArchiveError> {
        outer.check_inner(entry)?;
        fs::create_dir_all(&self.dir)?;
        ensure_free_space(&self.dir, entry.size, self.headroom)?;
        let path = temp_path(&self.dir, &format!("{:08x}", entry.crc32));
        // The guard owns the file from its creation and deletes it on every path out.
        let file = copy_entry_to_new_file(outer, entry, &path, None, progress)?;
        let reader = ZipReader::open_with(file.path(), true)?;
        Ok(SpooledZip {
            reader,
            file,
            entry: entry.clone(),
        })
    }
}

/// An inner zip spooled to the internal drive and opened. The spooled copy is deleted on drop.
#[derive(Debug)]
pub struct SpooledZip {
    // Field order matters: fields drop in declaration order, so the reader (and its file handle) is closed before
    // `file` deletes the copy. Windows cannot delete a file that is still open without share-delete.
    reader: FileZipReader,
    file: TempFile,
    entry: ZipEntry,
}

impl SpooledZip {
    /// The opened inner zip (nested: its own `.zip` entries are too deep).
    pub fn reader(&mut self) -> &mut FileZipReader {
        &mut self.reader
    }

    /// Where the copy lives (inside the spool directory).
    pub fn path(&self) -> &Path {
        self.file.path()
    }

    /// The outer-zip entry this inner zip came from.
    pub fn entry(&self) -> &ZipEntry {
        &self.entry
    }
}

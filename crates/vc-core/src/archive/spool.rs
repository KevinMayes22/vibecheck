//! Spooling inner (nested) zips to the internal drive so they can be opened as zips (PLAN section 2: `spool\`).
//!
//! An inner zip is a deflate stream inside the outer zip and a zip reader needs random access, so the scanner copies
//! it (`io::copy`, size + CRC32 verified) to `%LOCALAPPDATA%\VibeCheck\spool\`, opens the copy, and the copy is
//! deleted when the [`SpooledZip`] is dropped. Nothing is ever written next to the outer zip.

use std::fs::{self, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::entry::{FileZipReader, ZipEntry, ZipReader};
use super::error::ArchiveError;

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
    let available = fs4::available_space(dir)?;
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

/// Copies `entry` of `source` into a new file at `dest` (which must not exist), verifying size and CRC32. On any
/// failure the partial file is removed.
pub(crate) fn copy_entry_to_new_file<R: Read + Seek>(
    source: &mut ZipReader<R>,
    entry: &ZipEntry,
    dest: &Path,
    progress: &mut dyn FnMut(u64),
) -> Result<(), ArchiveError> {
    let file = OpenOptions::new().write(true).create_new(true).open(dest)?;
    let result = (|| {
        let mut out = BufWriter::with_capacity(1 << 20, file);
        source.copy_entry(entry, &mut out, progress)?;
        out.flush()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(dest);
    }
    result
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
        copy_entry_to_new_file(outer, entry, &path, progress)?;
        // From here on the guard owns the file and deletes it on every path out.
        let file = SpoolFile(path);
        let reader = ZipReader::open_with(&file.0, true)?;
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
    file: SpoolFile,
    entry: ZipEntry,
}

impl SpooledZip {
    /// The opened inner zip (nested: its own `.zip` entries are too deep).
    pub fn reader(&mut self) -> &mut FileZipReader {
        &mut self.reader
    }

    /// Where the copy lives (inside the spool directory).
    pub fn path(&self) -> &Path {
        &self.file.0
    }

    /// The outer-zip entry this inner zip came from.
    pub fn entry(&self) -> &ZipEntry {
        &self.entry
    }
}

/// Deletes the spooled copy when dropped.
#[derive(Debug)]
struct SpoolFile(PathBuf);

impl Drop for SpoolFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

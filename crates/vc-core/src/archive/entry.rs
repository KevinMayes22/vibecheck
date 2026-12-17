//! Listing a zip from its central directory and streaming entries with CRC32 + size verification.

use std::borrow::Cow;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek};
use std::path::Path;

use zip::ZipArchive;
use zip::result::ZipError;

use super::error::{ArchiveError, Integrity, from_io, from_zip};
use crate::audio::{
    self, AnalyzedAudio, AudioError, AudioOptions, LoadedSource, extension_of, is_junk_path,
};

/// Entries declaring more than this many uncompressed bytes must not compress better than [`MAX_RATIO`].
pub const RATIO_CHECK_MIN_SIZE: u64 = 64 << 20;

/// Largest uncompressed/compressed ratio accepted for entries above [`RATIO_CHECK_MIN_SIZE`]. Audio and zips of
/// audio compress by 1-3x; anything near 50x that large is a zip bomb, not a pack.
pub const MAX_RATIO: u64 = 50;

/// What a listed entry is. Everything else (directories, junk, non-audio files) is left out of the listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryKind {
    /// A supported audio file (decoded by `vc-core::audio`).
    Audio,
    /// An inner `.zip`: read through the spool when the outer zip is on disk, too deep inside an inner zip.
    Zip,
}

/// Content identity of an entry: the dedupe key (PLAN section 4), free from the central directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryIdentity {
    /// Uncompressed size in bytes.
    pub size: u64,
    /// CRC32 of the uncompressed bytes.
    pub crc32: u32,
}

/// One entry from a zip's central directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    /// Index in the central directory (valid for the [`ZipReader`] that listed it).
    pub index: usize,
    /// Path inside the zip as stored (zip-root-relative, normally `/`-separated). Store it verbatim.
    pub path: String,
    /// Audio or inner zip.
    pub kind: EntryKind,
    /// Uncompressed size in bytes.
    pub size: u64,
    /// Compressed size in bytes.
    pub compressed_size: u64,
    /// CRC32 of the uncompressed bytes.
    pub crc32: u32,
    /// Compression method name (`Stored`, `Deflated`, `Deflate64`, `Bzip2`, `Zstd`, `Lzma`, `Xz`, ...).
    pub compression: String,
    /// False if this build cannot decompress `compression`.
    pub compression_supported: bool,
    /// The entry is encrypted (never read).
    pub encrypted: bool,
    /// Modification time as unix seconds. Zip stores a local DOS time without a zone; it is taken as UTC, which is
    /// stable across scans (all change detection needs). `None` if the zip has no valid time.
    pub mtime: Option<i64>,
}

impl ZipEntry {
    /// `(size, crc32)` dedupe key.
    pub fn identity(&self) -> EntryIdentity {
        EntryIdentity {
            size: self.size,
            crc32: self.crc32,
        }
    }

    /// Last path component (the file name a DAW should see).
    pub fn file_name(&self) -> &str {
        self.path
            .rsplit(['/', '\\'])
            .find(|p| !p.is_empty())
            .unwrap_or(&self.path)
    }

    /// The typed "skipped" error reading this entry would produce, if any (encrypted / unsupported compression /
    /// suspicious compression ratio). Nesting depth is checked by [`ZipReader::check_inner`].
    pub fn skip_error(&self) -> Option<ArchiveError> {
        if self.size > RATIO_CHECK_MIN_SIZE && self.size / MAX_RATIO > self.compressed_size {
            Some(ArchiveError::SuspiciousRatio {
                entry: self.path.clone(),
                size: self.size,
                compressed_size: self.compressed_size,
            })
        } else if self.encrypted {
            Some(ArchiveError::Encrypted {
                entry: self.path.clone(),
            })
        } else if !self.compression_supported {
            Some(ArchiveError::UnsupportedCompression {
                entry: self.path.clone(),
                method: self.compression.clone(),
            })
        } else {
            None
        }
    }
}

/// Result of listing a zip: the audio and inner-zip entries plus counts of what was ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZipListing {
    /// Audio and inner-zip entries in central-directory order.
    pub entries: Vec<ZipEntry>,
    /// Litter ignored silently: `__MACOSX/`, `._*`, `.DS_Store` (including `._x.zip` and `__MACOSX/x.zip`).
    pub junk: usize,
    /// Other non-audio files ignored silently (PDF, PNG, ...).
    pub other: usize,
    /// Directory and symlink records.
    pub dirs: usize,
}

impl ZipListing {
    /// Audio entries only.
    pub fn audio(&self) -> impl Iterator<Item = &ZipEntry> {
        self.entries.iter().filter(|e| e.kind == EntryKind::Audio)
    }

    /// Inner-zip entries only.
    pub fn inner_zips(&self) -> impl Iterator<Item = &ZipEntry> {
        self.entries.iter().filter(|e| e.kind == EntryKind::Zip)
    }
}

/// Returns `true` if `path` names a zip file (by extension, any case). Junk is not considered here: use
/// [`crate::audio::is_junk_path`] as well (the listing does).
pub fn is_zip_path(path: &str) -> bool {
    extension_of(path).is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

/// Classifies a zip-root-relative entry path; `None` means "ignore silently".
fn classify(path: &str) -> Option<EntryKind> {
    if is_junk_path(path) {
        None
    } else if audio::has_supported_extension(path) {
        Some(EntryKind::Audio)
    } else if is_zip_path(path) {
        Some(EntryKind::Zip)
    } else {
        None
    }
}

/// An open zip (an on-disk zip, or a spooled inner zip). Only ever reads; nothing is written to the zip.
pub struct ZipReader<R: Read + Seek> {
    archive: ZipArchive<R>,
    nested: bool,
}

impl<R: Read + Seek> std::fmt::Debug for ZipReader<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZipReader")
            .field("records", &self.archive.len())
            .field("nested", &self.nested)
            .finish()
    }
}

/// A zip read from a file.
pub type FileZipReader = ZipReader<BufReader<File>>;

impl ZipReader<BufReader<File>> {
    /// Opens an on-disk (outer) zip read-only and reads its central directory.
    pub fn open(path: &Path) -> Result<Self, ArchiveError> {
        Self::open_with(path, false)
    }

    /// Opens a zip file read-only; `nested` marks a spooled inner zip.
    pub(crate) fn open_with(path: &Path, nested: bool) -> Result<Self, ArchiveError> {
        let file = File::open(path)?;
        Self::new(BufReader::with_capacity(1 << 16, file), nested)
    }
}

impl<R: Read + Seek> ZipReader<R> {
    /// Reads the central directory of `reader`. `nested` marks an inner zip, whose own `.zip` entries are too deep.
    pub fn new(reader: R, nested: bool) -> Result<Self, ArchiveError> {
        let archive = ZipArchive::new(reader).map_err(|e| from_zip(e, ""))?;
        Ok(Self { archive, nested })
    }

    /// True for an inner (spooled) zip.
    pub fn is_nested(&self) -> bool {
        self.nested
    }

    /// Number of central-directory records (including junk and directories).
    pub fn len(&self) -> usize {
        self.archive.len()
    }

    /// True if the zip has no records at all.
    pub fn is_empty(&self) -> bool {
        self.archive.is_empty()
    }

    /// Lists audio and inner-zip entries from the central directory (no entry data is read). Junk and other
    /// non-audio files are counted, not listed.
    pub fn list(&self) -> Result<ZipListing, ArchiveError> {
        let mut listing = ZipListing::default();
        for index in 0..self.archive.len() {
            let entry = self
                .archive
                .by_index_data(index)
                .map_err(|e| from_zip(e, ""))?;
            if entry.is_dir() || entry.is_symlink() {
                listing.dirs += 1;
                continue;
            }
            let path = entry_name(entry.name(), entry.name_raw());
            let Some(kind) = classify(&path) else {
                if is_junk_path(&path) {
                    listing.junk += 1;
                } else {
                    listing.other += 1;
                }
                continue;
            };
            let method = entry.compression();
            listing.entries.push(ZipEntry {
                index,
                kind,
                size: entry.size(),
                compressed_size: entry.compressed_size(),
                crc32: entry.crc32(),
                compression: format!("{method:?}"),
                compression_supported: zip::SUPPORTED_COMPRESSION_METHODS.contains(&method),
                encrypted: entry.encrypted(),
                mtime: entry.last_modified().and_then(dos_to_unix),
                path,
            });
        }
        Ok(listing)
    }

    /// Finds an audio or inner-zip entry by its stored path.
    pub fn find(&self, path: &str) -> Result<ZipEntry, ArchiveError> {
        let listing = self.list()?;
        if let Some(index) = self.archive.index_for_name(path)
            && let Some(e) = listing.entries.iter().find(|e| e.index == index)
        {
            return Ok(e.clone());
        }
        // Names that were not valid UTF-8 are listed lossily; match those by the listed name.
        listing
            .entries
            .into_iter()
            .find(|e| e.path == path)
            .ok_or_else(|| ArchiveError::EntryNotFound {
                entry: path.to_owned(),
            })
    }

    /// Opens an entry as a stream that fails at its end unless exactly `entry.size` bytes with `entry.crc32` were
    /// produced (and fails early on more bytes than declared). Encrypted and unsupported entries fail with their
    /// typed "skipped" error.
    pub fn open_entry(&mut self, entry: &ZipEntry) -> Result<impl Read + '_, ArchiveError> {
        if let Some(e) = entry.skip_error() {
            return Err(e);
        }
        let file = self
            .archive
            .by_index(entry.index)
            .map_err(|e| from_zip(e, &entry.path))?;
        Ok(VerifyingReader::new(file, entry))
    }

    /// Copies an entry to `out` with `io::copy`, verifying size and CRC32. Returns the bytes copied.
    pub fn copy_entry<W: io::Write>(
        &mut self,
        entry: &ZipEntry,
        out: &mut W,
        progress: &mut dyn FnMut(u64),
    ) -> Result<u64, ArchiveError> {
        let reader = self.open_entry(entry)?;
        let mut reader = ProgressReader::new(reader, progress);
        io::copy(&mut reader, out).map_err(from_io)
    }

    /// Reads an audio entry into memory (at most `max_bytes`), verifying the central-directory size and CRC32 and
    /// cross-checking them against the CRC32 computed by the audio loader.
    pub fn load_entry(
        &mut self,
        entry: &ZipEntry,
        max_bytes: u64,
    ) -> Result<LoadedSource, ArchiveError> {
        if entry.kind != EntryKind::Audio {
            return Err(ArchiveError::WrongEntryKind {
                entry: entry.path.clone(),
                reason: "not an audio entry",
            });
        }
        if entry.size > max_bytes {
            return Err(ArchiveError::Audio(AudioError::TooLarge {
                size: entry.size,
                limit: max_bytes,
            }));
        }
        let reader = self.open_entry(entry)?;
        let loaded = audio::load_reader_with_hint(reader, max_bytes, entry.size)?;
        if loaded.size() != entry.size {
            return Err(ArchiveError::SizeMismatch {
                entry: entry.path.clone(),
                expected: entry.size,
                actual: loaded.size(),
            });
        }
        if loaded.crc32 != entry.crc32 {
            return Err(ArchiveError::CrcMismatch {
                entry: entry.path.clone(),
                expected: entry.crc32,
                actual: loaded.crc32,
            });
        }
        Ok(loaded)
    }

    /// Loads, verifies and analyses an audio entry (decode, resample, windows, tags).
    pub fn analyze_entry(
        &mut self,
        entry: &ZipEntry,
        opts: &AudioOptions,
    ) -> Result<AnalyzedAudio, ArchiveError> {
        let loaded = self.load_entry(entry, opts.max_input_bytes)?;
        Ok(audio::analyze_loaded(
            &loaded,
            extension_of(&entry.path),
            opts,
        )?)
    }

    /// Checks that `entry` can be opened as an inner zip: it must be a zip entry of an on-disk zip
    /// ([`ArchiveError::TooDeep`] inside an inner zip), not encrypted and with a supported method.
    pub fn check_inner(&self, entry: &ZipEntry) -> Result<(), ArchiveError> {
        if entry.kind != EntryKind::Zip {
            return Err(ArchiveError::WrongEntryKind {
                entry: entry.path.clone(),
                reason: "not a zip entry",
            });
        }
        if self.nested {
            return Err(ArchiveError::TooDeep {
                entry: entry.path.clone(),
            });
        }
        if let Some(e) = entry.skip_error() {
            return Err(e);
        }
        Ok(())
    }
}

fn entry_name(name: Result<Cow<'_, str>, ZipError>, raw: &[u8]) -> String {
    match name {
        Ok(n) => n.into_owned(),
        Err(_) => String::from_utf8_lossy(raw).into_owned(),
    }
}

/// DOS date/time (taken as UTC) to unix seconds.
fn dos_to_unix(t: zip::DateTime) -> Option<i64> {
    if !t.is_valid() {
        return None;
    }
    let days = days_from_civil(
        i64::from(t.year()),
        i64::from(t.month()),
        i64::from(t.day()),
    );
    Some(
        days * 86_400
            + i64::from(t.hour()) * 3600
            + i64::from(t.minute()) * 60
            + i64::from(t.second()),
    )
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Wraps an entry stream: hashes every byte, refuses more bytes than declared, and at end of stream fails unless
/// size and CRC32 match the central directory. The `zip` crate checks the CRC too; its "Invalid checksum" error is
/// turned into the typed mismatch here.
struct VerifyingReader<R> {
    inner: R,
    hasher: crc32fast::Hasher,
    read: u64,
    expected_size: u64,
    expected_crc: u32,
    entry: String,
}

impl<R: Read> VerifyingReader<R> {
    fn new(inner: R, entry: &ZipEntry) -> Self {
        Self {
            inner,
            hasher: crc32fast::Hasher::new(),
            read: 0,
            expected_size: entry.size,
            expected_crc: entry.crc32,
            entry: entry.path.clone(),
        }
    }

    fn crc_error(&self) -> io::Error {
        io::Error::other(Integrity::Crc {
            entry: self.entry.clone(),
            expected: self.expected_crc,
            actual: self.hasher.clone().finalize(),
        })
    }

    fn size_error(&self, actual: u64) -> io::Error {
        io::Error::other(Integrity::Size {
            entry: self.entry.clone(),
            expected: self.expected_size,
            actual,
        })
    }
}

impl<R: Read> Read for VerifyingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let n = match self.inner.read(buf) {
            Ok(n) => n,
            Err(e)
                if e.kind() == io::ErrorKind::InvalidData && e.to_string().contains("checksum") =>
            {
                return Err(self.crc_error());
            }
            Err(e) => return Err(e),
        };
        if n == 0 {
            if self.read != self.expected_size {
                return Err(self.size_error(self.read));
            }
            if self.hasher.clone().finalize() != self.expected_crc {
                return Err(self.crc_error());
            }
            return Ok(0);
        }
        let total = self.read + n as u64;
        if total > self.expected_size {
            return Err(self.size_error(total));
        }
        self.hasher.update(&buf[..n]);
        self.read = total;
        Ok(n)
    }
}

/// Reports the running byte count to a callback.
pub(crate) struct ProgressReader<'p, R> {
    inner: R,
    done: u64,
    progress: &'p mut dyn FnMut(u64),
}

impl<'p, R> ProgressReader<'p, R> {
    pub(crate) fn new(inner: R, progress: &'p mut dyn FnMut(u64)) -> Self {
        Self {
            inner,
            done: 0,
            progress,
        }
    }
}

impl<R: Read> Read for ProgressReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.done += n as u64;
            (self.progress)(self.done);
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_entries() {
        assert_eq!(classify("Pack/a.wav"), Some(EntryKind::Audio));
        assert_eq!(classify("Pack/Inner.ZIP"), Some(EntryKind::Zip));
        assert_eq!(classify("__MACOSX/Pack/x.zip"), None);
        assert_eq!(classify("Pack/._x.zip"), None);
        assert_eq!(classify("Pack/._a.wav"), None);
        assert_eq!(classify("Pack/License.pdf"), None);
        assert_eq!(classify("Pack/.DS_Store"), None);
    }

    fn fake_entry(size: u64, crc32: u32) -> ZipEntry {
        ZipEntry {
            index: 0,
            path: "x.wav".into(),
            kind: EntryKind::Audio,
            size,
            compressed_size: size,
            crc32,
            compression: "Stored".into(),
            compression_supported: true,
            encrypted: false,
            mtime: None,
        }
    }

    fn read_all(data: &[u8], entry: &ZipEntry) -> Result<Vec<u8>, ArchiveError> {
        let mut out = Vec::new();
        VerifyingReader::new(data, entry)
            .read_to_end(&mut out)
            .map_err(from_io)?;
        Ok(out)
    }

    #[test]
    fn verifying_reader_checks_size_and_crc() {
        let data = b"0123456789";
        let crc = crc32fast::hash(data);
        assert_eq!(read_all(data, &fake_entry(10, crc)).unwrap(), data);
        assert!(matches!(
            read_all(data, &fake_entry(5, crc)),
            Err(ArchiveError::SizeMismatch {
                expected: 5,
                actual: 10,
                ..
            })
        ));
        assert!(matches!(
            read_all(data, &fake_entry(20, crc)),
            Err(ArchiveError::SizeMismatch {
                expected: 20,
                actual: 10,
                ..
            })
        ));
        assert!(matches!(
            read_all(data, &fake_entry(10, crc ^ 1)),
            Err(ArchiveError::CrcMismatch { actual, .. }) if actual == crc
        ));
    }

    #[test]
    fn skip_errors() {
        let mut e = fake_entry(1, 0);
        assert!(e.skip_error().is_none());
        e.compression_supported = false;
        e.compression = "Implode".into();
        assert!(matches!(
            e.skip_error(),
            Some(ArchiveError::UnsupportedCompression { .. })
        ));
        e.encrypted = true;
        assert!(e.skip_error().is_some_and(|e| e.is_skipped()));
    }

    #[test]
    fn compression_ratio_cap() {
        let mut e = fake_entry(RATIO_CHECK_MIN_SIZE + 1, 0);
        // Stored, or the 1-3x of real audio: fine.
        e.compressed_size = e.size;
        assert!(e.skip_error().is_none());
        e.compressed_size = e.size / 3;
        assert!(e.skip_error().is_none());
        e.compressed_size = e.size / MAX_RATIO;
        assert!(e.skip_error().is_none());
        // Over 50:1 and over 64 MiB declared: refused, as a skipped entry.
        e.compressed_size = e.size / MAX_RATIO - 1;
        let err = e.skip_error().unwrap();
        assert!(matches!(err, ArchiveError::SuspiciousRatio { .. }) && err.is_skipped());
        e.compressed_size = 0;
        assert!(e.skip_error().is_some());
        e.size = 4 << 40;
        e.compressed_size = 1 << 20;
        assert!(e.skip_error().is_some());
        // Small entries may compress as well as they like (silence, test tones).
        let mut small = fake_entry(RATIO_CHECK_MIN_SIZE, 0);
        small.compressed_size = 1;
        assert!(small.skip_error().is_none());
    }

    #[test]
    fn civil_days() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(2024, 1, 20), 19_742);
    }

    #[test]
    fn dos_time_conversion() {
        let t = zip::DateTime::from_date_and_time(2024, 1, 20, 1, 2, 4).unwrap();
        assert_eq!(dos_to_unix(t), Some(19_742 * 86_400 + 3600 + 120 + 4));
    }
}

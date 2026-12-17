//! Typed errors for the archive module. Nothing in `vc-core::archive` panics on bad input.

use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::audio::AudioError;

/// Why a zip, a zip entry or a cache operation failed.
///
/// [`ArchiveError::is_skipped`] marks the cases PLAN section 4 lists as "skipped" (encrypted entries, nesting deeper
/// than one level, compression methods we cannot decode): the scanner records them as scan errors and moves on.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    /// Reading or writing a file failed.
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    /// The file is not a readable zip (bad central directory, truncated, ...).
    #[error("not a readable zip: {0}")]
    Zip(String),
    /// The entry is encrypted; VibeCheck never asks for passwords. Skipped.
    #[error("{entry}: encrypted entry (skipped)")]
    Encrypted {
        /// Entry path.
        entry: String,
    },
    /// A zip inside a zip inside a zip: only one level of nesting is read. Skipped.
    #[error("{entry}: zip nested more than one level deep (skipped)")]
    TooDeep {
        /// Entry path of the zip that would need a second level of nesting.
        entry: String,
    },
    /// The entry uses a compression method this build cannot decode. Skipped.
    #[error("{entry}: unsupported compression method {method} (skipped)")]
    UnsupportedCompression {
        /// Entry path.
        entry: String,
        /// Method name or number.
        method: String,
    },
    /// The entry declares a huge size that compresses implausibly well (> 50:1 above 64 MiB): a likely zip bomb.
    /// Skipped without reading it.
    #[error(
        "{entry}: implausible compression ratio ({size} bytes from {compressed_size} compressed; skipped)"
    )]
    SuspiciousRatio {
        /// Entry path.
        entry: String,
        /// Declared uncompressed size.
        size: u64,
        /// Compressed size.
        compressed_size: u64,
    },
    /// The decompressed bytes do not match the CRC32 recorded in the central directory.
    #[error("{entry}: CRC32 mismatch (expected {expected:08x}, got {actual:08x})")]
    CrcMismatch {
        /// Entry path.
        entry: String,
        /// CRC32 from the central directory.
        expected: u32,
        /// CRC32 of the bytes actually read.
        actual: u32,
    },
    /// The decompressed size differs from the size recorded in the central directory.
    #[error("{entry}: size mismatch (expected {expected} bytes, got at least {actual})")]
    SizeMismatch {
        /// Entry path.
        entry: String,
        /// Size from the central directory.
        expected: u64,
        /// Bytes actually produced (a lower bound when the stream was cut off for being too long).
        actual: u64,
    },
    /// No entry with this path exists in the zip.
    #[error("{entry}: no such entry")]
    EntryNotFound {
        /// Entry path.
        entry: String,
    },
    /// The entry exists but is not what was asked for (e.g. not a zip when an inner zip was expected).
    #[error("{entry}: {reason}")]
    WrongEntryKind {
        /// Entry path.
        entry: String,
        /// What was wrong.
        reason: &'static str,
    },
    /// The entry's size/CRC32 no longer matches what the caller expected (the zip changed since it was scanned).
    #[error("{entry}: zip changed since it was scanned")]
    Changed {
        /// Entry path.
        entry: String,
    },
    /// Not enough free space on the internal drive to spool or extract.
    #[error(
        "not enough free space in {}: {needed} bytes needed, {available} available",
        dir.display()
    )]
    InsufficientSpace {
        /// Directory that would receive the data.
        dir: PathBuf,
        /// Bytes needed including the safety margin.
        needed: u64,
        /// Bytes available to this user.
        available: u64,
    },
    /// Decoding the entry's audio failed.
    #[error("{0}")]
    Audio(AudioError),
    /// The caller cancelled the copy; partial files were removed.
    #[error("cancelled")]
    Cancelled,
}

impl ArchiveError {
    /// True for entries PLAN section 4 says to skip and list as scan errors (encrypted, too deep, unsupported method),
    /// plus implausibly compressed entries.
    pub fn is_skipped(&self) -> bool {
        matches!(
            self,
            Self::Encrypted { .. }
                | Self::TooDeep { .. }
                | Self::UnsupportedCompression { .. }
                | Self::SuspiciousRatio { .. }
        )
    }
}

impl From<AudioError> for ArchiveError {
    fn from(e: AudioError) -> Self {
        match e {
            // An integrity failure detected while the audio loader was pulling bytes through our verifying reader.
            AudioError::Io(io) => from_io(io),
            other => Self::Audio(other),
        }
    }
}

/// Marker carried inside an `io::Error` by the verifying reader so the precise failure survives `io::copy` and the
/// audio loader.
#[derive(Debug)]
pub(crate) enum Integrity {
    Crc {
        entry: String,
        expected: u32,
        actual: u32,
    },
    Size {
        entry: String,
        expected: u64,
        actual: u64,
    },
}

impl fmt::Display for Integrity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Crc { entry, .. } => write!(f, "{entry}: CRC32 mismatch"),
            Self::Size { entry, .. } => write!(f, "{entry}: size mismatch"),
        }
    }
}

impl std::error::Error for Integrity {}

/// Marker carried inside an `io::Error` by the cancelling writer (not `Interrupted`: `io::copy` retries that).
#[derive(Debug)]
pub(crate) struct CancelledIo;

impl fmt::Display for CancelledIo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for CancelledIo {}

/// Converts an `io::Error`, unwrapping an [`Integrity`] or [`CancelledIo`] marker into the matching typed error.
pub(crate) fn from_io(e: io::Error) -> ArchiveError {
    if e.get_ref().is_some_and(|inner| inner.is::<CancelledIo>()) {
        return ArchiveError::Cancelled;
    }
    if e.get_ref().is_some_and(|inner| inner.is::<Integrity>()) {
        if let Some(inner) = e.into_inner()
            && let Ok(integrity) = inner.downcast::<Integrity>()
        {
            return match *integrity {
                Integrity::Crc {
                    entry,
                    expected,
                    actual,
                } => ArchiveError::CrcMismatch {
                    entry,
                    expected,
                    actual,
                },
                Integrity::Size {
                    entry,
                    expected,
                    actual,
                } => ArchiveError::SizeMismatch {
                    entry,
                    expected,
                    actual,
                },
            };
        }
        return ArchiveError::Zip("integrity check failed".into());
    }
    ArchiveError::Io(e)
}

/// Maps a `zip` crate error for `entry` (empty for archive-level errors) to a typed error.
pub(crate) fn from_zip(e: zip::result::ZipError, entry: &str) -> ArchiveError {
    use zip::result::ZipError;
    match e {
        ZipError::Io(io) => from_io(io),
        ZipError::UnsupportedArchive(msg) if msg == ZipError::PASSWORD_REQUIRED => {
            ArchiveError::Encrypted {
                entry: entry.to_owned(),
            }
        }
        ZipError::InvalidPassword => ArchiveError::Encrypted {
            entry: entry.to_owned(),
        },
        ZipError::CompressionMethodNotSupported(id) => ArchiveError::UnsupportedCompression {
            entry: entry.to_owned(),
            method: format!("{id}"),
        },
        ZipError::FileNotFound => ArchiveError::EntryNotFound {
            entry: entry.to_owned(),
        },
        other => ArchiveError::Zip(if entry.is_empty() {
            other.to_string()
        } else {
            format!("{entry}: {other}")
        }),
    }
}

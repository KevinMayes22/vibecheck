//! Archives (PLAN section 4): read audio straight out of `.zip` files, including one level of nesting, without ever
//! writing to the library drive; the extract cache for play/drag/reveal; and the pure grouping rules (songs, takes,
//! pack, kind).
//!
//! # Reading
//! * [`ZipReader::open`] reads an on-disk zip's central directory (read-only). [`ZipReader::list`] returns its
//!   audio and inner-zip entries with path, size, CRC32, compression and encrypted flag; junk (`__MACOSX/`, `._*`,
//!   `.DS_Store`) and non-audio files are counted and left out, silently (they are never scan errors). Entry paths
//!   are zip-root-relative, as stored; pass them to the store verbatim.
//! * The central directory gives each entry's `(size, crc32)` dedupe key for free ([`ZipEntry::identity`]), so the
//!   scanner can skip already-embedded content without reading it.
//! * [`ZipReader::analyze_entry`] / [`ZipReader::load_entry`] stream an entry into the audio decoder, verifying the
//!   size and CRC32 while reading and cross-checking the CRC32 the audio loader computed.
//! * **Nesting:** [`Spool::spool`] copies an inner zip entry (`io::copy`, verified) into `spool\`, after a free-space
//!   check, and opens it; the copy is deleted when the [`SpooledZip`] drops. Inside an inner zip, `.zip` entries
//!   fail with [`ArchiveError::TooDeep`]. Encrypted entries fail with [`ArchiveError::Encrypted`];
//!   [`ArchiveError::is_skipped`] tells the scanner to record such an entry as a skipped scan error.
//!
//! # Extract cache
//! [`ExtractCache`] (`extracted\`) serves a file path for an [`ArchiveLocation`], extracting on first use, keeping
//! nested packs' inner zips so later plays from the same pack are instant, with LRU eviction above a size limit
//! (default 10 GiB) and progress callbacks for "Preparing pack...". [`ExtractCache::extract_to`] makes permanent
//! copies.
//!
//! # Grouping
//! [`grouping`] holds the pure rules VC-09 applies to every scanned folder (on disk or in a zip).

mod cache;
mod entry;
mod error;
pub mod grouping;
mod names;
#[cfg(test)]
mod smoke;
mod spool;
#[cfg(test)]
mod tests;

pub use cache::{
    ArchiveLocation, DEFAULT_CACHE_LIMIT, EvictReport, ExtractCache, Progress, ProgressStage,
    default_extract_dir, needs_playback_wav,
};
pub use entry::{
    EntryIdentity, EntryKind, FileZipReader, ZipEntry, ZipListing, ZipReader, is_zip_path,
};
pub use error::ArchiveError;
pub use names::{numbered, safe_file_name};
pub use spool::{
    DEFAULT_HEADROOM, Spool, SpooledZip, default_app_dir, default_spool_dir, ensure_free_space,
};

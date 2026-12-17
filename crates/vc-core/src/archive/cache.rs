//! The extract cache `%LOCALAPPDATA%\VibeCheck\extracted\` (PLAN sections 2 and 5): audio taken out of zips for
//! play / drag-out / reveal, plus the spooled inner zips of nested packs so later plays from the same pack are instant.
//!
//! # Layout
//! * `audio/<size>-<crc32>/<file name>`: one extracted entry. The directory is the content key `(size, crc32)`; the
//!   file keeps the entry's original (sanitised) name so DAWs see a sensible name. The same content requested under
//!   another name gets a second file in the same directory.
//! * `packs/<size>-<crc32>.zip`: a nested pack's inner zip, keyed by the inner zip entry's identity in the outer zip.
//! * `tmp/`: partial files, renamed into place only after the size and CRC32 verified. Cleared by
//!   [`ExtractCache::open`].
//!
//! # LRU
//! A file's modification time is its "last used" time; every hit refreshes it. After each insert the cache evicts
//! least recently used files (audio and packs alike) until the total is at most the limit (default 10 GiB), and
//! removes empty content directories. When the drive is short of space for a new file, least recently used files are
//! evicted first to make room; the fill only fails if that is not enough. Files being written or read by a request
//! are never evicted.
//!
//! # Concurrency
//! The cache is `Sync`: share one instance (e.g. in an `Arc`). Requests for the same file are serialised (the second
//! waits and then hits); requests for different files run in parallel. Lock order is always pack, then audio file.
//!
//! # Pins
//! A file returned by [`ExtractCache::get`] can be evicted by a later request. The player holds the file it is playing
//! open through the asset protocol, so it asks for [`ExtractCache::get_pinned`] and [`ExtractCache::unpin`]s it when it
//! moves on: pinned files are skipped by every eviction pass (including `clear`).
//!
//! Only one process should use a cache directory at a time (the app is single-instance).

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use crate::audio;
use crate::models::CancelToken;

use super::entry::{EntryIdentity, EntryKind, ZipEntry, ZipReader};
use super::error::ArchiveError;
use super::names::{numbered, safe_file_name};
use super::spool::{
    DEFAULT_HEADROOM, TempFile, check_free_space, copy_entry_to_new_file, default_app_dir,
    ensure_free_space, temp_path,
};

/// Default size limit of the extract cache: 10 GiB.
pub const DEFAULT_CACHE_LIMIT: u64 = 10 << 30;

/// Longest audio transcoded to a playback WAV (a memory guard): 30 minutes.
const MAX_PLAYABLE_SECS: f64 = 1800.0;

/// Progress callbacks fire at most once per this many bytes (plus once at the start and once at the end).
const PROGRESS_STEP: u64 = 1 << 20;

/// `%LOCALAPPDATA%\VibeCheck\extracted`.
pub fn default_extract_dir() -> Option<PathBuf> {
    default_app_dir().map(|d| d.join("extracted"))
}

/// Where an archived audio file lives: an entry of an on-disk zip, or an entry of an inner zip of an on-disk zip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveLocation {
    /// Absolute path of the on-disk (outer) zip.
    pub zip_path: PathBuf,
    /// Entry path of the inner zip inside the outer zip, for a nested location.
    pub inner_zip: Option<String>,
    /// Entry path of the audio (inside the inner zip when `inner_zip` is set).
    pub entry: String,
    /// The audio's identity as recorded by the scan. When set, a cached copy is served without touching the zip at
    /// all, and extraction fails with [`ArchiveError::Changed`] if the zip no longer holds this content.
    pub expected: Option<EntryIdentity>,
}

impl ArchiveLocation {
    /// An entry of an on-disk zip.
    pub fn zip(zip_path: impl Into<PathBuf>, entry: impl Into<String>) -> Self {
        Self {
            zip_path: zip_path.into(),
            inner_zip: None,
            entry: entry.into(),
            expected: None,
        }
    }

    /// An entry of the inner zip `inner_zip` of the on-disk zip `zip_path`.
    pub fn nested(
        zip_path: impl Into<PathBuf>,
        inner_zip: impl Into<String>,
        entry: impl Into<String>,
    ) -> Self {
        Self {
            zip_path: zip_path.into(),
            inner_zip: Some(inner_zip.into()),
            entry: entry.into(),
            expected: None,
        }
    }

    /// Sets the expected identity (from the store).
    pub fn with_expected(mut self, size: u64, crc32: u32) -> Self {
        self.expected = Some(EntryIdentity { size, crc32 });
        self
    }
}

/// What a progress callback is reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressStage {
    /// Copying a nested pack's inner zip into the cache ("Preparing pack...").
    PreparingPack,
    /// Extracting the audio entry.
    Extracting,
}

/// A progress report: `done` of `total` bytes in `stage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Stage.
    pub stage: ProgressStage,
    /// Bytes written so far.
    pub done: u64,
    /// Bytes to write in this stage.
    pub total: u64,
}

/// What an eviction pass did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EvictReport {
    /// Files deleted.
    pub removed: usize,
    /// Bytes freed.
    pub freed: u64,
    /// Bytes still in the cache.
    pub remaining: u64,
}

/// Measures the free space (bytes) on the volume of a directory.
type SpaceProbe = fn(&Path) -> io::Result<u64>;

/// The extract cache. See the module docs.
#[derive(Debug)]
pub struct ExtractCache {
    dir: PathBuf,
    limit: AtomicU64,
    headroom: u64,
    space: SpaceProbe,
    busy: Mutex<HashSet<String>>,
    freed: Condvar,
    /// Keys of files kept from eviction, with how many holders.
    pinned: Mutex<HashMap<String, usize>>,
}

/// Holds one cache file's key; other requests for it wait until this drops.
struct Busy<'a> {
    cache: &'a ExtractCache,
    key: String,
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.cache.lock_busy().remove(&self.key);
        self.cache.freed.notify_all();
    }
}

impl ExtractCache {
    /// Opens (creating) the cache at `dir` with a size limit in bytes, and removes partial files left by a crash.
    pub fn open(dir: impl Into<PathBuf>, limit: u64) -> io::Result<Self> {
        let cache = Self {
            dir: dir.into(),
            limit: AtomicU64::new(limit),
            headroom: DEFAULT_HEADROOM,
            space: |dir| fs4::available_space(dir),
            busy: Mutex::new(HashSet::new()),
            freed: Condvar::new(),
            pinned: Mutex::new(HashMap::new()),
        };
        for sub in ["audio", "packs", "tmp"] {
            fs::create_dir_all(cache.dir.join(sub))?;
        }
        for entry in fs::read_dir(cache.tmp_dir())? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(cache)
    }

    /// Sets the free-space reserve kept on the cache drive beyond the bytes being written.
    pub fn with_headroom(mut self, bytes: u64) -> Self {
        self.headroom = bytes;
        self
    }

    /// Replaces the free-space measurement (tests simulate a small drive).
    #[cfg(test)]
    pub(crate) fn with_space_probe(mut self, probe: SpaceProbe) -> Self {
        self.space = probe;
        self
    }

    /// The cache directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Current size limit in bytes.
    pub fn limit(&self) -> u64 {
        self.limit.load(Ordering::Relaxed)
    }

    /// Changes the size limit (takes effect at the next insert or [`ExtractCache::evict_to_limit`]).
    pub fn set_limit(&self, bytes: u64) {
        self.limit.store(bytes, Ordering::Relaxed);
    }

    /// Returns a cached file for `loc`, extracting it first if needed. For a nested location the inner zip is copied
    /// into the cache on first use (progress stage [`ProgressStage::PreparingPack`]) and kept, so later requests
    /// from the same pack only extract the entry. The zip is only read, never written.
    pub fn get(
        &self,
        loc: &ArchiveLocation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<PathBuf, ArchiveError> {
        self.get_inner(loc, progress, false, None)
    }

    /// Like [`ExtractCache::get`], and the returned file is pinned (never evicted) from before the call returns
    /// until a matching [`ExtractCache::unpin`]. For the file the player is reading.
    pub fn get_pinned(
        &self,
        loc: &ArchiveLocation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<PathBuf, ArchiveError> {
        self.get_inner(loc, progress, true, None)
    }

    /// [`ExtractCache::get`] / [`ExtractCache::get_pinned`] (`pin`) that stops with [`ArchiveError::Cancelled`] soon
    /// after `cancel` is set. A cancelled copy leaves no partial file behind and nothing pinned; a nested pack that
    /// finished copying before the cancel stays cached.
    pub fn get_cancellable(
        &self,
        loc: &ArchiveLocation,
        progress: &mut dyn FnMut(Progress),
        pin: bool,
        cancel: &CancelToken,
    ) -> Result<PathBuf, ArchiveError> {
        self.get_inner(loc, progress, pin, Some(cancel))
    }

    /// Releases one pin on `path` (no effect if it is not pinned).
    pub fn unpin(&self, path: &Path) {
        let key = key_of(path);
        let mut pinned = self.lock_pinned();
        if let Some(count) = pinned.get_mut(&key) {
            *count -= 1;
            if *count == 0 {
                pinned.remove(&key);
            }
        }
    }

    /// Whether `path` is pinned.
    pub fn is_pinned(&self, path: &Path) -> bool {
        self.lock_pinned().contains_key(&key_of(path))
    }

    fn pin(&self, path: &Path) {
        *self.lock_pinned().entry(key_of(path)).or_insert(0) += 1;
    }

    fn lock_pinned(&self) -> MutexGuard<'_, HashMap<String, usize>> {
        self.pinned.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get_inner(
        &self,
        loc: &ArchiveLocation,
        progress: &mut dyn FnMut(Progress),
        pin: bool,
        cancel: Option<&CancelToken>,
    ) -> Result<PathBuf, ArchiveError> {
        let name = safe_file_name(&loc.entry);
        if let Some(id) = loc.expected {
            let path = self.audio_path(id, &name);
            // Pinned while the file is still busy, so no eviction pass can slip in before the pin.
            let _busy = self.acquire(&path);
            if is_cached(&path, id.size) {
                touch(&path);
                if pin {
                    self.pin(&path);
                }
                return Ok(path);
            }
        }
        let mut outer = ZipReader::open(&loc.zip_path)?;
        let Some(inner_path) = &loc.inner_zip else {
            let entry = outer.find(&loc.entry)?;
            check_expected(loc, &entry)?;
            let path = self.materialize(&mut outer, &entry, &name, pin, cancel, progress)?;
            self.evict_protecting(&[&path]);
            return Ok(path);
        };
        let inner_entry = outer.find(inner_path)?;
        outer.check_inner(&inner_entry)?;
        let pack = self.pack_path(inner_entry.identity());
        let path = {
            let _pack_busy = self.acquire(&pack);
            if is_cached(&pack, inner_entry.size) {
                touch(&pack);
            } else {
                self.fill(
                    &mut outer,
                    &inner_entry,
                    &pack,
                    ProgressStage::PreparingPack,
                    cancel,
                    progress,
                )?;
            }
            drop(outer);
            let mut inner = ZipReader::open_with(&pack, true)?;
            let entry = inner.find(&loc.entry)?;
            check_expected(loc, &entry)?;
            self.materialize(&mut inner, &entry, &name, pin, cancel, progress)?
        };
        self.evict_protecting(&[&path, &pack]);
        Ok(path)
    }

    /// The cached path for `loc` if it is already present (needs `loc.expected`); never touches the zip.
    pub fn cached(&self, loc: &ArchiveLocation) -> Option<PathBuf> {
        let id = loc.expected?;
        let path = self.audio_path(id, &safe_file_name(&loc.entry));
        is_cached(&path, id.size).then_some(path)
    }

    /// A playback WAV for a file the player cannot read (AIFF: WebView2 fails with `MediaError` 4): `source` is
    /// decoded at its native rate and channel count and written as 16-bit PCM next to the cached originals, keyed by
    /// the content `(size, crc32)`, so the same content is transcoded once. `id` is the identity the library recorded
    /// (a hit then never reads `source`); if `source` no longer has it, the copy is keyed by what was read. With
    /// `pin` the file is pinned like [`ExtractCache::get_pinned`]. `source` is only read.
    pub fn playable_wav(
        &self,
        source: &Path,
        id: Option<EntryIdentity>,
        name: &str,
        pin: bool,
    ) -> Result<PathBuf, ArchiveError> {
        let wav_name = format!("{}.wav", safe_file_name(name));
        if let Some(id) = id
            && let Some(hit) = self.playable_hit(id, &wav_name, pin)
        {
            return Ok(hit);
        }
        let loaded = audio::load_file(source, audio::DEFAULT_MAX_INPUT_BYTES)?;
        let actual = EntryIdentity {
            size: loaded.size(),
            crc32: loaded.crc32,
        };
        let path = self.audio_path(actual, &wav_name);
        let _busy = self.acquire(&path);
        if wav_ready(&path) {
            touch(&path);
            if pin {
                self.pin(&path);
            }
            return Ok(path);
        }
        let pcm =
            audio::decode_pcm_bytes(&loaded.bytes, audio::extension_of(name), MAX_PLAYABLE_SECS)?;
        drop(loaded);
        let tmp_dir = self.tmp_dir();
        fs::create_dir_all(&tmp_dir)?;
        let estimate =
            pcm.interleaved.len() as u64 * 2 + audio::wav_header_len(pcm.channels) as u64;
        self.make_room(&tmp_dir, estimate)?;
        let tmp = temp_path(&tmp_dir, "wav");
        let file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        // Guarded from creation; the handle (inside the writer) is closed before the guard can delete it.
        let guard = TempFile::new(tmp);
        let mut out = BufWriter::with_capacity(1 << 20, file);
        audio::write_wav_pcm16(&mut out, &pcm)?;
        out.flush()?;
        drop(out);
        self.install(guard, &path)?;
        if pin {
            self.pin(&path);
        }
        self.evict_protecting(&[&path]);
        Ok(path)
    }

    /// [`ExtractCache::playable_wav`] for an entry of a zip: the entry is extracted first (pinned meanwhile, with
    /// `cancel` stopping a nested pack's copy), and the returned WAV is pinned. Offline-friendly: with `loc.expected`
    /// set, a cached WAV is served without opening the zip.
    pub fn playable_wav_for(
        &self,
        loc: &ArchiveLocation,
        progress: &mut dyn FnMut(Progress),
        cancel: &CancelToken,
    ) -> Result<PathBuf, ArchiveError> {
        let name = safe_file_name(&loc.entry);
        if let Some(id) = loc.expected
            && let Some(hit) = self.playable_hit(id, &format!("{name}.wav"), true)
        {
            return Ok(hit);
        }
        let original = self.get_inner(loc, progress, true, Some(cancel))?;
        let wav = if cancel.is_cancelled() {
            Err(ArchiveError::Cancelled)
        } else {
            self.playable_wav(&original, loc.expected, &name, true)
        };
        self.unpin(&original);
        wav
    }

    /// The cached playback WAV for `id` and `wav_name`, touched (and pinned when `pin`), if it exists.
    fn playable_hit(&self, id: EntryIdentity, wav_name: &str, pin: bool) -> Option<PathBuf> {
        let path = self.audio_path(id, wav_name);
        let _busy = self.acquire(&path);
        if !wav_ready(&path) {
            return None;
        }
        touch(&path);
        if pin {
            self.pin(&path);
        }
        Some(path)
    }

    /// Permanent copy ("Extract to..."): writes the audio of `loc` into `dest_dir` under its original (sanitised)
    /// file name, adding ` (n)` if that name is taken. Never overwrites. Goes through the cache.
    pub fn extract_to(
        &self,
        loc: &ArchiveLocation,
        dest_dir: &Path,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<PathBuf, ArchiveError> {
        let cached = self.get(loc, progress)?;
        let mut source = File::open(&cached)?;
        let size = source.metadata()?.len();
        fs::create_dir_all(dest_dir)?;
        ensure_free_space(dest_dir, size, 0)?;
        let name = safe_file_name(&loc.entry);
        for n in 0..10_000u32 {
            let candidate = if n == 0 {
                name.clone()
            } else {
                numbered(&name, n)
            };
            let dest = dest_dir.join(&candidate);
            let file = match OpenOptions::new().write(true).create_new(true).open(&dest) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            };
            let copied = (|| {
                let mut out = BufWriter::new(file);
                let n = io::copy(&mut source, &mut out)?;
                out.flush()?;
                Ok::<u64, io::Error>(n)
            })();
            return match copied {
                Ok(n) if n == size => Ok(dest),
                Ok(n) => {
                    let _ = fs::remove_file(&dest);
                    Err(ArchiveError::SizeMismatch {
                        entry: loc.entry.clone(),
                        expected: size,
                        actual: n,
                    })
                }
                Err(e) => {
                    let _ = fs::remove_file(&dest);
                    Err(e.into())
                }
            };
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "no free file name in the destination folder",
        )
        .into())
    }

    /// Total bytes in the cache (audio and packs; partial files excluded).
    pub fn usage(&self) -> io::Result<u64> {
        Ok(self.files()?.0.iter().map(|f| f.len).sum())
    }

    /// Evicts least recently used files until the cache is within its limit, and removes empty content directories.
    pub fn evict_to_limit(&self) -> io::Result<EvictReport> {
        self.evict(&[], 0)
    }

    /// Deletes every cached file not currently in use.
    pub fn clear(&self) -> io::Result<EvictReport> {
        let limit = self.limit();
        self.set_limit(0);
        let report = self.evict(&[], 0);
        self.set_limit(limit);
        report
    }

    fn evict_protecting(&self, protect: &[&Path]) {
        // Eviction failures (a file held open by another program) never fail the request that triggered them.
        let _ = self.evict(protect, 0);
    }

    /// Evicts least recently used files (never `protect`ed or busy ones) until the cache is within its limit and at
    /// least `free_at_least` bytes were freed, then removes empty content directories.
    fn evict(&self, protect: &[&Path], free_at_least: u64) -> io::Result<EvictReport> {
        let (mut files, empty_dirs) = self.files()?;
        let mut total: u64 = files.iter().map(|f| f.len).sum();
        let mut report = EvictReport::default();
        let limit = self.limit();
        let done = |total: u64, freed: u64| total <= limit && freed >= free_at_least;
        if !done(total, 0) {
            files.sort_by_key(|f| f.used);
            let mut protected: HashSet<String> = protect.iter().map(|p| key_of(p)).collect();
            protected.extend(self.lock_pinned().keys().cloned());
            for f in files {
                if done(total, report.freed) {
                    break;
                }
                let key = key_of(&f.path);
                if protected.contains(&key) {
                    continue;
                }
                let Some(_busy) = self.try_acquire(key) else {
                    continue;
                };
                // A fill pins while holding the busy guard, so a pin taken after the snapshot above is visible now.
                if self.is_pinned(&f.path) {
                    continue;
                }
                if fs::remove_file(&f.path).is_ok() {
                    total -= f.len;
                    report.removed += 1;
                    report.freed += f.len;
                    if f.audio
                        && let Some(parent) = f.path.parent()
                    {
                        // Only succeeds when the content directory is now empty.
                        let _ = fs::remove_dir(parent);
                    }
                }
            }
        }
        for dir in empty_dirs {
            // Left by an older version or an interrupted fill. Only succeeds while still empty; a fill that creates
            // its directory concurrently retries its rename (see `fill`).
            let _ = fs::remove_dir(dir);
        }
        report.remaining = total;
        Ok(report)
    }

    /// Extracts `entry` (an audio entry of `reader`) to its cache path unless already cached.
    fn materialize<R: Read + Seek>(
        &self,
        reader: &mut ZipReader<R>,
        entry: &ZipEntry,
        name: &str,
        pin: bool,
        cancel: Option<&CancelToken>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<PathBuf, ArchiveError> {
        if entry.kind != EntryKind::Audio {
            return Err(ArchiveError::WrongEntryKind {
                entry: entry.path.clone(),
                reason: "not an audio entry",
            });
        }
        let path = self.audio_path(entry.identity(), name);
        let _busy = self.acquire(&path);
        if is_cached(&path, entry.size) {
            touch(&path);
        } else {
            self.fill(
                reader,
                entry,
                &path,
                ProgressStage::Extracting,
                cancel,
                progress,
            )?;
        }
        if pin {
            self.pin(&path);
        }
        Ok(path)
    }

    /// Writes `entry` to `dest` through a verified temp file and an atomic rename. The caller holds `dest`'s key.
    /// Nothing is left behind on failure: the temp file is deleted, and `dest`'s directory is only created right
    /// before the rename (and removed again if the rename fails and it is empty).
    fn fill<R: Read + Seek>(
        &self,
        reader: &mut ZipReader<R>,
        entry: &ZipEntry,
        dest: &Path,
        stage: ProgressStage,
        cancel: Option<&CancelToken>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<(), ArchiveError> {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(ArchiveError::Cancelled);
        }
        let tmp_dir = self.tmp_dir();
        fs::create_dir_all(&tmp_dir)?;
        self.make_room(&tmp_dir, entry.size)?;
        let total = entry.size;
        progress(Progress {
            stage,
            done: 0,
            total,
        });
        let mut last = 0u64;
        let mut report = |done: u64| {
            if done == total || done - last >= PROGRESS_STEP {
                last = done;
                progress(Progress { stage, done, total });
            }
        };
        let tmp = temp_path(&tmp_dir, &format!("{:08x}", entry.crc32));
        // The guard deletes the temp file on every path out unless it was renamed into place.
        let file = copy_entry_to_new_file(reader, entry, &tmp, cancel, &mut report)?;
        self.install(file, dest)
    }

    /// Renames the finished temp file into place at `dest`, creating its directory. On failure the temp file is gone
    /// and an empty content directory is removed again.
    fn install(&self, file: TempFile, dest: &Path) -> Result<(), ArchiveError> {
        let parent = dest.parent().unwrap_or(self.dir.as_path());
        let mut attempt = 0;
        let renamed = loop {
            attempt += 1;
            match fs::create_dir_all(parent).and_then(|()| fs::rename(file.path(), dest)) {
                // An eviction pass may remove the (still empty) directory between the two calls; try again.
                Err(e) if e.kind() == io::ErrorKind::NotFound && attempt < 3 => {}
                other => break other,
            }
        };
        match renamed {
            Ok(()) => {
                file.keep();
                Ok(())
            }
            Err(e) => {
                drop(file);
                if parent.starts_with(self.dir.join("audio")) {
                    // Only succeeds when the content directory is empty.
                    let _ = fs::remove_dir(parent);
                }
                Err(e.into())
            }
        }
    }

    /// Fails with [`ArchiveError::InsufficientSpace`] unless `dir`'s drive has room for `bytes` plus the headroom,
    /// after evicting least recently used files to make room if needed.
    fn make_room(&self, dir: &Path, bytes: u64) -> Result<(), ArchiveError> {
        let check = || check_free_space(dir, bytes, self.headroom, (self.space)(dir)?);
        match check() {
            Err(ArchiveError::InsufficientSpace {
                needed, available, ..
            }) if self.usage().is_ok_and(|u| u >= needed - available) => {
                // Busy files (the one being filled, a nested request's pack, other requests' files) are skipped, so
                // this can still fall short.
                let _ = self.evict(&[], needed - available);
                check()
            }
            other => other,
        }
    }

    fn audio_path(&self, id: EntryIdentity, name: &str) -> PathBuf {
        self.dir
            .join("audio")
            .join(format!("{}-{:08x}", id.size, id.crc32))
            .join(name)
    }

    fn pack_path(&self, id: EntryIdentity) -> PathBuf {
        self.dir
            .join("packs")
            .join(format!("{}-{:08x}.zip", id.size, id.crc32))
    }

    fn tmp_dir(&self) -> PathBuf {
        self.dir.join("tmp")
    }

    fn lock_busy(&self) -> MutexGuard<'_, HashSet<String>> {
        self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until no other request holds `path`, then holds it.
    fn acquire(&self, path: &Path) -> Busy<'_> {
        let key = key_of(path);
        let mut busy = self.lock_busy();
        while busy.contains(&key) {
            busy = self
                .freed
                .wait(busy)
                .unwrap_or_else(PoisonError::into_inner);
        }
        busy.insert(key.clone());
        Busy { cache: self, key }
    }

    /// Holds `key` if nobody else does.
    fn try_acquire(&self, key: String) -> Option<Busy<'_>> {
        let mut busy = self.lock_busy();
        if busy.contains(&key) {
            return None;
        }
        busy.insert(key.clone());
        Some(Busy { cache: self, key })
    }

    /// Every complete cached file with its size and last-used time, and the empty content directories.
    fn files(&self) -> io::Result<(Vec<CachedFile>, Vec<PathBuf>)> {
        let mut out = Vec::new();
        let mut empty = Vec::new();
        let audio = self.dir.join("audio");
        for dir in read_dir_or_empty(&audio)? {
            let dir = dir?;
            if !dir.file_type()?.is_dir() {
                continue;
            }
            let mut any = false;
            for file in fs::read_dir(dir.path())? {
                push_file(&mut out, file?, true)?;
                any = true;
            }
            if !any {
                empty.push(dir.path());
            }
        }
        for file in read_dir_or_empty(&self.dir.join("packs"))? {
            push_file(&mut out, file?, false)?;
        }
        Ok((out, empty))
    }
}

struct CachedFile {
    path: PathBuf,
    len: u64,
    used: SystemTime,
    audio: bool,
}

fn push_file(out: &mut Vec<CachedFile>, entry: fs::DirEntry, audio: bool) -> io::Result<()> {
    let meta = entry.metadata()?;
    if meta.is_file() {
        out.push(CachedFile {
            path: entry.path(),
            len: meta.len(),
            used: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            audio,
        });
    }
    Ok(())
}

fn read_dir_or_empty(dir: &Path) -> io::Result<Box<dyn Iterator<Item = io::Result<fs::DirEntry>>>> {
    match fs::read_dir(dir) {
        Ok(rd) => Ok(Box::new(rd)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Box::new(std::iter::empty())),
        Err(e) => Err(e),
    }
}

/// Busy-set key: NTFS is case-insensitive, so compare paths case-insensitively.
fn key_of(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// Whether a playback WAV is in place (written to a temp file and renamed, so any file there is complete).
fn wav_ready(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 44)
}

/// Whether the player cannot read `name` directly and needs a WAV copy ([`ExtractCache::playable_wav`]).
pub fn needs_playback_wav(name: &str) -> bool {
    audio::extension_of(name)
        .is_some_and(|e| e.eq_ignore_ascii_case("aif") || e.eq_ignore_ascii_case("aiff"))
}

fn is_cached(path: &Path, size: u64) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == size)
}

/// Marks a cache file as just used. Best effort.
fn touch(path: &Path) {
    if let Ok(f) = OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

fn check_expected(loc: &ArchiveLocation, entry: &ZipEntry) -> Result<(), ArchiveError> {
    match loc.expected {
        Some(id) if id != entry.identity() => Err(ArchiveError::Changed {
            entry: entry.path.clone(),
        }),
        _ => Ok(()),
    }
}

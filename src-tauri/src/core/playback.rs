//! Playing, dragging, revealing and extracting a track: find a readable copy (the loose file, or a cache path for an
//! entry of a zip via the extract cache), never touching the library drive except to read.

use std::fs::{self, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use vc_core::archive::{
    ArchiveLocation, EntryIdentity, Progress, ProgressStage, ensure_free_space, needs_playback_wav,
    numbered, safe_file_name,
};
use vc_core::models::CancelToken;
use vc_core::store::{Audio, AudioId, ContainerId, ContainerSource, LocationKind, RootId, Store};
use vc_core::volumes::{RootStatus, join_rel};

use super::{Core, available_path, lock, read};
use crate::dto::{
    AppError, EvictReportDto, ExtractCacheInfoDto, LocationOnlineDto, PreparedAudioDto,
    PreparedSourceDto, path_string,
};
use crate::events::{AppEvent, PreparePackProgress, PrepareStage};

/// Progress events for "Preparing pack..." are throttled to this interval.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// Where one location of an audio is, relative to its root.
#[derive(Debug, Clone)]
enum Spec {
    Loose {
        rel: String,
    },
    Zip {
        zip_rel: String,
        entry: String,
    },
    Nested {
        zip_rel: String,
        inner: String,
        entry: String,
    },
}

#[derive(Debug, Clone)]
struct Candidate {
    root_id: RootId,
    kind: LocationKind,
    location_id: i64,
    spec: Spec,
}

/// A readable copy of an audio.
pub(super) enum Source {
    Loose(PathBuf),
    Archive(ArchiveLocation),
}

/// The on-disk zip's root-relative path of a container (an inner zip resolves to its parent).
fn zip_rel(store: &Store, id: ContainerId) -> Result<Option<String>, AppError> {
    let Some(container) = store.get_container(id)? else {
        return Ok(None);
    };
    match container.source {
        ContainerSource::OnDisk { rel_path } => Ok(Some(rel_path)),
        ContainerSource::Inner { parent, .. } => match store.get_container(parent)? {
            Some(parent) => match parent.source {
                ContainerSource::OnDisk { rel_path } => Ok(Some(rel_path)),
                ContainerSource::Inner { .. } => Ok(None),
            },
            None => Ok(None),
        },
    }
}

impl Core {
    /// The audio row and its locations as candidates (root-relative).
    fn candidates(&self, audio_id: AudioId) -> Result<(Audio, Vec<Candidate>), AppError> {
        let store = lock(&self.store);
        let audio = store
            .get_audio(audio_id)?
            .ok_or_else(|| AppError::not_found("audio"))?;
        let mut out = Vec::new();
        for location in store.locations_for_audio(audio_id)? {
            let spec = match location.kind {
                LocationKind::Loose => location.rel_path.map(|rel| Spec::Loose { rel }),
                LocationKind::Zip => match (location.container_id, location.entry_path) {
                    (Some(container), Some(entry)) => {
                        zip_rel(&store, container)?.map(|zip_rel| Spec::Zip { zip_rel, entry })
                    }
                    _ => None,
                },
                LocationKind::Nested => match (location.container_id, location.entry_path) {
                    (Some(container), Some(entry)) => {
                        let inner = store
                            .get_container(container)?
                            .and_then(|c| match c.source {
                                ContainerSource::Inner { entry_path, .. } => Some(entry_path),
                                ContainerSource::OnDisk { .. } => None,
                            });
                        match (zip_rel(&store, container)?, inner) {
                            (Some(zip_rel), Some(inner)) => Some(Spec::Nested {
                                zip_rel,
                                inner,
                                entry,
                            }),
                            _ => None,
                        }
                    }
                    _ => None,
                },
            };
            if let Some(spec) = spec {
                out.push(Candidate {
                    root_id: location.root_id,
                    kind: location.kind,
                    location_id: location.id.0,
                    spec,
                });
            }
        }
        Ok((audio, out))
    }

    /// Chooses the best readable location: connected drives first, then loose < zip < nested (PLAN section 4),
    /// falling through when a file has vanished since the last scan.
    pub(super) fn resolve(
        &self,
        audio_id: AudioId,
        statuses: &[RootStatus],
    ) -> Result<(Audio, Source), AppError> {
        let (audio, mut candidates) = self.candidates(audio_id)?;
        let status_of = |root: RootId| statuses.iter().find(|s| s.root.id == root);
        candidates.sort_by_key(|c| {
            let online = status_of(c.root_id).is_some_and(|s| available_path(&s.state).is_some());
            (!online, c.kind, c.location_id)
        });
        let mut missing: Option<PathBuf> = None;
        let mut offline_label: Option<String> = None;
        for candidate in &candidates {
            let Some(status) = status_of(candidate.root_id) else {
                continue;
            };
            let Some(base) = available_path(&status.state) else {
                offline_label.get_or_insert_with(|| status.volume_label.clone());
                continue;
            };
            let (on_disk, source) = match &candidate.spec {
                Spec::Loose { rel } => {
                    let path = join_rel(base, rel);
                    (path.clone(), Source::Loose(path))
                }
                Spec::Zip { zip_rel, entry } => {
                    let zip = join_rel(base, zip_rel);
                    (
                        zip.clone(),
                        Source::Archive(ArchiveLocation::zip(zip, entry)),
                    )
                }
                Spec::Nested {
                    zip_rel,
                    inner,
                    entry,
                } => {
                    let zip = join_rel(base, zip_rel);
                    (
                        zip.clone(),
                        Source::Archive(ArchiveLocation::nested(zip, inner, entry)),
                    )
                }
            };
            if !on_disk.is_file() {
                missing.get_or_insert(on_disk);
                continue;
            }
            let source = match (source, u64::try_from(audio.spec.size)) {
                (Source::Archive(loc), Ok(size)) => {
                    Source::Archive(loc.with_expected(size, audio.spec.crc32))
                }
                (other, _) => other,
            };
            return Ok((audio, source));
        }
        if let Some(path) = missing {
            return Err(AppError::FileMissing {
                path: path_string(&path),
            });
        }
        if let Some(volume_label) = offline_label {
            return Err(AppError::Offline { volume_label });
        }
        Err(AppError::not_found("location of this track"))
    }

    pub(super) fn statuses(&self) -> Result<Vec<RootStatus>, AppError> {
        self.ensure_roots_loaded()?;
        Ok(read(&self.roots).statuses.clone())
    }

    /// Whether the track can be played now, checked against the drives as they are right now (this re-reads the
    /// drive state, so it can wait for a dead share). Use it before showing "Connect {volume label} to play".
    pub fn check_location_online(&self, audio_id: i64) -> Result<LocationOnlineDto, AppError> {
        let statuses = self.refresh_roots()?;
        match self.resolve(AudioId(audio_id), &statuses) {
            Ok(_) => Ok(LocationOnlineDto {
                online: true,
                volume_label: None,
            }),
            Err(AppError::Offline { volume_label }) => Ok(LocationOnlineDto {
                online: false,
                volume_label: Some(volume_label),
            }),
            // The drive is there; the file is not. Not "offline", so the caller shows the error on play.
            Err(AppError::FileMissing { .. }) => Ok(LocationOnlineDto {
                online: true,
                volume_label: None,
            }),
            Err(e) => Err(e),
        }
    }

    fn progress_sink<'a>(
        &'a self,
        request_id: &'a str,
        audio_id: i64,
    ) -> impl FnMut(Progress) + 'a {
        let mut last: Option<Instant> = None;
        move |p: Progress| {
            let due = last.is_none_or(|t| t.elapsed() >= PROGRESS_INTERVAL) || p.done >= p.total;
            if !due {
                return;
            }
            last = Some(Instant::now());
            self.emit(AppEvent::PreparePack(PreparePackProgress {
                request_id: request_id.to_owned(),
                audio_id,
                stage: match p.stage {
                    ProgressStage::PreparingPack => PrepareStage::PreparingPack,
                    ProgressStage::Extracting => PrepareStage::Extracting,
                },
                done: p.done,
                total: p.total,
            }));
        }
    }

    /// A real file path for the track the player can read: the loose file in the library, or (for a zip entry) a copy
    /// in the extract cache. AIFF, which WebView2 cannot play, is transcoded to a WAV in the extract cache (native
    /// rate and channels, reused for the same content); drag-out, Reveal and "Extract to..." keep the original. The
    /// first play from a nested pack prepares the inner zip with `prepare-pack` progress events tagged with
    /// `request_id`; later plays are instant. [`Core::cancel_prepare`] with the same `request_id` stops it
    /// (`AppError::Cancelled`). Blocking.
    ///
    /// This is the player's call: an extract-cache file is pinned (never evicted) while it is the one being played, and
    /// the previously played one is released.
    pub fn prepare_audio(
        &self,
        request_id: &str,
        audio_id: i64,
    ) -> Result<PreparedAudioDto, AppError> {
        self.prepare(request_id, audio_id, true)
    }

    /// Stops the `prepare_audio` call with this `request_id`, if it is still copying: the partial file is removed and
    /// nothing is left pinned. Does nothing for an unknown or finished request.
    pub fn cancel_prepare(&self, request_id: &str) {
        if let Some(token) = lock(&self.prepares).get(request_id) {
            token.cancel();
        }
    }

    fn prepare(
        &self,
        request_id: &str,
        audio_id: i64,
        play: bool,
    ) -> Result<PreparedAudioDto, AppError> {
        // Numbered before any slow work, so a play that started later always wins the pin.
        let play_no = self.play_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let cancel = CancelToken::new();
        if play {
            lock(&self.prepares).insert(request_id.to_owned(), cancel.clone());
        }
        let result = self.prepare_inner(request_id, audio_id, play.then_some(play_no), &cancel);
        if play {
            lock(&self.prepares).remove(request_id);
            if matches!(result, Err(AppError::Cancelled)) {
                // The player stopped waiting: it plays nothing now, so the old file's pin goes (unless a newer play
                // has started since, which owns the pin).
                self.set_playing_pin(play_no, None);
            }
        }
        result
    }

    /// `play_no` is `Some` for a play (the file is pinned and becomes the playing pin) and `None` otherwise.
    fn prepare_inner(
        &self,
        request_id: &str,
        audio_id: i64,
        play_no: Option<u64>,
        cancel: &CancelToken,
    ) -> Result<PreparedAudioDto, AppError> {
        let (audio, source) = self.resolve(AudioId(audio_id), &self.statuses()?)?;
        let identity = u64::try_from(audio.spec.size)
            .ok()
            .map(|size| EntryIdentity {
                size,
                crc32: audio.spec.crc32,
            });
        let mut sink = self.progress_sink(request_id, audio_id);
        let (path, source, pinned) = match source {
            Source::Loose(path) => {
                let name = file_name_of(&path);
                if play_no.is_some() && needs_playback_wav(&name) {
                    let wav = self.extract.playable_wav(&path, identity, &name, true)?;
                    (wav, PreparedSourceDto::ExtractCache, true)
                } else {
                    (path, PreparedSourceDto::Loose, false)
                }
            }
            Source::Archive(location) => {
                let wav = play_no.is_some() && needs_playback_wav(&location.entry);
                let path = match (play_no.is_some(), wav) {
                    (true, true) => self
                        .extract
                        .playable_wav_for(&location, &mut sink, cancel)?,
                    (true, false) => self
                        .extract
                        .get_cancellable(&location, &mut sink, true, cancel)?,
                    (false, _) => self.extract.get(&location, &mut sink)?,
                };
                (path, PreparedSourceDto::ExtractCache, play_no.is_some())
            }
        };
        if let Some(play_no) = play_no {
            self.set_playing_pin(play_no, pinned.then(|| path.clone()));
        }
        Ok(PreparedAudioDto {
            audio_id,
            path: path_string(&path),
            source,
        })
    }

    /// Makes `path` the pinned playing file and releases the one before it, unless a newer play has started since
    /// `play_no` was taken: then `path` (already pinned by `get_pinned`) is released and the newer pin is left alone.
    pub(super) fn set_playing_pin(&self, play_no: u64, path: Option<PathBuf>) {
        let mut pin = lock(&self.playing_pin);
        if self.play_seq.load(Ordering::SeqCst) != play_no {
            if let Some(path) = path {
                self.extract.unpin(&path);
            }
            return;
        }
        if let Some(previous) = std::mem::replace(&mut *pin, path) {
            self.extract.unpin(&previous);
        }
    }

    /// Opens Explorer with the track selected (extracting it from its zip first, if needed).
    pub fn reveal_audio(&self, request_id: &str, audio_id: i64) -> Result<(), AppError> {
        let prepared = self.prepare(request_id, audio_id, false)?;
        self.host
            .reveal(Path::new(&prepared.path))
            .map_err(|e| AppError::other(format!("cannot open Explorer: {e}")))
    }

    /// "Extract to...": a permanent copy in `dest_dir` under the track's own file name (` (2)` etc. when taken, never
    /// overwriting). `dest_dir` must be outside every library root: the library is never written to. Returns the new
    /// file's path. Blocking.
    pub fn extract_audio_to(
        &self,
        request_id: &str,
        audio_id: i64,
        dest_dir: &str,
    ) -> Result<String, AppError> {
        let dest = PathBuf::from(dest_dir);
        if dest_dir.trim().is_empty() {
            return Err(AppError::invalid("choose a destination folder"));
        }
        let statuses = self.statuses()?;
        if let Some(library) = self.library_dir_containing(&dest, &statuses) {
            tracing::warn!(root = %library.display(), "refused to extract into a library folder");
            return Err(AppError::DestinationInLibrary {
                path: path_string(&dest),
            });
        }
        // The cache evicts and wipes `tmp`; a copy there (or in the settings / database folders) would not be permanent.
        if is_inside(&dest, &self.paths.local) || is_inside(&dest, &self.paths.roaming) {
            tracing::warn!(dest = %dest.display(), "refused to extract into the app's own data folder");
            return Err(AppError::invalid(
                "choose a folder outside VibeCheck's own data folder",
            ));
        }
        let (_, source) = self.resolve(AudioId(audio_id), &statuses)?;
        let copy = match source {
            Source::Loose(path) => copy_unique(&path, &dest)?,
            Source::Archive(location) => {
                let mut sink = self.progress_sink(request_id, audio_id);
                self.extract.extract_to(&location, &dest, &mut sink)?
            }
        };
        Ok(path_string(&copy))
    }

    /// Gets the file for `audio_id` ready for a native drag (the next `start_drag_out`): the loose file itself, or for
    /// a zip entry a stable copy in `dragout\` (the cache may evict its own copy, and a DAW keeps the path it was
    /// given). Copies are kept per audio and reused. Blocking.
    pub fn drag_out_prepare(&self, request_id: &str, audio_id: i64) -> Result<(), AppError> {
        let statuses = self.statuses()?;
        let (audio, source) = self.resolve(AudioId(audio_id), &statuses)?;
        let path = match source {
            Source::Loose(path) => path,
            Source::Archive(location) => {
                let dir = self.paths.dragout().join(audio_id.to_string());
                match existing_copy(&dir, audio.spec.size) {
                    Some(path) => {
                        super::dragout::touch(&path);
                        path
                    }
                    None => {
                        let mut sink = self.progress_sink(request_id, audio_id);
                        self.extract.extract_to(&location, &dir, &mut sink)?
                    }
                }
            }
        };
        // Old copies and anything above the size cap go, but never the one about to be dragged.
        self.prune_dragout(Some(&path));
        *lock(&self.drag_ready) = Some((audio_id, path));
        Ok(())
    }

    /// Starts the native file drag of what `drag_out_prepare` made ready for `audio_id`. The path is never taken from
    /// the UI. Returns when the drag ends (dropped or cancelled). Blocking.
    pub fn start_drag_out(&self, audio_id: i64) -> Result<(), AppError> {
        let path = match &*lock(&self.drag_ready) {
            Some((id, path)) if *id == audio_id => path.clone(),
            _ => return Err(AppError::invalid("the track is not ready to drag yet")),
        };
        if !path.is_file() {
            return Err(AppError::FileMissing {
                path: path_string(&path),
            });
        }
        self.host
            .start_drag(&path)
            .map_err(|e| AppError::other(format!("cannot start the drag: {e}")))
    }

    /// The library root (current or as added) that `dir` is inside of or equal to, if any.
    fn library_dir_containing(&self, dir: &Path, statuses: &[RootStatus]) -> Option<PathBuf> {
        statuses.iter().find_map(|status| {
            let display = PathBuf::from(&status.root.display_path);
            let current = available_path(&status.state).cloned();
            [Some(display), current]
                .into_iter()
                .flatten()
                .find(|root| is_inside(dir, root))
        })
    }

    // ---- extract cache --------------------------------------------------------------------------------------------

    /// Size, limit and folder of the extract cache. Blocking (walks the folder).
    pub fn extract_cache_info(&self) -> Result<ExtractCacheInfoDto, AppError> {
        Ok(ExtractCacheInfoDto {
            bytes: self.extract.usage()?,
            limit_bytes: self.extract.limit(),
            dir: path_string(self.extract.dir()),
        })
    }

    /// Deletes everything in the extract cache that is not in use. Blocking.
    pub fn extract_cache_clear(&self) -> Result<EvictReportDto, AppError> {
        let report = self.extract.clear()?;
        tracing::info!(
            removed = report.removed,
            freed = report.freed,
            "extract cache cleared"
        );
        Ok(EvictReportDto {
            removed: u32::try_from(report.removed).unwrap_or(u32::MAX),
            freed: report.freed,
            remaining: report.remaining,
        })
    }

    /// Opens the logs folder in Explorer.
    pub fn open_logs_folder(&self) -> Result<(), AppError> {
        self.host
            .open_folder(&self.paths.logs())
            .map_err(|e| AppError::other(format!("cannot open the logs folder: {e}")))
    }
}

/// The last component of `path` as text (empty if it has none).
fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A file of exactly `size` bytes already in `dir` (an earlier drag-out copy of the same audio).
fn existing_copy(dir: &Path, size: i64) -> Option<PathBuf> {
    let size = u64::try_from(size).ok()?;
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == size))
}

/// Copies `src` into `dest_dir` without ever overwriting: the file's own (sanitised) name, then `name (2)` etc.
fn copy_unique(src: &Path, dest_dir: &Path) -> Result<PathBuf, AppError> {
    let file_name = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| AppError::invalid("the source has no file name"))?;
    let name = safe_file_name(&file_name);
    let mut source = fs::File::open(src)?;
    let size = source.metadata()?.len();
    fs::create_dir_all(dest_dir)?;
    ensure_free_space(dest_dir, size, 0)?;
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
            Ok(_) => {
                let _ = fs::remove_file(&dest);
                Err(AppError::other(
                    "the file changed while it was being copied",
                ))
            }
            Err(e) => {
                let _ = fs::remove_file(&dest);
                Err(e.into())
            }
        };
    }
    Err(AppError::other(
        "no free file name in the destination folder",
    ))
}

/// `path` with its longest existing prefix canonicalised (symlinks, junctions, `..`, case, 8.3 names), so folders that
/// do not exist yet compare correctly too.
fn resolved(path: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        if let Ok(mut canonical) = fs::canonicalize(&current) {
            for part in tail.iter().rev() {
                canonical.push(part);
            }
            return canonical;
        }
        match (current.file_name().map(ToOwned::to_owned), current.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                current = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Comparison key: forward slashes, no verbatim prefix, no trailing separator, lower case (Windows is
/// case-insensitive).
fn key(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Whether `child` is `parent` or below it.
fn is_inside(child: &Path, parent: &Path) -> bool {
    let child = key(&resolved(child));
    let parent = key(&resolved(parent));
    !parent.is_empty() && (child == parent || child.starts_with(&format!("{parent}\\")))
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn inside_is_by_whole_components() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Music");
        fs::create_dir_all(root.join("Pack")).unwrap();
        fs::create_dir_all(tmp.path().join("Music2")).unwrap();
        assert!(is_inside(&root, &root));
        assert!(is_inside(&root.join("Pack"), &root));
        assert!(is_inside(&root.join("not").join("yet"), &root));
        assert!(!is_inside(&tmp.path().join("Music2"), &root));
        assert!(!is_inside(tmp.path(), &root));
        // `..` cannot be used to climb back in.
        assert!(is_inside(&root.join("Pack").join("..").join("x"), &root));
        assert!(!is_inside(&root.join("..").join("Music2"), &root));
    }

    #[test]
    fn copy_unique_never_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.wav");
        fs::write(&src, b"RIFF").unwrap();
        let dest = tmp.path().join("out");
        let first = copy_unique(&src, &dest).unwrap();
        let second = copy_unique(&src, &dest).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(&first).unwrap(), b"RIFF");
        assert_eq!(fs::read(&second).unwrap(), b"RIFF");
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
    }
}

//! The reader thread (one per scan, so one per physical volume): walks the root, lists zips, computes identities
//! (`size` + CRC32: free from a zip's central directory, read for new or changed loose files), groups files into
//! songs / takes / singles, decides what must be embedded, and reads those bytes sequentially for the decode pool.
//! Everything already known is marked seen here; everything else goes to the writer as a [`GroupPlan`].

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, SyncSender};

use super::budget::Budget;
use super::plan::{
    DecodeJob, GroupKey, GroupPlan, ItemError, MemberPlan, MemberState, ScanShared, ToWriter,
    unix_secs,
};
use crate::archive::grouping::{self, FileGroup, Role};
use crate::archive::{ArchiveError, FileZipReader, Spool, ZipEntry, ZipReader, is_zip_path};
use crate::audio::{self, LoadedSource, extension_of, has_supported_extension, is_junk_path};
use crate::store::{
    AudioId, ContainerId, ContainerSource, GroupType, Location, LocationId, LocationSource, Store,
    relpath,
};
use crate::volumes::join_rel;

/// A file found by the walk.
#[derive(Debug, Clone)]
struct FileStat {
    name: String,
    size: u64,
    mtime: i64,
}

/// One folder's audio files and zips (junk and other files are left out silently).
#[derive(Debug, Default)]
struct DirListing {
    rel: String,
    audio: Vec<FileStat>,
    zips: Vec<FileStat>,
}

/// A member before planning.
struct Prepared {
    source: LocationSource,
    display: String,
    size: i64,
    mtime: i64,
    parts: Vec<String>,
    label: String,
    sort: i64,
    embedded: bool,
    is_main: bool,
    existing: Option<Location>,
    /// The stored location already holds exactly this content (and, for loose files, `(size, mtime)` matched).
    unchanged: bool,
    identity: Result<(i64, u32), ItemError>,
    loaded: Option<LoadedSource>,
}

/// Where a zip's entries live, for locations, display and pack/kind.
struct ZipCtx<'p> {
    container: ContainerId,
    error_container: ContainerId,
    /// Display prefix: `zip` or `zip > inner zip`.
    display: String,
    /// Ancestor parts above the entry path: `[zip]` or `[zip, inner zip entry]`.
    parts: Vec<&'p str>,
}

pub(crate) struct Reader<'s, 'a> {
    sh: &'s ScanShared<'a>,
    root_path: PathBuf,
    root_name: String,
    spool: &'s Spool,
    to_writer: Sender<ToWriter>,
    to_decode: SyncSender<DecodeJob>,
    bytes: Arc<Budget>,
    /// Content scheduled for embedding in this scan: decoded once however many places it is found.
    scheduled: HashSet<(i64, u32)>,
    next_key: GroupKey,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Streams a file through CRC32 without keeping it (song versions are never decoded).
fn stream_crc(path: &Path) -> Result<(i64, u32), ItemError> {
    let io = |e: std::io::Error| ItemError::new(format!("i/o error: {e}"), true);
    let mut file = fs::File::open(path).map_err(io)?;
    let mut hasher = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total: u64 = 0;
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(io(e)),
        };
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    if total == 0 {
        return Err(ItemError::new("input is empty", false));
    }
    Ok((i64::try_from(total).unwrap_or(i64::MAX), hasher.finalize()))
}

impl<'s, 'a> Reader<'s, 'a> {
    pub fn new(
        sh: &'s ScanShared<'a>,
        root_path: PathBuf,
        spool: &'s Spool,
        to_writer: Sender<ToWriter>,
        to_decode: SyncSender<DecodeJob>,
        bytes: Arc<Budget>,
    ) -> Self {
        let root_name = file_name(&root_path);
        Self {
            sh,
            root_path,
            root_name,
            spool,
            to_writer,
            to_decode,
            bytes,
            scheduled: HashSet::new(),
            next_key: 0,
        }
    }

    /// Walks and plans the whole root (or until cancelled). Senders drop when this returns.
    pub fn run(mut self) {
        self.sh
            .tracker
            .update(|p| p.phase = super::ScanPhase::Walking);
        self.sh.tracker.flush();
        let dirs = self.walk();
        self.sh
            .tracker
            .update(|p| p.phase = super::ScanPhase::Scanning);
        self.sh.tracker.flush();
        for dir in &dirs {
            if self.sh.stopped() {
                return;
            }
            self.scan_loose(dir);
            for zip in &dir.zips {
                if self.sh.stopped() {
                    return;
                }
                self.scan_zip(dir, zip);
            }
        }
    }

    /// Runs a store call; a failure is fatal for the scan (the database is unusable) and returns `None`.
    fn db<T>(&self, f: impl FnOnce(&Store) -> crate::store::Result<T>) -> Option<T> {
        match f(&self.sh.store()) {
            Ok(v) => Some(v),
            Err(e) => {
                self.sh.fail(format!("database error: {e}"));
                None
            }
        }
    }

    fn send(&self, msg: ToWriter) {
        // The writer only stops receiving after a fatal error, which already stopped the scan.
        let _ = self.to_writer.send(msg);
    }

    // ---- walk -------------------------------------------------------------------------------------------------

    /// Lists every folder below the root, depth first in name order. Symlinks, junctions and mount points are not
    /// followed; `__MACOSX` folders, AppleDouble files and non-audio files are skipped silently. A folder that cannot
    /// be listed is a scan error, and what was stored below it is kept (marked seen).
    fn walk(&mut self) -> Vec<DirListing> {
        let mut out = Vec::new();
        let mut stack = vec![String::new()];
        while let Some(rel) = stack.pop() {
            if self.sh.stopped() {
                break;
            }
            let abs = join_rel(&self.root_path, &rel);
            let entries = match fs::read_dir(&abs) {
                Ok(e) => e,
                Err(e) => {
                    self.unreadable(&rel, &format!("cannot list folder: {e}"));
                    continue;
                }
            };
            let mut listing = DirListing {
                rel: rel.clone(),
                ..DirListing::default()
            };
            let mut subdirs = Vec::new();
            for entry in entries {
                let entry = match entry {
                    Ok(e) => e,
                    Err(e) => {
                        self.unreadable(&rel, &format!("cannot list folder: {e}"));
                        continue;
                    }
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                let child = relpath::join(&rel, &name);
                if is_junk_path(&name) {
                    continue;
                }
                let kind = match entry.file_type() {
                    Ok(k) => k,
                    Err(e) => {
                        self.unreadable(&child, &format!("cannot read: {e}"));
                        continue;
                    }
                };
                // Junctions, symlinks and mount points report as symlinks without being followed.
                if kind.is_symlink() {
                    continue;
                }
                if kind.is_dir() {
                    subdirs.push(child);
                    continue;
                }
                let is_zip = is_zip_path(&name);
                if !kind.is_file() || !(is_zip || has_supported_extension(&name)) {
                    continue;
                }
                let meta = match entry.metadata() {
                    Ok(m) => m,
                    Err(e) => {
                        self.unreadable(&child, &format!("cannot read: {e}"));
                        continue;
                    }
                };
                let stat = FileStat {
                    name,
                    size: meta.len(),
                    mtime: meta.modified().map(unix_secs).unwrap_or(0),
                };
                if is_zip {
                    listing.zips.push(stat);
                } else {
                    listing.audio.push(stat);
                }
            }
            listing.audio.sort_by(|a, b| a.name.cmp(&b.name));
            listing.zips.sort_by(|a, b| a.name.cmp(&b.name));
            let (files, zips) = (listing.audio.len() as u64, listing.zips.len() as u64);
            self.sh.tracker.update(|p| {
                p.files_found += files;
                p.zips_found += zips;
            });
            out.push(listing);
            // Reverse so the stack pops subfolders in name order.
            subdirs.sort();
            stack.extend(subdirs.into_iter().rev());
        }
        out
    }

    /// A folder or file that could not be read: record it and keep what is stored below it.
    fn unreadable(&self, rel: &str, message: &str) {
        let shown = if rel.is_empty() { "." } else { rel };
        self.sh.record_error(None, shown, message);
        let (root, generation) = (self.sh.root, self.sh.generation);
        self.db(|s| s.mark_subtree_seen(root, rel, generation));
    }

    // ---- planning ---------------------------------------------------------------------------------------------

    /// Whether `(size, crc32)` still has to be embedded in this scan (not already embedded for the model, not
    /// scheduled by another location). Marks it scheduled when it does.
    fn claim_embedding(&mut self, size: i64, crc32: u32) -> Option<bool> {
        if self.scheduled.contains(&(size, crc32)) {
            return Some(false);
        }
        let model = self.sh.model_id.clone();
        let embedded = self.db(|s| match s.find_audio(size, crc32)? {
            Some(a) => s.has_embeddings(a.id, &model),
            None => Ok(false),
        })?;
        if !embedded {
            self.scheduled.insert((size, crc32));
        }
        Some(!embedded)
    }

    /// True when every member already sits, with this exact shape, in one stored group. Mirrors the writer: identical
    /// content twice in one folder is one member, and a group's type follows its distinct member count.
    fn group_unchanged(&self, group_type: GroupType, members: &[Prepared]) -> Option<bool> {
        let all: Vec<(AudioId, bool, bool)> = members
            .iter()
            .map(|m| {
                m.existing
                    .as_ref()
                    .map(|l| (l.audio_id, m.embedded, m.is_main))
            })
            .collect::<Option<_>>()?;
        let main = all.iter().find(|m| m.2).map(|m| m.0);
        let mut seen = HashSet::new();
        let ids: Vec<(AudioId, bool)> = all
            .iter()
            .filter(|(a, ..)| seen.insert(*a))
            .map(|(a, embedded, _)| (*a, *embedded))
            .collect();
        let group_type = match group_type {
            GroupType::Takes if ids.len() < 2 => GroupType::Single,
            GroupType::Single if ids.len() > 1 => GroupType::Takes,
            t => t,
        };
        let main = (group_type == GroupType::Song).then_some(main).flatten();
        self.db(|s| {
            let Some(first) = ids.first() else {
                return Ok(false);
            };
            let Some(gid) = s.group_of_audio(first.0)? else {
                return Ok(false);
            };
            let Some(group) = s.get_group(gid)? else {
                return Ok(false);
            };
            Ok(group.group_type == group_type
                && group.main_audio_id == main
                && group.members.len() == ids.len()
                && ids.iter().all(|(a, embedded)| {
                    group
                        .members
                        .iter()
                        .any(|m| m.audio_id == *a && m.embedded == *embedded)
                }))
        })
    }

    /// Decides what each member needs, skips a group that is entirely unchanged, otherwise sends its plan and then
    /// its decode jobs. `fetch(i)` reads member `i`'s bytes when they are needed and not loaded yet.
    fn plan_group(
        &mut self,
        group: &FileGroup,
        mut members: Vec<Prepared>,
        container: Option<ContainerId>,
        error_container: Option<ContainerId>,
        fetch: &mut dyn FnMut(usize) -> Result<LoadedSource, ItemError>,
    ) {
        let n = members.len() as u64;
        let mut states: Vec<MemberState> = Vec::with_capacity(members.len());
        let mut duplicates = Vec::with_capacity(members.len());
        for (i, m) in members.iter_mut().enumerate() {
            let state = match &m.identity {
                Err(e) => MemberState::Failed(e.clone()),
                Ok((size, crc)) if m.embedded => match self.claim_embedding(*size, *crc) {
                    None => return,
                    Some(true) => {
                        // Content that failed to decode before (and no decoder has changed since): report the
                        // remembered error instead of decoding it again on every rescan. It stays scheduled, so
                        // other copies of it in this scan are not decoded either.
                        let Some(known) = self.db(|s| s.decode_failure(*size, *crc)) else {
                            return;
                        };
                        if let Some(message) = known {
                            m.loaded = None;
                            states.push(MemberState::Failed(
                                ItemError::new(message, false).content(),
                            ));
                            duplicates.push(false);
                            continue;
                        }
                        if m.loaded.is_none() {
                            match fetch(i) {
                                Ok(l) => m.loaded = Some(l),
                                Err(e) => {
                                    // Let another location of the same content try.
                                    self.scheduled.remove(&(*size, *crc));
                                    m.loaded = None;
                                    states.push(MemberState::Failed(e));
                                    duplicates.push(false);
                                    continue;
                                }
                            }
                        }
                        MemberState::Pending
                    }
                    Some(false) => MemberState::Ready,
                },
                Ok(_) => MemberState::Ready,
            };
            if !matches!(state, MemberState::Pending) {
                m.loaded = None;
            }
            duplicates.push(m.embedded && !m.unchanged && matches!(state, MemberState::Ready));
            states.push(state);
        }

        let all_ready = states.iter().all(|s| matches!(s, MemberState::Ready));
        if all_ready && members.iter().all(|m| m.unchanged) && !self.sh.replan {
            match self.group_unchanged(group.group_type, &members) {
                None => return,
                Some(true) => {
                    let ids: Vec<LocationId> = members
                        .iter()
                        .filter_map(|m| m.existing.as_ref().map(|l| l.id))
                        .collect();
                    let generation = self.sh.generation;
                    self.db(|s| s.mark_locations_seen(&ids, generation));
                    self.sh.tracker.update(|p| {
                        p.files_done += n;
                        p.skipped += n;
                    });
                    return;
                }
                Some(false) => {}
            }
        }

        let in_song = group.group_type == GroupType::Song;
        let pack = {
            let lead: Vec<&str> = members[0].parts.iter().map(String::as_str).collect();
            grouping::pack_of(&grouping::ancestors(&lead), in_song, &self.root_name)
        };
        let key = self.next_key;
        self.next_key += 1;
        let mut jobs: Vec<(usize, LoadedSource, Option<String>)> = Vec::new();
        let mut planned = Vec::with_capacity(members.len());
        let mut parts = Vec::with_capacity(members.len());
        for (i, ((m, state), duplicate)) in
            members.into_iter().zip(states).zip(duplicates).enumerate()
        {
            let (crc32, content_size) = m.identity.as_ref().map_or((0, m.size), |(s, c)| (*c, *s));
            if let Some(loaded) = m.loaded {
                let ext = extension_of(&m.display).map(str::to_owned);
                jobs.push((i, loaded, ext));
            }
            parts.push(m.parts);
            planned.push(MemberPlan {
                source: m.source,
                display: m.display,
                size: content_size,
                mtime: m.mtime,
                crc32,
                label: m.label,
                sort: m.sort,
                is_main: m.is_main,
                existing: m.existing.map(|l| l.id),
                duplicate,
                state,
            });
        }
        self.send(ToWriter::Group(GroupPlan {
            key,
            group_type: group.group_type,
            name: group.name.clone(),
            pack,
            parts,
            container,
            error_container,
            members: planned,
        }));
        for (member, loaded, ext) in jobs {
            let permit = self.bytes.acquire(loaded.size());
            let job = DecodeJob {
                group: key,
                member,
                loaded,
                ext,
                permit,
            };
            if self.to_decode.send(job).is_err() {
                return;
            }
        }
    }

    fn prepared(
        &self,
        file: &grouping::GroupedFile,
        source: LocationSource,
        display: String,
        size: i64,
        mtime: i64,
        parts: Vec<String>,
    ) -> Prepared {
        Prepared {
            source,
            display,
            size,
            mtime,
            parts,
            label: file.label.clone(),
            sort: file.sort,
            embedded: file.embedded(),
            is_main: file.role == Role::Main,
            existing: None,
            unchanged: false,
            identity: Err(ItemError::new("not read", true)),
            loaded: None,
        }
    }

    // ---- loose files ------------------------------------------------------------------------------------------

    fn scan_loose(&mut self, dir: &DirListing) {
        if dir.audio.is_empty() {
            return;
        }
        let rels: Vec<String> = dir
            .audio
            .iter()
            .map(|f| relpath::join(&dir.rel, &f.name))
            .collect();
        let refs: Vec<&str> = rels.iter().map(String::as_str).collect();
        let max = self.sh.config.audio.max_input_bytes;
        for group in grouping::group_paths(&refs) {
            if self.sh.stopped() {
                return;
            }
            let mut members = Vec::with_capacity(group.members.len());
            for file in &group.members {
                let stat = &dir.audio[file.index];
                let rel = &rels[file.index];
                let abs = join_rel(&self.root_path, rel);
                let size = i64::try_from(stat.size).unwrap_or(i64::MAX);
                let mut m = self.prepared(
                    file,
                    LocationSource::Loose {
                        rel_path: rel.clone(),
                    },
                    rel.clone(),
                    size,
                    stat.mtime,
                    vec![rel.clone()],
                );
                self.sh.tracker.update(|p| p.current = Some(rel.clone()));
                let root = self.sh.root;
                let Some(existing) = self.db(|s| s.find_loose_location(root, rel)) else {
                    return;
                };
                let unchanged = existing
                    .as_ref()
                    .is_some_and(|l| l.size == size && l.mtime == stat.mtime);
                m.identity = if unchanged {
                    let audio_id = existing.as_ref().map(|l| l.audio_id);
                    match self.db(|s| audio_id.map_or(Ok(None), |a| s.get_audio(a))) {
                        None => return,
                        Some(Some(a)) => Ok((a.spec.size, a.spec.crc32)),
                        Some(None) => Err(ItemError::new("stored audio row is missing", false)),
                    }
                } else if m.embedded {
                    match audio::load_file(&abs, max) {
                        Ok(loaded) => {
                            let id = (
                                i64::try_from(loaded.size()).unwrap_or(i64::MAX),
                                loaded.crc32,
                            );
                            m.loaded = Some(loaded);
                            Ok(id)
                        }
                        Err(e) => Err(ItemError::from_audio(&e)),
                    }
                } else {
                    stream_crc(&abs)
                };
                m.unchanged = unchanged;
                m.existing = existing;
                members.push(m);
            }
            let root_path = self.root_path.clone();
            let mut fetch = |i: usize| -> Result<LoadedSource, ItemError> {
                let rel = &rels[group.members[i].index];
                audio::load_file(&join_rel(&root_path, rel), max)
                    .map_err(|e| ItemError::from_audio(&e))
            };
            self.plan_group(&group, members, None, None, &mut fetch);
        }
    }

    // ---- zips -------------------------------------------------------------------------------------------------

    fn scan_zip(&mut self, dir: &DirListing, stat: &FileStat) {
        let rel = relpath::join(&dir.rel, &stat.name);
        let size = i64::try_from(stat.size).unwrap_or(i64::MAX);
        let (root, generation) = (self.sh.root, self.sh.generation);
        self.sh.tracker.update(|p| p.current = Some(rel.clone()));
        let (model, replan) = (self.sh.model_id.clone(), self.sh.replan);
        let Some((container, skip)) = self.db(|s| {
            let c = s.ensure_container(
                root,
                &ContainerSource::OnDisk {
                    rel_path: rel.clone(),
                },
                generation,
            )?;
            let skip = !replan
                && c.is_unchanged(size, stat.mtime)
                && !s.container_needs_embeddings(c.id, &model)?;
            if skip {
                s.mark_container_seen(c.id, generation)?;
            } else {
                s.clear_container_scan_errors(c.id)?;
            }
            Ok((c.id, skip))
        }) else {
            return;
        };
        if skip {
            self.sh.tracker.update(|p| {
                p.zips_done += 1;
                p.zips_skipped += 1;
            });
            return;
        }
        let mut reader = match ZipReader::open(&join_rel(&self.root_path, &rel)) {
            Ok(r) => r,
            Err(e) => {
                self.zip_failed(container, &rel, &ItemError::from_archive(&e));
                return;
            }
        };
        let listing = match reader.list() {
            Ok(l) => l,
            Err(e) => {
                self.zip_failed(container, &rel, &ItemError::from_archive(&e));
                return;
            }
        };
        self.sh.tracker.update(|p| p.zips_opened += 1);
        self.send(ToWriter::ContainerOpened {
            id: container,
            parent: None,
        });
        let ctx = ZipCtx {
            container,
            error_container: container,
            display: rel.clone(),
            parts: vec![rel.as_str()],
        };
        self.scan_entries(&mut reader, &listing.entries, &ctx);
        let mut retry = false;
        for entry in listing.inner_zips() {
            if self.sh.stopped() {
                break;
            }
            retry |= self.scan_inner(&mut reader, entry, &ctx);
        }
        let stat = (!self.sh.stopped()).then_some((size, stat.mtime));
        self.send(ToWriter::ContainerDone {
            id: container,
            stat,
            retry,
        });
        self.sh.tracker.update(|p| p.zips_done += 1);
    }

    /// A zip that could not be opened or listed: record it, keep what is stored inside it, read it again next time.
    fn zip_failed(&self, container: ContainerId, rel: &str, e: &ItemError) {
        self.sh.record_error(Some(container), rel, &e.message);
        let generation = self.sh.generation;
        self.db(|s| s.mark_container_seen(container, generation));
        self.sh.tracker.update(|p| p.zips_done += 1);
    }

    /// An inner zip: spooled and read only when it is new or changed. Returns true when it failed for a transient
    /// reason (its outer zip must then be read again next time).
    fn scan_inner(
        &mut self,
        outer: &mut FileZipReader,
        entry: &ZipEntry,
        outer_ctx: &ZipCtx<'_>,
    ) -> bool {
        let display = format!("{} > {}", outer_ctx.display, entry.path);
        let (root, generation) = (self.sh.root, self.sh.generation);
        if let Err(e) = outer.check_inner(entry) {
            let e = ItemError::from_archive(&e);
            self.sh
                .record_error(Some(outer_ctx.error_container), &display, &e.message);
            // Keep what an earlier scan stored inside it, like every other error path.
            let parent = outer_ctx.container;
            self.db(|s| match s.find_inner_container(parent, &entry.path)? {
                Some(id) => s.mark_container_seen(id, generation),
                None => Ok(()),
            });
            return e.retry;
        }
        let (model, replan) = (self.sh.model_id.clone(), self.sh.replan);
        // An inner zip's "stat" is its (size, CRC32) in the outer central directory (it has no reliable mtime).
        let stat = (
            i64::try_from(entry.size).unwrap_or(i64::MAX),
            i64::from(entry.crc32),
        );
        let source = ContainerSource::Inner {
            parent: outer_ctx.container,
            entry_path: entry.path.clone(),
        };
        let Some((container, skip)) = self.db(|s| {
            let c = s.ensure_container(root, &source, generation)?;
            let skip = !replan
                && c.is_unchanged(stat.0, stat.1)
                && !s.container_needs_embeddings(c.id, &model)?;
            if skip {
                s.mark_container_seen(c.id, generation)?;
            }
            Ok((c.id, skip))
        }) else {
            return true;
        };
        if skip {
            return false;
        }
        self.sh
            .tracker
            .update(|p| p.current = Some(display.clone()));
        let mut spooled = match self.spool.spool(outer, entry, &mut |_| {}) {
            Ok(s) => s,
            Err(e) => {
                let e = ItemError::from_archive(&e);
                self.sh
                    .record_error(Some(outer_ctx.error_container), &display, &e.message);
                self.db(|s| s.mark_container_seen(container, generation));
                return e.retry;
            }
        };
        let listing = match spooled.reader().list() {
            Ok(l) => l,
            Err(e) => {
                let e = ItemError::from_archive(&e);
                self.sh
                    .record_error(Some(outer_ctx.error_container), &display, &e.message);
                self.db(|s| s.mark_container_seen(container, generation));
                return e.retry;
            }
        };
        self.send(ToWriter::ContainerOpened {
            id: container,
            parent: Some(outer_ctx.container),
        });
        let mut parts = outer_ctx.parts.clone();
        parts.push(entry.path.as_str());
        let ctx = ZipCtx {
            container,
            error_container: outer_ctx.error_container,
            display: display.clone(),
            parts,
        };
        self.scan_entries(spooled.reader(), &listing.entries, &ctx);
        for deeper in listing.inner_zips() {
            // Inside an inner zip every zip is too deep (PLAN section 4): listed as a skipped scan error.
            if let Err(e) = spooled.reader().check_inner(deeper) {
                self.sh.record_error(
                    Some(outer_ctx.error_container),
                    &format!("{display} > {}", deeper.path),
                    &e.to_string(),
                );
            }
        }
        let done = (!self.sh.stopped()).then_some(stat);
        self.send(ToWriter::ContainerDone {
            id: container,
            stat: done,
            retry: false,
        });
        false
    }

    /// Groups and plans the audio entries of one zip.
    fn scan_entries(&mut self, reader: &mut FileZipReader, entries: &[ZipEntry], ctx: &ZipCtx<'_>) {
        let audio: Vec<&ZipEntry> = entries
            .iter()
            .filter(|e| e.kind == crate::archive::EntryKind::Audio)
            .collect();
        let OnePerPath {
            kept,
            duplicated,
            unresolved,
        } = one_per_path(&audio, |path| reader.find(path));
        for (path, err) in &unresolved {
            self.sh.record_error(
                Some(ctx.error_container),
                &format!("{} > {path}", ctx.display),
                &err.to_string(),
            );
        }
        for path in &duplicated {
            self.sh.record_error(
                Some(ctx.error_container),
                &format!("{} > {path}", ctx.display),
                "the zip lists this path more than once; only one copy is indexed",
            );
        }
        self.sh
            .tracker
            .update(|p| p.files_found += kept.len() as u64);

        let container = ctx.container;
        let Some(existing) = self.db(|s| s.locations_in_container(container)) else {
            return;
        };
        let existing: HashMap<String, Location> = existing
            .into_iter()
            .filter_map(|l| l.entry_path.clone().map(|p| (p, l)))
            .collect();
        // A path whose copy could not be picked keeps what an earlier scan stored for it (error paths keep rows).
        let keep: Vec<LocationId> = unresolved
            .iter()
            .filter_map(|(path, _)| existing.get(*path).map(|l| l.id))
            .collect();
        if !keep.is_empty() {
            let generation = self.sh.generation;
            if self
                .db(|s| s.mark_locations_seen(&keep, generation))
                .is_none()
            {
                return;
            }
        }
        let paths: Vec<&str> = kept.iter().map(|e| e.path.as_str()).collect();
        let max = self.sh.config.audio.max_input_bytes;
        for group in grouping::group_paths(&paths) {
            if self.sh.stopped() {
                return;
            }
            let mut members = Vec::with_capacity(group.members.len());
            for file in &group.members {
                let e = kept[file.index];
                let mut parts: Vec<String> = ctx.parts.iter().map(|p| (*p).to_owned()).collect();
                parts.push(e.path.clone());
                let display = format!("{} > {}", ctx.display, e.path);
                let size = i64::try_from(e.size).unwrap_or(i64::MAX);
                let mut m = self.prepared(
                    file,
                    LocationSource::Entry {
                        container_id: container,
                        entry_path: e.path.clone(),
                    },
                    display,
                    size,
                    e.mtime.unwrap_or(0),
                    parts,
                );
                let stored = existing.get(&e.path).cloned();
                if let Some(l) = &stored {
                    let audio_id = l.audio_id;
                    let Some(audio) = self.db(|s| s.get_audio(audio_id)) else {
                        return;
                    };
                    m.unchanged =
                        audio.is_some_and(|a| a.spec.size == size && a.spec.crc32 == e.crc32);
                }
                m.existing = stored;
                m.identity = match e.skip_error() {
                    Some(err) => Err(ItemError::from_archive(&err)),
                    None => Ok((size, e.crc32)),
                };
                members.push(m);
            }
            let mut fetch = |i: usize| -> Result<LoadedSource, ItemError> {
                reader
                    .load_entry(kept[group.members[i].index], max)
                    .map_err(|e| ItemError::from_archive(&e))
            };
            self.plan_group(
                &group,
                members,
                Some(container),
                Some(ctx.error_container),
                &mut fetch,
            );
        }
    }
}

/// The audio entries of one zip, one per path.
struct OnePerPath<'a> {
    /// The entries to index, in zip order.
    kept: Vec<&'a ZipEntry>,
    /// Paths the zip lists more than once (one copy kept, unless the path is also unresolved).
    duplicated: Vec<&'a str>,
    /// Duplicated paths whose copy could not be picked: none of them is indexed.
    unresolved: Vec<(&'a str, ArchiveError)>,
}

/// One zip can list the same path twice; a location is unique per path, and playback finds an entry by path, so keep
/// the entry `find` returns.
fn one_per_path<'a>(
    audio: &[&'a ZipEntry],
    mut find: impl FnMut(&str) -> Result<ZipEntry, ArchiveError>,
) -> OnePerPath<'a> {
    let mut by_path: HashMap<&str, usize> = HashMap::new();
    for e in audio {
        *by_path.entry(e.path.as_str()).or_default() += 1;
    }
    let mut out = OnePerPath {
        kept: Vec::with_capacity(audio.len()),
        duplicated: Vec::new(),
        unresolved: Vec::new(),
    };
    let mut dup_done: HashSet<&str> = HashSet::new();
    for e in audio {
        if by_path.get(e.path.as_str()).copied().unwrap_or(0) < 2 {
            out.kept.push(e);
            continue;
        }
        if !dup_done.insert(e.path.as_str()) {
            continue;
        }
        match find(&e.path) {
            Ok(found) => {
                if let Some(k) = audio.iter().find(|a| a.index == found.index) {
                    out.kept.push(k);
                }
            }
            Err(err) => out.unresolved.push((e.path.as_str(), err)),
        }
        out.duplicated.push(e.path.as_str());
    }
    out.kept.sort_by_key(|e| e.index);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::EntryKind;

    fn entry(index: usize, path: &str) -> ZipEntry {
        ZipEntry {
            index,
            path: path.into(),
            kind: EntryKind::Audio,
            size: 1,
            compressed_size: 1,
            crc32: 0,
            compression: "Stored".into(),
            compression_supported: true,
            encrypted: false,
            mtime: None,
        }
    }

    #[test]
    fn one_per_path_keeps_the_copy_find_returns() {
        let entries = [entry(0, "a.wav"), entry(1, "b.wav"), entry(2, "a.wav")];
        let audio: Vec<&ZipEntry> = entries.iter().collect();
        let r = one_per_path(&audio, |path| {
            assert_eq!(path, "a.wav");
            Ok(entries[2].clone())
        });
        let kept: Vec<usize> = r.kept.iter().map(|e| e.index).collect();
        assert_eq!(kept, [1, 2]);
        assert_eq!(r.duplicated, ["a.wav"]);
        assert!(r.unresolved.is_empty());
    }

    #[test]
    fn one_per_path_reports_a_path_find_cannot_resolve_and_keeps_no_copy() {
        let entries = [entry(0, "a.wav"), entry(1, "b.wav"), entry(2, "a.wav")];
        let audio: Vec<&ZipEntry> = entries.iter().collect();
        let r = one_per_path(&audio, |path| {
            Err(ArchiveError::EntryNotFound {
                entry: path.to_owned(),
            })
        });
        let kept: Vec<usize> = r.kept.iter().map(|e| e.index).collect();
        assert_eq!(kept, [1]);
        assert_eq!(r.duplicated, ["a.wav"]);
        assert_eq!(r.unresolved.len(), 1);
        assert_eq!(r.unresolved[0].0, "a.wav");
    }
}

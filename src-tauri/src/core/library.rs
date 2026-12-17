//! Library roots (add / remove / rebind / watch), packs, stars and scan errors.
//!
//! Startup follows the VC-07 notes: `refresh_volumes` (collect rebind proposals) -> `root_statuses` for the initial
//! state (the watcher's first poll is a silent baseline) -> `RootWatcher`; on every `RootOnline` the volumes are
//! refreshed again. Everything that can block on a network share runs on a worker thread with a side connection.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use vc_core::store::{GcReport, GroupId, RootId, TrackKind, VolumeId};
use vc_core::volumes::{
    DEFAULT_POLL_INTERVAL, RootAdded, RootEvent, RootState, RootStatus, RootWatcher, RootsSnapshot,
    SerialMatch, VolumeError, add_root_with, confirm_rebind, refresh_volumes, root_status,
    roots_absorbed_by,
};

use super::{Core, available_path, lock, now, read, spawn_named, write};
use crate::dto::{
    AppError, PackDto, RebindProposalDto, RootAddDto, RootDto, RootStateDto, ScanErrorDto,
    SerialMatchDto, ShortlistEntryDto, TrackKindDto, path_string,
};
use crate::events::{
    AppEvent, LibraryChange, LibraryChanged, RootMissing, RootOffline, RootOnline, RootUnconfirmed,
};

impl Core {
    // ---- startup and watching -------------------------------------------------------------------------------------

    /// VC-07 startup flow, then the watcher. Runs on a worker thread.
    pub(crate) fn startup_roots(self: &Arc<Self>) {
        match self.side_store() {
            Ok(side) => match refresh_volumes(&side, &*self.volumes, now()) {
                Ok(refresh) => {
                    for rebind in &refresh.proposed {
                        tracing::info!(
                            volume = rebind.volume_id.0,
                            label = %rebind.label,
                            "a connected drive looks like a stored one (needs confirmation)"
                        );
                    }
                }
                Err(e) => tracing::warn!(error = %e, "cannot refresh volumes"),
            },
            Err(e) => tracing::warn!(error = %e, "cannot open the library to refresh volumes"),
        }
        match self.refresh_roots() {
            Ok(statuses) => tracing::info!(roots = statuses.len(), "library roots read"),
            Err(e) => tracing::warn!(error = %e, "cannot read the state of the library roots"),
        }
        self.start_watcher();
    }

    fn start_watcher(self: &Arc<Self>) {
        let weak: Weak<Core> = Arc::downgrade(self);
        let load_from = weak.clone();
        let load = move || match load_from.upgrade() {
            Some(core) => RootsSnapshot::load(&lock(&core.store)).map_err(VolumeError::from),
            None => Ok(RootsSnapshot::default()),
        };
        let (watcher, events) =
            match RootWatcher::spawn(Arc::clone(&self.volumes), load, DEFAULT_POLL_INTERVAL) {
                Ok(pair) => pair,
                Err(e) => {
                    tracing::error!(error = %e, "cannot start the drive watcher");
                    return;
                }
            };
        *lock(&self.watcher) = Some(watcher);
        spawn_named("vc-root-events", move || {
            // The loop ends when the watcher (and with it the sender) is dropped.
            while let Ok(event) = events.recv() {
                let Some(core) = weak.upgrade() else { break };
                core.on_root_event(event);
            }
        });
    }

    /// Reacts to a watcher event: refresh what the UI and search rely on, then tell the UI.
    pub(crate) fn on_root_event(self: &Arc<Self>, event: RootEvent) {
        match event {
            RootEvent::RootOnline { root_id, path } => {
                // A reconnected drive may carry a new label or serial.
                if let Ok(side) = self.side_store()
                    && let Err(e) = refresh_volumes(&side, &*self.volumes, now())
                {
                    tracing::warn!(error = %e, "cannot refresh volumes");
                }
                self.refresh_after_event();
                self.clear_missing_prompt(root_id);
                self.schedule_reconnect_rescan(root_id);
                self.emit(AppEvent::RootOnline(RootOnline {
                    root_id: root_id.0,
                    path: path_string(&path),
                }));
                // A drive that missed a model re-index (or a rules re-plan) catches up with the reconnect re-scan above:
                // it is gated by the settle time, the cooldown and the settings, like every automatic scan.
                self.emit_update();
            }
            RootEvent::RootOffline {
                root_id,
                volume_label,
            } => {
                lock(&self.rescan).offline(root_id);
                self.refresh_after_event();
                self.clear_missing_prompt(root_id);
                self.emit(AppEvent::RootOffline(RootOffline {
                    root_id: root_id.0,
                    volume_label,
                }));
                self.emit_update();
            }
            RootEvent::RootMissing { root_id, path } => {
                lock(&self.rescan).offline(root_id);
                self.refresh_after_event();
                self.note_missing_root(root_id, path.clone());
                self.emit(AppEvent::RootMissing(RootMissing {
                    root_id: root_id.0,
                    path: path_string(&path),
                }));
            }
            RootEvent::RootUnconfirmed {
                root_id,
                path,
                rebind,
            } => {
                self.refresh_after_event();
                self.emit(AppEvent::RootUnconfirmed(RootUnconfirmed {
                    root_id: root_id.0,
                    path: path_string(&path),
                    rebind: RebindProposalDto::from(&rebind),
                }));
            }
        }
    }

    fn refresh_after_event(&self) {
        if let Err(e) = self.refresh_roots() {
            tracing::warn!(error = %e, "cannot refresh the state of the library roots");
        }
    }

    // ---- state cache ----------------------------------------------------------------------------------------------

    /// Re-reads every root's state (blocking: may wait for a dead share), allows readable roots in the asset scope
    /// and updates the cache search and playback use.
    pub(crate) fn refresh_roots(&self) -> Result<Vec<RootStatus>, AppError> {
        let snapshot = RootsSnapshot::load(&self.side_store()?)?;
        let statuses = snapshot.resolve(&*self.volumes)?;
        for status in &statuses {
            if let Some(path) = available_path(&status.state) {
                self.allow_asset_dir(path);
            }
        }
        let mut cache = write(&self.roots);
        cache.statuses.clone_from(&statuses);
        cache.loaded = true;
        Ok(statuses)
    }

    /// Allows `dir` in the asset scope once.
    fn allow_asset_dir(&self, dir: &Path) {
        if lock(&self.allowed_dirs).insert(dir.to_path_buf()) {
            self.host.allow_asset_dir(dir);
        }
    }

    pub(crate) fn ensure_roots_loaded(&self) -> Result<(), AppError> {
        if read(&self.roots).loaded {
            return Ok(());
        }
        self.refresh_roots().map(|_| ())
    }

    /// Roots whose files can be read now. A failure to read the drive state counts as "none online".
    pub(crate) fn available_root_ids(&self) -> std::collections::HashSet<RootId> {
        if let Err(e) = self.ensure_roots_loaded() {
            tracing::warn!(error = %e, "cannot tell which roots are online");
        }
        read(&self.roots).available_ids()
    }

    // ---- commands -------------------------------------------------------------------------------------------------

    /// Every root with its state.
    pub fn roots_list(&self) -> Result<Vec<RootDto>, AppError> {
        self.ensure_roots_loaded()?;
        let statuses = read(&self.roots).statuses.clone();
        let store = lock(&self.store);
        statuses
            .iter()
            .map(|status| {
                let track_count = store.count_locations(status.root.id)?;
                let error_count = store.count_scan_errors(status.root.id)?;
                Ok(root_dto(
                    status,
                    u32::try_from(track_count).unwrap_or(u32::MAX),
                    u32::try_from(error_count).unwrap_or(u32::MAX),
                ))
            })
            .collect()
    }

    /// Adds a folder as a library root and queues a scan of it (the root stays added when the scan cannot be
    /// queued, e.g. no model yet: see `scan_error`). A folder inside an existing root is refused (`Covered`); a
    /// parent absorbs the roots below it. A folder on a drive that looks like a stored one
    /// comes back as `RebindProposed`: ask the user, then `rebind_confirm`, or add again with `new_volume`.
    pub fn root_add(
        self: &Arc<Self>,
        path: &str,
        serial_match: SerialMatchDto,
    ) -> Result<RootAddDto, AppError> {
        let serial_match = match serial_match {
            SerialMatchDto::Propose => SerialMatch::Propose,
            SerialMatchDto::NewVolume => SerialMatch::NewVolume,
        };
        // Blocking on a share: use a side connection.
        let side = self.side_store()?;
        // Roots this folder would absorb leave the scan queue first (and cannot be queued again until the merge is
        // done): a scan still running for one would otherwise write for a root id that no longer exists.
        let absorbing =
            roots_absorbed_by(&side, &*self.volumes, Path::new(path)).unwrap_or_default();
        let guard = self.begin_removal(&absorbing);
        for root in &absorbing {
            self.detach_root_from_queue(*root)?;
        }
        let added = add_root_with(&side, &*self.volumes, Path::new(path), now(), serial_match)?;
        drop(guard);
        Ok(match added {
            RootAdded::Added {
                root_id,
                absorbed,
                path,
            } => {
                tracing::info!(root = root_id.0, absorbed = absorbed.len(), "root added");
                self.library_changed(LibraryChange::RootAdded);
                let scan = self.scan_root(root_id.0);
                if let Err(e) = &scan {
                    tracing::info!(root = root_id.0, error = %e, "no scan queued for the new root");
                }
                RootAddDto::Added {
                    root_id: root_id.0,
                    absorbed: absorbed.iter().map(|id| id.0).collect(),
                    path: path_string(&path),
                    scan_queued: scan.is_ok(),
                    scan_error: scan.err().map(|e| e.to_string()),
                }
            }
            RootAdded::AlreadyAdded { root_id, path } => RootAddDto::AlreadyAdded {
                root_id: root_id.0,
                path: path_string(&path),
            },
            RootAdded::RebindProposed { rebind, path } => RootAddDto::RebindProposed {
                rebind: RebindProposalDto::from(&rebind),
                path: path_string(&path),
            },
        })
    }

    /// The user said the connected drive is the stored one: move the stored volume to it (its roots, tracks and stars
    /// follow). With `then_add`, the folder that triggered the question is added right after.
    pub fn rebind_confirm(
        self: &Arc<Self>,
        volume_id: i64,
        key: &str,
        then_add: Option<&str>,
    ) -> Result<Option<RootAddDto>, AppError> {
        {
            let side = self.side_store()?;
            confirm_rebind(&side, &*self.volumes, VolumeId(volume_id), key, now())?;
        }
        tracing::info!(volume = volume_id, "drive rebound after confirmation");
        self.library_changed(LibraryChange::VolumeRebound);
        then_add
            .map(|path| self.root_add(path, SerialMatchDto::Propose))
            .transpose()
    }

    /// Removes a root and the tracks that only it held (the user's explicit action). A queued or running scan of it
    /// is stopped first and none can be queued meanwhile. A root whose folder is missing from a connected drive goes
    /// through the queue's decision (which re-checks that it is still missing).
    pub fn root_remove(self: &Arc<Self>, root_id: i64) -> Result<(), AppError> {
        let root = RootId(root_id);
        let _guard = self.begin_removal(&[root]);
        let status = root_status(&self.side_store()?, &*self.volumes, root)?
            .ok_or_else(|| AppError::not_found("root"))?;
        self.detach_root_from_queue(root)?;
        if let RootState::Missing { path } = status.state {
            self.remove_missing_root(root, path)?;
            tracing::info!(root = root_id, "missing root removed");
        } else {
            let report = lock(&self.store).remove_root(root)?;
            tracing::info!(
                root = root_id,
                audio_deleted = report.audio_deleted,
                "root removed"
            );
            self.apply_gc_report(&report);
        }
        self.library_changed(LibraryChange::RootRemoved);
        Ok(())
    }

    /// The user confirms a root whose folder is gone from a connected drive: remove it. This is the one removal path
    /// for a missing root: the scan queue re-checks that the folder is missing right now (so a click while the drive
    /// is unplugged cannot delete anything), deletes the root and the tracks only it held, and updates the index.
    pub fn root_confirm_missing(self: &Arc<Self>, root_id: i64) -> Result<(), AppError> {
        let _guard = self.begin_removal(&[RootId(root_id)]);
        let path = self.missing_path(root_id)?;
        self.remove_missing_root(RootId(root_id), path)?;
        tracing::info!(root = root_id, "root removed after confirmation");
        self.library_changed(LibraryChange::RootRemoved);
        Ok(())
    }

    /// Applies a store garbage-collection report to the in-memory index (see the table in `vc_core::search`).
    pub(crate) fn apply_gc_report(self: &Arc<Self>, report: &GcReport) {
        let result = self.index.commit_gc(&lock(&self.store), report);
        if let Err(e) = result {
            tracing::warn!(error = %e, "cannot update the search index");
        }
        self.reload_index_if_behind();
    }

    /// Roots, groups or overrides changed in the store: re-read the whole catalog into the index and the root cache,
    /// and tell the UI.
    pub(crate) fn library_changed(self: &Arc<Self>, reason: LibraryChange) {
        if self.index_loaded.load(Ordering::SeqCst) {
            // A side connection, so the (long) catalog read does not hold the main one. Before the first load the
            // load itself reads the current catalog.
            match self.side_store() {
                Ok(side) => {
                    if let Err(e) = self.index.reload_catalog(&side) {
                        tracing::warn!(error = %e, "cannot update the search index");
                    }
                }
                Err(e) => tracing::warn!(error = %e, "cannot update the search index"),
            }
            self.reload_index_if_behind();
        }
        if let Err(e) = self.refresh_roots() {
            tracing::warn!(error = %e, "cannot refresh the state of the library roots");
        }
        self.emit(AppEvent::LibraryChanged(LibraryChanged { reason }));
    }

    // ---- packs ----------------------------------------------------------------------------------------------------

    /// Every pack with its kind (after overrides) and size, for the pack filter and the Music / SFX override.
    pub fn packs_list(&self) -> Result<Vec<PackDto>, AppError> {
        let store = lock(&self.store);
        let overrides: BTreeMap<String, TrackKind> =
            store.list_pack_overrides()?.into_iter().collect();
        // pack -> (rows per kind: music, sfx)
        let mut counts: BTreeMap<String, [u32; 2]> = BTreeMap::new();
        for group in store.list_groups()? {
            let entry = counts.entry(group.pack).or_default();
            entry[usize::from(group.kind == TrackKind::Sfx)] += 1;
        }
        Ok(counts
            .into_iter()
            .map(|(pack, [music, sfx])| {
                let overridden = overrides.get(&pack).copied();
                let kind = overridden.unwrap_or(if sfx > music {
                    TrackKind::Sfx
                } else {
                    TrackKind::Music
                });
                PackDto {
                    pack,
                    kind: kind.into(),
                    overridden: overridden.is_some(),
                    group_count: music + sfx,
                }
            })
            .collect())
    }

    /// Forces a pack to Music or SFX, or (with `None`) clears the override.
    pub fn pack_kind_override(
        self: &Arc<Self>,
        pack: &str,
        kind: Option<TrackKindDto>,
    ) -> Result<(), AppError> {
        {
            let store = lock(&self.store);
            match kind {
                Some(kind) => store.set_pack_override(pack, kind.into())?,
                None => store.clear_pack_override(pack)?,
            }
        }
        self.library_changed(LibraryChange::PackOverride);
        Ok(())
    }

    // ---- stars ----------------------------------------------------------------------------------------------------

    /// Adds a row to the shortlist.
    pub fn star(&self, group_id: i64) -> Result<(), AppError> {
        let store = lock(&self.store);
        if store.get_group(GroupId(group_id))?.is_none() {
            return Err(AppError::not_found("group"));
        }
        store.star_group(GroupId(group_id), now())?;
        Ok(())
    }

    /// Removes a row from the shortlist.
    pub fn unstar(&self, group_id: i64) -> Result<(), AppError> {
        lock(&self.store).unstar_group(GroupId(group_id))?;
        Ok(())
    }

    /// The shortlist, most recently starred first. Rows on a disconnected drive are flagged `online: false` but kept.
    /// Each entry carries its members (so the row can list versions or takes) and, when a search has run, the best
    /// window of the audio it plays against that search's query.
    pub fn shortlist_list(&self) -> Result<Vec<ShortlistEntryDto>, AppError> {
        let available = self.available_root_ids();
        let roots = read(&self.roots);
        let store = lock(&self.store);
        let latest_query = lock(&self.recent)
            .back()
            .map(|r| (r.query.clone(), r.model.clone()));
        let mut entries = Vec::new();
        for (group_id, starred_at) in store.list_starred()? {
            let Some(group) = store.get_group(group_id)? else {
                continue;
            };
            // What to play: Main, else the first embedded member, else the first member.
            let member = group
                .main_audio_id
                .and_then(|main| group.members.iter().find(|m| m.audio_id == main))
                .or_else(|| group.members.iter().find(|m| m.embedded))
                .or_else(|| group.members.first());
            let Some(member) = member else { continue };
            let ids: Vec<_> = group.members.iter().map(|m| m.audio_id).collect();
            let all_facts = store.audio_facts(&ids)?;
            let facts = all_facts.iter().find(|f| f.id == member.audio_id);
            // The drive to name in "Connect {drive} to play", as search rows get it.
            let drive_of = |facts: Option<&vc_core::store::AudioFacts>| {
                facts.and_then(|f| {
                    f.roots.iter().find_map(|root| {
                        roots
                            .statuses
                            .iter()
                            .find(|s| s.root.id == *root)
                            .map(|s| s.volume_label.clone())
                    })
                })
            };
            let is_online = |facts: Option<&vc_core::store::AudioFacts>| {
                facts.is_some_and(|f| f.roots.iter().any(|r| available.contains(r)))
            };
            let online = is_online(facts);
            let group_type: crate::dto::GroupTypeDto = group.group_type.into();
            let members = group
                .members
                .iter()
                .map(|m| {
                    let member_facts = all_facts.iter().find(|f| f.id == m.audio_id);
                    let member_online = is_online(member_facts);
                    crate::dto::RowMemberDto {
                        audio_id: m.audio_id.0,
                        label: m.label.clone(),
                        duration_sec: member_facts.and_then(|f| f.duration_sec),
                        embedded: m.embedded,
                        online: member_online,
                        is_best: m.audio_id == member.audio_id,
                        cosine: None,
                        role: crate::dto::MemberRoleDto::from_parts(
                            group_type, m.embedded, &m.label,
                        ),
                        volume_label: if member_online {
                            None
                        } else {
                            drive_of(member_facts)
                        },
                    }
                })
                .collect();
            let best_start_sec = latest_query.as_ref().and_then(|(query, model)| {
                let index = self.index.read();
                if !self.index_loaded.load(Ordering::SeqCst) || index.ensure_model(model).is_err() {
                    return None;
                }
                let windows = index.window_scores(member.audio_id, query, None)?;
                crate::dto::WindowStripDto::new(
                    windows.into_iter().map(Into::into).collect(),
                    false,
                )
                .best_start_sec
            });
            entries.push(ShortlistEntryDto {
                group_id: group.id.0,
                group_type,
                name: group.name,
                pack: group.pack,
                kind: group.kind.into(),
                audio_id: member.audio_id.0,
                label: member.label.clone(),
                duration_sec: facts.and_then(|f| f.duration_sec),
                title: facts.and_then(|f| f.title.clone()),
                artist: facts.and_then(|f| f.artist.clone()),
                album: facts.and_then(|f| f.album.clone()),
                bpm: facts.and_then(|f| f.bpm),
                online,
                volume_label: if online { None } else { drive_of(facts) },
                members,
                best_start_sec,
                starred_at,
            });
        }
        Ok(entries)
    }

    // ---- scan errors ----------------------------------------------------------------------------------------------

    /// The per-file errors recorded for a root, newest first.
    pub fn scan_errors_list(&self, root_id: i64) -> Result<Vec<ScanErrorDto>, AppError> {
        Ok(lock(&self.store)
            .list_scan_errors(RootId(root_id))?
            .into_iter()
            .map(|e| ScanErrorDto {
                id: e.id,
                root_id: e.root_id.0,
                location: e.location,
                error: e.error,
                at: e.at,
            })
            .collect())
    }
}

/// The folder's own name, or the whole path for a drive root (`E:\`).
fn root_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

fn root_dto(status: &RootStatus, track_count: u32, error_count: u32) -> RootDto {
    let (state, current_path, error, rebind) = match &status.state {
        RootState::Online { path } => (RootStateDto::Online, Some(path_string(path)), None, None),
        RootState::Unconfirmed { path, rebind } => (
            RootStateDto::Unconfirmed,
            Some(path_string(path)),
            None,
            Some(RebindProposalDto::from(rebind)),
        ),
        RootState::Offline => (RootStateDto::Offline, None, None, None),
        RootState::Missing { path } => (RootStateDto::Missing, Some(path_string(path)), None, None),
        RootState::Unreadable { path, error } => (
            RootStateDto::Unreadable,
            Some(path_string(path)),
            Some(error.clone()),
            None,
        ),
    };
    let name_source = current_path.as_deref().unwrap_or(&status.root.display_path);
    RootDto {
        name: root_name(name_source),
        id: status.root.id.0,
        volume_id: status.root.volume_id.0,
        volume_label: status.volume_label.clone(),
        display_path: status.root.display_path.clone(),
        current_path,
        state,
        error,
        rebind,
        last_scanned_at: status.root.last_scanned_at,
        track_count,
        error_count,
    }
}

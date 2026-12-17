//! The writer thread: commits each group (audio + locations + embeddings + group) in one transaction as soon as its
//! members are embedded, then updates the shared search index through its serialized updater; marks a zip complete
//! only after every group in it (and in its inner zips) was committed.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;

use super::plan::{
    Decoded, GroupKey, GroupPlan, ItemError, MemberResult, MemberState, ScanShared, ToWriter,
};
use crate::archive::grouping;
use crate::search::SharedIndex;
use crate::store::{
    AudioId, AudioSpec, ContainerId, GroupMemberSpec, GroupSpec, GroupType, LocationId,
    RecordedTrack, Store, WindowEmbedding,
};

struct Pending {
    plan: GroupPlan,
    results: Vec<Option<MemberResult>>,
    waiting: usize,
}

/// Completion bookkeeping of one zip being read.
struct Track {
    /// Groups (and inner zips) not finished yet.
    outstanding: usize,
    /// Set by `ContainerDone`: the stat to record, or `None` when the zip must be read again.
    done: Option<Option<(i64, i64)>>,
    parent: Option<ContainerId>,
    /// Something inside failed transiently or was dropped: do not mark the zip complete.
    poisoned: bool,
}

/// What one committed group changed.
struct Committed {
    vectors: Vec<(AudioId, Vec<WindowEmbedding>)>,
    /// Audio whose catalog facts must be refreshed.
    touched: Vec<AudioId>,
    embedded: u64,
    windows: u64,
    duplicates: u64,
}

pub(crate) struct Writer<'s, 'a> {
    sh: &'s ScanShared<'a>,
    index: Option<&'s SharedIndex>,
    pending: HashMap<GroupKey, Pending>,
    containers: HashMap<ContainerId, Track>,
}

/// The member's outcome as `Ok(decoded, if any)` or the reason it is left out.
fn outcome(
    state: &MemberState,
    result: Option<MemberResult>,
) -> Result<Option<Decoded>, ItemError> {
    match (state, result) {
        (MemberState::Failed(e), _) => Err(e.clone()),
        (MemberState::Ready, _) => Ok(None),
        (MemberState::Pending, Some(MemberResult::Embedded(d))) => Ok(Some(d)),
        (MemberState::Pending, Some(MemberResult::Failed(e))) => Err(e),
        (MemberState::Pending, Some(MemberResult::Cancelled) | None) => {
            Err(ItemError::new("cancelled", true))
        }
    }
}

impl<'s, 'a> Writer<'s, 'a> {
    pub fn new(sh: &'s ScanShared<'a>, index: Option<&'s SharedIndex>) -> Self {
        Self {
            sh,
            index,
            pending: HashMap::new(),
            containers: HashMap::new(),
        }
    }

    /// Runs until every sender is gone. Groups still waiting then (a cancel) are dropped uncommitted.
    pub fn run(mut self, rx: Receiver<ToWriter>) {
        while let Ok(msg) = rx.recv() {
            self.handle(msg);
        }
    }

    fn handle(&mut self, msg: ToWriter) {
        match msg {
            ToWriter::ContainerOpened { id, parent } => {
                self.containers.insert(
                    id,
                    Track {
                        outstanding: 0,
                        done: None,
                        parent,
                        poisoned: false,
                    },
                );
                if let Some(t) = parent.and_then(|p| self.containers.get_mut(&p)) {
                    t.outstanding += 1;
                }
            }
            ToWriter::Group(plan) => {
                if let Some(t) = plan.container.and_then(|c| self.containers.get_mut(&c)) {
                    t.outstanding += 1;
                }
                let waiting = plan
                    .members
                    .iter()
                    .filter(|m| matches!(m.state, MemberState::Pending))
                    .count();
                let results = plan.members.iter().map(|_| None).collect();
                if waiting == 0 {
                    self.finish(plan, results);
                } else {
                    self.pending.insert(
                        plan.key,
                        Pending {
                            plan,
                            results,
                            waiting,
                        },
                    );
                }
            }
            ToWriter::Member {
                group,
                member,
                result,
            } => {
                let Some(p) = self.pending.get_mut(&group) else {
                    return;
                };
                if let Some(slot) = p.results.get_mut(member)
                    && slot.is_none()
                {
                    *slot = Some(result);
                    p.waiting = p.waiting.saturating_sub(1);
                }
                if p.waiting == 0
                    && let Some(p) = self.pending.remove(&group)
                {
                    self.finish(p.plan, p.results);
                }
            }
            ToWriter::ContainerDone { id, stat, retry } => {
                if let Some(t) = self.containers.get_mut(&id) {
                    t.done = Some(stat);
                    t.poisoned |= retry;
                }
                self.try_close(id);
            }
        }
    }

    fn poison(&mut self, id: Option<ContainerId>) {
        if let Some(t) = id.and_then(|c| self.containers.get_mut(&c)) {
            t.poisoned = true;
        }
    }

    /// One fewer outstanding item in `id`; close it if that was the last.
    fn release(&mut self, id: Option<ContainerId>) {
        let Some(id) = id else { return };
        if let Some(t) = self.containers.get_mut(&id) {
            t.outstanding = t.outstanding.saturating_sub(1);
        }
        self.try_close(id);
    }

    fn try_close(&mut self, mut id: ContainerId) {
        loop {
            let ready = self
                .containers
                .get(&id)
                .is_some_and(|t| t.outstanding == 0 && t.done.is_some());
            if !ready {
                return;
            }
            let Some(t) = self.containers.remove(&id) else {
                return;
            };
            let complete = match t.done {
                Some(Some(stat)) if !t.poisoned => Some(stat),
                _ => None,
            };
            if let Some((size, mtime)) = complete
                && let Err(e) = self.sh.store().complete_container(id, size, mtime)
            {
                self.sh.fail(format!("database error: {e}"));
            }
            let Some(parent) = t.parent else { return };
            if let Some(p) = self.containers.get_mut(&parent) {
                p.poisoned |= complete.is_none();
                p.outstanding = p.outstanding.saturating_sub(1);
            }
            id = parent;
        }
    }

    fn finish(&mut self, plan: GroupPlan, results: Vec<Option<MemberResult>>) {
        let container = plan.container;
        let n = plan.members.len() as u64;
        let cancelled = results
            .iter()
            .any(|r| matches!(r, Some(MemberResult::Cancelled)));
        if cancelled || self.sh.stopped() {
            // Not committed: the zip holding it must be read again.
            self.poison(container);
            self.release(container);
            return;
        }
        let mut outcomes = Vec::with_capacity(plan.members.len());
        for (m, r) in plan.members.iter().zip(results) {
            outcomes.push(outcome(&m.state, r));
        }
        let retry = outcomes.iter().any(|o| o.as_ref().is_err_and(|e| e.retry));
        let store = self.sh.store();
        let committed = store.atomic(|s| self.commit(s, &plan, &mut outcomes));
        let committed = match committed {
            Ok(c) => Some(c),
            Err(e) => {
                // Nothing of the group was written; report every member and keep what was stored for them.
                for o in &mut outcomes {
                    if o.is_ok() {
                        *o = Err(ItemError::new(format!("could not be stored: {e}"), true));
                    }
                }
                None
            }
        };
        // Failed members: record the error, keep their previous location (if any) from being pruned.
        let mut keep: Vec<LocationId> = Vec::new();
        let mut errors: Vec<(String, String)> = Vec::new();
        for (m, o) in plan.members.iter().zip(&outcomes) {
            if let Err(e) = o {
                keep.extend(m.existing);
                errors.push((m.display.clone(), e.message.clone()));
                // Content that cannot be decoded: its copies stored without vectors are not "unfinished" work.
                if e.bad_content
                    && matches!(m.state, MemberState::Pending)
                    && let Err(db) = store.record_decode_failure(
                        m.size,
                        m.crc32,
                        &e.message,
                        super::plan::unix_now(),
                    )
                {
                    self.sh.fail(format!("database error: {db}"));
                }
            }
        }
        if !keep.is_empty()
            && let Err(e) = store.mark_locations_seen(&keep, self.sh.generation)
        {
            self.sh.fail(format!("database error: {e}"));
        }
        if let (Some(index), Some(c)) = (self.index, &committed) {
            let vectors: Vec<(AudioId, &[WindowEmbedding])> =
                c.vectors.iter().map(|(a, w)| (*a, w.as_slice())).collect();
            // A refused update only leaves the in-memory index behind until its next load; the store is right.
            let _ = index.commit_tracks(&store, &self.sh.model_id, &vectors, &c.touched);
        }
        drop(store);
        for (display, message) in errors {
            self.sh
                .record_error(plan.error_container, &display, &message);
        }
        if let Some(c) = &committed {
            self.sh.tracker.update(|p| {
                p.embedded += c.embedded;
                p.windows += c.windows;
                p.duplicates += c.duplicates;
            });
        }
        self.sh.tracker.update(|p| p.files_done += n);
        if retry || committed.is_none() {
            self.poison(container);
        }
        self.release(container);
    }

    /// Inside one transaction: every member's audio + location (+ embeddings), then the group. Members whose
    /// outcome is an error are left out (a song whose Main failed records its versions' locations only).
    fn commit(
        &self,
        s: &Store,
        plan: &GroupPlan,
        outcomes: &mut [Result<Option<Decoded>, ItemError>],
    ) -> crate::store::Result<Committed> {
        let (root, generation, model) = (self.sh.root, self.sh.generation, &self.sh.model_id);
        let mut recorded: Vec<(usize, RecordedTrack, Option<f64>)> = Vec::new();
        let mut out = Committed {
            vectors: Vec::new(),
            touched: Vec::new(),
            embedded: 0,
            windows: 0,
            duplicates: 0,
        };
        for (i, (m, o)) in plan.members.iter().zip(outcomes.iter_mut()).enumerate() {
            let decoded = match o {
                Ok(d) => d.take(),
                Err(_) => continue,
            };
            let spec = AudioSpec {
                size: m.size,
                crc32: m.crc32,
                duration_sec: decoded.as_ref().map(|d| d.duration_secs),
                sample_rate: decoded.as_ref().map(|d| d.sample_rate),
                title: decoded.as_ref().and_then(|d| d.tags.title.clone()),
                artist: decoded.as_ref().and_then(|d| d.tags.artist.clone()),
                album: decoded.as_ref().and_then(|d| d.tags.album.clone()),
                bpm: decoded.as_ref().and_then(|d| d.tags.bpm).map(f64::from),
            };
            let rec = s.record_track_report(&spec, root, &m.source, m.size, m.mtime, generation)?;
            out.touched.push(rec.audio_id);
            out.touched.extend(rec.replaced_audio);
            if let Some(d) = decoded {
                s.replace_embeddings(rec.audio_id, model, &d.windows)?;
                out.embedded += 1;
                out.windows += d.windows.len() as u64;
                out.vectors.push((rec.audio_id, d.windows));
            } else if m.duplicate {
                out.duplicates += 1;
            }
            recorded.push((i, rec, spec.duration_sec));
        }

        if let Some(spec) = self.group_spec(s, plan, &recorded)? {
            let gid = s.upsert_group(&spec)?;
            // A merge can move members between groups: refresh every member of the result too.
            if let Some(g) = s.get_group(gid)? {
                out.touched.extend(g.members.iter().map(|m| m.audio_id));
            }
        }
        out.touched.sort();
        out.touched.dedup();
        Ok(out)
    }

    /// The group to upsert from the recorded members, or `None` when it cannot be formed (a song without its Main).
    fn group_spec(
        &self,
        s: &Store,
        plan: &GroupPlan,
        recorded: &[(usize, RecordedTrack, Option<f64>)],
    ) -> crate::store::Result<Option<GroupSpec>> {
        let main = recorded
            .iter()
            .find(|(i, ..)| plan.members[*i].is_main)
            .map(|(_, r, _)| r.audio_id);
        if plan.group_type == GroupType::Song && main.is_none() {
            return Ok(None);
        }
        // Identical content twice in one folder is one member.
        let mut seen = HashSet::new();
        let members: Vec<(usize, &RecordedTrack, Option<f64>)> = recorded
            .iter()
            .filter(|(_, r, _)| seen.insert(r.audio_id))
            .map(|(i, r, d)| (*i, r, *d))
            .collect();
        let Some(&(lead, lead_rec, lead_duration)) = members.first() else {
            return Ok(None);
        };
        let group_type = match plan.group_type {
            GroupType::Takes if members.len() < 2 => GroupType::Single,
            GroupType::Single if members.len() > 1 => GroupType::Takes,
            t => t,
        };
        let duration = match lead_duration {
            Some(d) => d,
            None => s
                .get_audio(lead_rec.audio_id)?
                .and_then(|a| a.spec.duration_sec)
                .unwrap_or(0.0),
        };
        let parts: Vec<&str> = plan.parts[lead].iter().map(String::as_str).collect();
        let kind = grouping::kind_for(&grouping::ancestors(&parts), duration);
        Ok(Some(GroupSpec {
            group_type,
            pack: plan.pack.clone(),
            name: plan.name.clone(),
            kind,
            main_audio_id: (group_type == GroupType::Song).then_some(main).flatten(),
            members: members
                .iter()
                .map(|(i, r, _)| {
                    let m = &plan.members[*i];
                    GroupMemberSpec {
                        audio_id: r.audio_id,
                        label: m.label.clone(),
                        sort: m.sort,
                        embedded: group_type != GroupType::Song || m.is_main,
                    }
                })
                .collect(),
            source: Some(lead_rec.location_id),
        }))
    }
}

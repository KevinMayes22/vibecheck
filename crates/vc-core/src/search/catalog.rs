//! Row metadata the ranking needs, mirrored from the store: groups (with the pack kind override applied), audio
//! facts and tags, and the roots each audio has a location in. Loaded once and refreshed per audio / group during
//! scans; searching never touches the database.
//!
//! Updates are split in two so the app never does SQLite I/O while holding the index write lock:
//! [`Catalog::read_delta`] reads from the store with `&self` (read lock or none), [`Catalog::apply`] applies the
//! result with `&mut self` (no I/O).

use std::collections::{HashMap, HashSet};

use crate::store::{AudioFacts, AudioId, Group, GroupId, Result, RootId, Store};

/// Facts about one audio.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AudioMeta {
    pub duration_sec: Option<f64>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub bpm: Option<f64>,
    /// Roots holding at least one location of the audio (sorted, unique).
    pub roots: Vec<RootId>,
    /// Lowercased `title artist album` for the tag text filter.
    pub tag_text: String,
}

impl From<AudioFacts> for AudioMeta {
    fn from(f: AudioFacts) -> Self {
        let mut roots = f.roots;
        roots.sort();
        roots.dedup();
        let tag_text = [&f.title, &f.artist, &f.album]
            .into_iter()
            .flatten()
            .map(|s| s.to_lowercase())
            .collect::<Vec<_>>()
            .join("\n");
        Self {
            duration_sec: f.duration_sec,
            title: f.title,
            artist: f.artist,
            album: f.album,
            bpm: f.bpm,
            roots,
            tag_text,
        }
    }
}

/// A group plus its lowercased name for the tag text filter.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GroupMeta {
    pub group: Group,
    pub name_text: String,
}

impl From<Group> for GroupMeta {
    fn from(group: Group) -> Self {
        let name_text = group.name.to_lowercase();
        Self { group, name_text }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Catalog {
    pub groups: HashMap<GroupId, GroupMeta>,
    pub audio: HashMap<AudioId, AudioMeta>,
    /// Which group each audio is a member of.
    pub audio_group: HashMap<AudioId, GroupId>,
}

/// Catalog changes read from the store, to be applied to the index with
/// [`SearchIndex::apply_delta`](super::SearchIndex::apply_delta). Opaque; build it with the `SearchIndex::*_delta`
/// methods. It is stamped with the index generation it was read against and only applies to that exact state.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogDelta {
    pub(crate) kind: DeltaKind,
    pub(crate) generation: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DeltaKind {
    /// Replace the whole catalog (vectors are kept).
    Full(Catalog),
    /// Per-id changes.
    Partial {
        /// Audio deleted from the store: vectors, facts and group membership go.
        removed_audio: Vec<AudioId>,
        /// Audio re-read; those missing from `facts` no longer exist.
        audio: Vec<AudioId>,
        facts: Vec<AudioFacts>,
        /// Groups re-read; those missing from `found` no longer exist.
        groups: Vec<GroupId>,
        found: Vec<Group>,
    },
}

impl Catalog {
    /// Reads the whole catalog in one read transaction.
    pub fn load(store: &Store) -> Result<Self> {
        store.atomic(|s| {
            let mut catalog = Self {
                audio: s
                    .list_audio_facts()?
                    .into_iter()
                    .map(|f| (f.id, AudioMeta::from(f)))
                    .collect(),
                ..Self::default()
            };
            for group in s.list_groups()? {
                catalog.put_group(group);
            }
            Ok(catalog)
        })
    }

    /// Reads, in one read transaction, what applying these changes needs: facts of `audio`, and every group that
    /// `removed_audio` or `audio` belong (or belonged) to plus `groups`.
    pub fn read_delta(
        &self,
        store: &Store,
        removed_audio: &[AudioId],
        audio: &[AudioId],
        groups: &[GroupId],
    ) -> Result<DeltaKind> {
        store.atomic(|s| {
            let mut wanted: Vec<GroupId> = groups.to_vec();
            wanted.extend(
                removed_audio
                    .iter()
                    .chain(audio)
                    .filter_map(|a| self.audio_group.get(a).copied()),
            );
            for &a in audio {
                wanted.extend(s.group_of_audio(a)?);
            }
            wanted.sort();
            wanted.dedup();
            let mut found = Vec::with_capacity(wanted.len());
            for &g in &wanted {
                found.extend(s.get_group(g)?);
            }
            Ok(DeltaKind::Partial {
                removed_audio: removed_audio.to_vec(),
                audio: audio.to_vec(),
                facts: s.audio_facts(audio)?,
                groups: wanted,
                found,
            })
        })
    }

    /// Applies the catalog part of a partial delta (the caller drops the vectors of removed audio). Returns the
    /// audio that no longer exists.
    pub fn apply_partial(
        &mut self,
        removed_audio: &[AudioId],
        audio: &[AudioId],
        facts: Vec<AudioFacts>,
        groups: &[GroupId],
        found: Vec<Group>,
    ) -> Vec<AudioId> {
        let mut gone: Vec<AudioId> = removed_audio.to_vec();
        let present: HashSet<AudioId> = facts.iter().map(|f| f.id).collect();
        gone.extend(audio.iter().filter(|a| !present.contains(a)));
        for &id in &gone {
            self.remove_audio(id);
        }
        for f in facts {
            self.audio.insert(f.id, AudioMeta::from(f));
        }
        for &g in groups {
            self.remove_group(g);
        }
        for group in found {
            self.put_group(group);
        }
        gone
    }

    /// Forgets an audio: its facts and its membership (the group keeps its other members; a group left without
    /// members is dropped).
    pub fn remove_audio(&mut self, id: AudioId) {
        self.audio.remove(&id);
        if let Some(gid) = self.audio_group.remove(&id)
            && let Some(g) = self.groups.get_mut(&gid)
        {
            g.group.members.retain(|m| m.audio_id != id);
            if g.group.main_audio_id == Some(id) {
                g.group.main_audio_id = None;
            }
            if g.group.members.is_empty() {
                self.groups.remove(&gid);
            }
        }
    }

    pub fn remove_group(&mut self, id: GroupId) {
        if let Some(old) = self.groups.remove(&id) {
            for member in &old.group.members {
                if self.audio_group.get(&member.audio_id) == Some(&id) {
                    self.audio_group.remove(&member.audio_id);
                }
            }
        }
    }

    fn put_group(&mut self, group: Group) {
        let id = group.id;
        self.remove_group(id);
        for member in &group.members {
            // An audio is in at most one group; a stale previous holder loses it here.
            if let Some(previous) = self.audio_group.insert(member.audio_id, id)
                && previous != id
                && let Some(prev) = self.groups.get_mut(&previous)
            {
                prev.group.members.retain(|m| m.audio_id != member.audio_id);
            }
        }
        self.groups.insert(id, GroupMeta::from(group));
    }
}

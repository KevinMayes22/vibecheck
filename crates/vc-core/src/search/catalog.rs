//! Row metadata the ranking needs, mirrored from the store: groups (with the pack kind override applied), audio
//! facts and tags, and the roots each audio has a location in. Loaded once and refreshed per audio / group during
//! scans; searching never touches the database.

use std::collections::{HashMap, HashSet};

use rusqlite::params;

use crate::store::{AudioId, Group, GroupId, Result, RootId, Store};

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

impl AudioMeta {
    fn finish(mut self) -> Self {
        self.roots.sort();
        self.roots.dedup();
        self.tag_text = [&self.title, &self.artist, &self.album]
            .into_iter()
            .flatten()
            .map(|s| s.to_lowercase())
            .collect::<Vec<_>>()
            .join("\n");
        self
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

#[derive(Debug, Default, Clone)]
pub(crate) struct Catalog {
    pub groups: HashMap<GroupId, GroupMeta>,
    pub audio: HashMap<AudioId, AudioMeta>,
    /// Which group each audio is a member of.
    pub audio_group: HashMap<AudioId, GroupId>,
}

impl Catalog {
    pub fn load(store: &Store) -> Result<Self> {
        let mut audio = HashMap::new();
        {
            let mut stmt = store
                .conn()
                .prepare("SELECT id, duration_sec, title, artist, album, bpm FROM audio")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                audio.insert(row.get::<_, AudioId>(0)?, meta_from_row(row)?);
            }
        }
        {
            let mut stmt = store
                .conn()
                .prepare("SELECT DISTINCT audio_id, root_id FROM locations")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let id: AudioId = row.get(0)?;
                if let Some(meta) = audio.get_mut(&id) {
                    meta.roots.push(row.get(1)?);
                }
            }
        }
        let audio = audio
            .into_iter()
            .map(|(id, meta)| (id, meta.finish()))
            .collect();
        let mut catalog = Self {
            audio,
            ..Self::default()
        };
        for group in store.list_groups()? {
            catalog.put_group(group);
        }
        Ok(catalog)
    }

    /// Re-read the given audio (facts, locations, group membership) and every group they belong or belonged to.
    pub fn refresh_audio(&mut self, store: &Store, ids: &[AudioId]) -> Result<()> {
        let mut groups: HashSet<GroupId> = HashSet::new();
        for &id in ids {
            if let Some(old) = self.audio_group.get(&id) {
                groups.insert(*old);
            }
            match load_audio(store, id)? {
                Some(meta) => {
                    self.audio.insert(id, meta);
                }
                None => {
                    self.audio.remove(&id);
                }
            }
            if let Some(group) = store.group_of_audio(id)? {
                groups.insert(group);
            }
        }
        let groups: Vec<GroupId> = groups.into_iter().collect();
        self.refresh_groups(store, &groups)
    }

    /// Re-read groups (a missing one is dropped).
    pub fn refresh_groups(&mut self, store: &Store, ids: &[GroupId]) -> Result<()> {
        for &id in ids {
            match store.get_group(id)? {
                Some(group) => self.put_group(group),
                None => self.remove_group(id),
            }
        }
        Ok(())
    }

    pub fn remove_audio(&mut self, id: AudioId) {
        self.audio.remove(&id);
        // The group keeps a stale member entry until it is refreshed or removed; ranking skips audio without
        // metadata or vectors.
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

fn meta_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AudioMeta> {
    Ok(AudioMeta {
        duration_sec: row.get(1)?,
        title: row.get(2)?,
        artist: row.get(3)?,
        album: row.get(4)?,
        bpm: row.get(5)?,
        ..AudioMeta::default()
    })
}

fn load_audio(store: &Store, id: AudioId) -> Result<Option<AudioMeta>> {
    let conn = store.conn();
    let mut stmt = conn.prepare_cached(
        "SELECT id, duration_sec, title, artist, album, bpm FROM audio WHERE id = ?1",
    )?;
    let mut rows = stmt.query(params![id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let mut meta = meta_from_row(row)?;
    let mut stmt =
        conn.prepare_cached("SELECT DISTINCT root_id FROM locations WHERE audio_id = ?1")?;
    meta.roots = stmt
        .query_map(params![id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(meta.finish()))
}

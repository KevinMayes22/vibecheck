//! Which model the library is searched with, which one it is being re-indexed to, and how far each root got
//! (VC-21). See [`crate::reindex`] for the rules built on top.
//!
//! * `meta` holds the **active** model (whose vectors search uses) and an optional **target** model (the update the
//!   user accepted; scans embed with it once its files are ready). Both are a [`ModelRef`] (id + revision).
//! * `root_index` holds, per root, the model and grouping-rules version of its last *completed* scan.

use rusqlite::{OptionalExtension, params};

use super::{Result, RootId, Store};

const ACTIVE_ID: &str = "active_model";
const ACTIVE_REVISION: &str = "active_model_revision";
const TARGET_ID: &str = "target_model";
const TARGET_REVISION: &str = "target_model_revision";

/// A model as the library records it: the manifest id (also the embeddings' `model_id`) and its pinned revision.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModelRef {
    /// Manifest id; every vector embedded with this model carries it.
    pub id: String,
    /// The manifest revision it was installed at.
    pub revision: String,
}

impl ModelRef {
    /// A model reference.
    pub fn new(id: impl Into<String>, revision: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            revision: revision.into(),
        }
    }
}

/// How far a root got: the model and grouping-rules version of its last completed scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootIndexState {
    /// The root.
    pub root_id: RootId,
    /// Model every embedded track of the root had vectors for when the scan completed.
    pub model_id: String,
    /// Grouping / pack / kind rules version the scan applied ([`crate::archive::grouping::RULES_VERSION`]).
    pub rules_version: u32,
    /// When it completed (unix seconds).
    pub completed_at: i64,
}

impl Store {
    fn model_ref(&self, id_key: &str, revision_key: &str) -> Result<Option<ModelRef>> {
        Ok(match self.get_meta(id_key)? {
            Some(id) => Some(ModelRef {
                id,
                revision: self.get_meta(revision_key)?.unwrap_or_default(),
            }),
            None => None,
        })
    }

    fn set_model_ref(
        &self,
        id_key: &str,
        revision_key: &str,
        model: Option<&ModelRef>,
    ) -> Result<()> {
        self.atomic(|s| {
            match model {
                Some(m) => {
                    s.set_meta(id_key, &m.id)?;
                    s.set_meta(revision_key, &m.revision)?;
                }
                None => {
                    s.conn().execute(
                        "DELETE FROM meta WHERE key IN (?1, ?2)",
                        params![id_key, revision_key],
                    )?;
                }
            }
            Ok(())
        })
    }

    /// The model search uses (`None` for a library made before VC-21, until the app records it).
    pub fn active_model(&self) -> Result<Option<ModelRef>> {
        self.model_ref(ACTIVE_ID, ACTIVE_REVISION)
    }

    /// Records the active model.
    pub fn set_active_model(&self, model: &ModelRef) -> Result<()> {
        self.set_model_ref(ACTIVE_ID, ACTIVE_REVISION, Some(model))
    }

    /// The model the library is being re-indexed to, if an update was accepted and not swapped in yet.
    pub fn target_model(&self) -> Result<Option<ModelRef>> {
        self.model_ref(TARGET_ID, TARGET_REVISION)
    }

    /// Sets (or clears) the re-index target.
    pub fn set_target_model(&self, model: Option<&ModelRef>) -> Result<()> {
        self.set_model_ref(TARGET_ID, TARGET_REVISION, model)
    }

    /// The swap, in one commit: `model` becomes active and the target is cleared. Returns the previous active model.
    /// Vectors are not touched (delete the old model's with [`Store::delete_embeddings_except`] afterwards).
    pub fn swap_active_model(&self, model: &ModelRef) -> Result<Option<ModelRef>> {
        self.atomic(|s| {
            let old = s.active_model()?;
            s.set_active_model(model)?;
            s.set_target_model(None)?;
            Ok(old)
        })
    }

    /// Records that a scan of `root` completed with every embedded track embedded by `model_id`, grouped with
    /// `rules_version`.
    pub fn set_root_indexed(
        &self,
        root: RootId,
        model_id: &str,
        rules_version: u32,
        at: i64,
    ) -> Result<()> {
        self.conn().execute(
            "INSERT INTO root_index (root_id, model_id, rules_version, completed_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (root_id) DO UPDATE SET model_id = excluded.model_id,
                 rules_version = excluded.rules_version, completed_at = excluded.completed_at",
            params![root, model_id, rules_version, at],
        )?;
        Ok(())
    }

    /// The state of one root (`None`: it never completed a scan under this tracking).
    pub fn root_index_state(&self, root: RootId) -> Result<Option<RootIndexState>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT root_id, model_id, rules_version, completed_at FROM root_index
                 WHERE root_id = ?1",
                params![root],
                row_state,
            )
            .optional()?)
    }

    /// The state of every root that has one, by root id.
    pub fn root_index_states(&self) -> Result<Vec<RootIndexState>> {
        let mut stmt = self.conn().prepare(
            "SELECT root_id, model_id, rules_version, completed_at FROM root_index ORDER BY root_id",
        )?;
        let rows = stmt.query_map([], row_state)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Per root, how many embedded tracks with a location in it have no vector for `model_id` yet (roots with none
    /// left are omitted). A track in two roots counts in both.
    pub fn missing_embeddings_by_root(&self, model_id: &str) -> Result<Vec<(RootId, u64)>> {
        let mut stmt = self.conn().prepare(
            "SELECT l.root_id, COUNT(DISTINCT l.audio_id) FROM locations l
             JOIN group_members m ON m.audio_id = l.audio_id AND m.embedded = 1
             WHERE NOT EXISTS (SELECT 1 FROM embeddings e
                               WHERE e.audio_id = l.audio_id AND e.model_id = ?1)
             GROUP BY l.root_id ORDER BY l.root_id",
        )?;
        let rows = stmt.query_map(params![model_id], |row| {
            Ok((row.get::<_, RootId>(0)?, row.get::<_, i64>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (root, n) = row?;
            out.push((root, u64::try_from(n).unwrap_or(0)));
        }
        Ok(out)
    }

    /// Window rows stored for `model_id`.
    pub fn embedding_count(&self, model_id: &str) -> Result<u64> {
        let n: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM embeddings WHERE model_id = ?1",
            params![model_id],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// Every model id that has vectors stored.
    pub fn embedding_models(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn()
            .prepare("SELECT DISTINCT model_id FROM embeddings ORDER BY model_id")?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes the vectors of every model not in `keep` (after a swap: the old model, and any abandoned target).
    /// Returns the number of window rows removed.
    pub fn delete_embeddings_except(&self, keep: &[&str]) -> Result<usize> {
        self.atomic(|s| {
            let mut removed = 0;
            for model in s.embedding_models()? {
                if !keep.contains(&model.as_str()) {
                    removed += s.delete_model_embeddings(&model)?;
                }
            }
            Ok(removed)
        })
    }
}

fn row_state(row: &rusqlite::Row<'_>) -> rusqlite::Result<RootIndexState> {
    Ok(RootIndexState {
        root_id: row.get(0)?,
        model_id: row.get(1)?,
        rules_version: row.get(2)?,
        completed_at: row.get(3)?,
    })
}

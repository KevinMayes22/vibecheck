//! float16 window embeddings. See the module docs of `store` for the blob layout.

use half::f16;
use rusqlite::{OptionalExtension, params};

use super::{AudioId, Result, Store, StoreError};

/// Embedding dimension (both candidate CLAP models project to 512).
pub const EMBEDDING_DIM: usize = 512;

/// One window's embedding.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowEmbedding {
    /// Start of the window in the track, seconds.
    pub start_sec: f32,
    /// [`EMBEDDING_DIM`] values.
    pub vector: Vec<f16>,
}

impl WindowEmbedding {
    /// Convert an f32 vector (rounded to nearest f16).
    pub fn from_f32(start_sec: f32, vector: &[f32]) -> Self {
        Self {
            start_sec,
            vector: vector.iter().map(|v| f16::from_f32(*v)).collect(),
        }
    }
}

/// All vectors of one model, struct-of-arrays, in unspecified row order. Row `i` is window
/// `window_idx[i]` of `audio_ids[i]`; its vector is `data[i * dim..(i + 1) * dim]`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EmbeddingMatrix {
    /// Vector length.
    pub dim: usize,
    /// Owning audio per row.
    pub audio_ids: Vec<AudioId>,
    /// Window index per row.
    pub window_idx: Vec<u32>,
    /// Window start per row, seconds.
    pub start_secs: Vec<f32>,
    /// Row-major vectors.
    pub data: Vec<f16>,
}

impl EmbeddingMatrix {
    /// Number of rows.
    pub fn rows(&self) -> usize {
        self.audio_ids.len()
    }
}

fn encode(window: &WindowEmbedding) -> Result<Vec<u8>> {
    let vector = &window.vector;
    if vector.len() != EMBEDDING_DIM {
        return Err(StoreError::Invalid(format!(
            "embedding has {} values, expected {EMBEDDING_DIM}",
            vector.len()
        )));
    }
    // A non-finite value (e.g. a DirectML fp16 overflow) would poison every search score.
    if !window.start_sec.is_finite() || window.start_sec < 0.0 {
        return Err(StoreError::Invalid(format!(
            "window start {} is not a finite, non-negative time",
            window.start_sec
        )));
    }
    if vector.iter().any(|v| !v.is_finite()) {
        return Err(StoreError::Invalid(
            "embedding holds a non-finite value".into(),
        ));
    }
    let mut blob = Vec::with_capacity(EMBEDDING_DIM * 2);
    for value in vector {
        blob.extend_from_slice(&value.to_le_bytes());
    }
    Ok(blob)
}

fn decode_into(blob: &[u8], out: &mut Vec<f16>) -> Result<()> {
    if blob.len() != EMBEDDING_DIM * 2 {
        return Err(StoreError::Corrupt(format!(
            "embedding blob is {} bytes, expected {}",
            blob.len(),
            EMBEDDING_DIM * 2
        )));
    }
    out.extend(
        blob.chunks_exact(2)
            .map(|pair| f16::from_le_bytes([pair[0], pair[1]])),
    );
    Ok(())
}

impl Store {
    /// Replace all windows of `audio_id` for `model_id` atomically. Vectors of different models
    /// coexist but are never mixed. Refuses ([`StoreError::Invalid`], nothing written) a vector of
    /// the wrong length, a non-finite value or a non-finite / negative `start_sec`.
    pub fn replace_embeddings(
        &self,
        audio_id: AudioId,
        model_id: &str,
        windows: &[WindowEmbedding],
    ) -> Result<()> {
        // Validate and encode before touching the DB.
        let blobs = windows.iter().map(encode).collect::<Result<Vec<_>>>()?;
        self.atomic(|s| {
            s.conn().execute(
                "DELETE FROM embeddings WHERE audio_id = ?1 AND model_id = ?2",
                params![audio_id, model_id],
            )?;
            let mut stmt = s.conn().prepare_cached(
                "INSERT INTO embeddings (audio_id, model_id, window_idx, start_sec, vector)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (idx, (window, blob)) in windows.iter().zip(&blobs).enumerate() {
                stmt.execute(params![
                    audio_id,
                    model_id,
                    idx as i64,
                    window.start_sec,
                    blob
                ])?;
            }
            // It decoded after all (e.g. the file was fixed in place): forget the failure.
            s.conn().execute(
                "DELETE FROM decode_failures WHERE (size, crc32) =
                    (SELECT size, crc32 FROM audio WHERE id = ?1)",
                params![audio_id],
            )?;
            Ok(())
        })
    }

    /// Remembers that the content `(size, crc32)` cannot be decoded, so its copies without vectors do not make an
    /// unchanged zip look unfinished on every rescan. Cleared when the content is embedded.
    pub fn record_decode_failure(&self, size: i64, crc32: u32, error: &str, at: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO decode_failures (size, crc32, error, at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (size, crc32) DO UPDATE SET error = excluded.error, at = excluded.at",
            params![size, crc32, error, at],
        )?;
        Ok(())
    }

    /// The remembered decode error of the content `(size, crc32)`, if it is known to be undecodable.
    pub fn decode_failure(&self, size: i64, crc32: u32) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT error FROM decode_failures WHERE size = ?1 AND crc32 = ?2",
                params![size, crc32],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// The windows of one audio for a model, in window order.
    pub fn embedding_windows(
        &self,
        audio_id: AudioId,
        model_id: &str,
    ) -> Result<Vec<WindowEmbedding>> {
        let mut stmt = self.conn().prepare(
            "SELECT start_sec, vector FROM embeddings
             WHERE audio_id = ?1 AND model_id = ?2 ORDER BY window_idx",
        )?;
        let rows = stmt.query_map(params![audio_id, model_id], |row| {
            Ok((row.get::<_, f32>(0)?, row.get::<_, Vec<u8>>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (start_sec, blob) = row?;
            let mut vector = Vec::with_capacity(EMBEDDING_DIM);
            decode_into(&blob, &mut vector)?;
            out.push(WindowEmbedding { start_sec, vector });
        }
        Ok(out)
    }

    /// Whether the audio has any vector for the model.
    pub fn has_embeddings(&self, audio_id: AudioId, model_id: &str) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM embeddings WHERE audio_id = ?1 AND model_id = ?2)",
            params![audio_id, model_id],
            |row| row.get(0),
        )?)
    }

    /// Group members flagged `embedded` that have no vector for `model_id` yet (resume work list).
    pub fn audio_missing_embeddings(&self, model_id: &str) -> Result<Vec<AudioId>> {
        let mut stmt = self.conn().prepare(
            "SELECT m.audio_id FROM group_members m
             WHERE m.embedded = 1 AND NOT EXISTS
                (SELECT 1 FROM embeddings e WHERE e.audio_id = m.audio_id AND e.model_id = ?1)
               AND NOT EXISTS
                (SELECT 1 FROM audio a JOIN decode_failures f ON f.size = a.size AND f.crc32 = a.crc32
                 WHERE a.id = m.audio_id)
             ORDER BY m.audio_id",
        )?;
        let rows = stmt.query_map(params![model_id], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether any embedded group member with a location in container `id` (or in an inner zip
    /// of it) lacks vectors for `model_id`. A scan re-reads an unchanged zip when this is true
    /// (e.g. a demoted song's versions, or a new model), instead of skipping it.
    pub fn container_needs_embeddings(
        &self,
        id: super::ContainerId,
        model_id: &str,
    ) -> Result<bool> {
        Ok(self.conn().query_row(
            "WITH RECURSIVE tree(id) AS (
                SELECT id FROM containers WHERE id = ?1
                UNION ALL
                SELECT c.id FROM containers c JOIN tree t ON c.parent_container_id = t.id
             )
             SELECT EXISTS (
                SELECT 1 FROM locations l
                JOIN group_members m ON m.audio_id = l.audio_id AND m.embedded = 1
                WHERE l.container_id IN (SELECT id FROM tree)
                  AND NOT EXISTS (SELECT 1 FROM embeddings e
                                  WHERE e.audio_id = l.audio_id AND e.model_id = ?2)
                  AND NOT EXISTS (SELECT 1 FROM audio a JOIN decode_failures f
                                  ON f.size = a.size AND f.crc32 = a.crc32
                                  WHERE a.id = l.audio_id)
             )",
            params![id, model_id],
            |row| row.get(0),
        )?)
    }

    /// Bulk-load every vector of one model for the in-memory search matrix.
    pub fn load_embedding_matrix(&self, model_id: &str) -> Result<EmbeddingMatrix> {
        let count: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM embeddings WHERE model_id = ?1",
            params![model_id],
            |row| row.get(0),
        )?;
        let rows = usize::try_from(count).unwrap_or(0);
        let mut matrix = EmbeddingMatrix {
            dim: EMBEDDING_DIM,
            audio_ids: Vec::with_capacity(rows),
            window_idx: Vec::with_capacity(rows),
            start_secs: Vec::with_capacity(rows),
            data: Vec::with_capacity(rows * EMBEDDING_DIM),
        };
        let mut stmt = self.conn().prepare(
            "SELECT audio_id, window_idx, start_sec, vector FROM embeddings WHERE model_id = ?1",
        )?;
        let mut cursor = stmt.query(params![model_id])?;
        while let Some(row) = cursor.next()? {
            matrix.audio_ids.push(row.get(0)?);
            matrix.window_idx.push(row.get(1)?);
            matrix.start_secs.push(row.get(2)?);
            let blob = row.get_ref(3)?.as_blob().map_err(rusqlite::Error::from)?;
            decode_into(blob, &mut matrix.data)?;
        }
        Ok(matrix)
    }

    /// Delete every vector of a model (after a model swap). Returns the number of rows removed.
    pub fn delete_model_embeddings(&self, model_id: &str) -> Result<usize> {
        Ok(self.conn().execute(
            "DELETE FROM embeddings WHERE model_id = ?1",
            params![model_id],
        )?)
    }
}

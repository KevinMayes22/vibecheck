//! Search engine (PLAN section 4): brute-force max-sim over every stored window vector of the active model, held in
//! RAM as float16, returning one render-ready row per song / take group / single.
//!
//! # Scoring
//! * Query: a text query is embedded as typed (raw, the default) or wrapped in the opt-in caption template
//!   ([`encode_text_query`]); more-like-this uses the mean window vector of the row's representative audio
//!   ([`SearchIndex::more_like_this`]). Queries are L2-normalised ([`QueryVector`]); stored rows already are, so a
//!   dot product is the cosine.
//! * Audio score = **max** window cosine; **mean** window cosine breaks ties; the best window's `start_sec` is kept
//!   for seek-to-best.
//! * Row score: only group members flagged `embedded` rank. A song therefore ranks by its `Main` audio alone (its
//!   versions are never embedded); a take group by its best take, which the row reports and plays first; a single by
//!   its audio. Members are compared by (max, mean), then member order. Rows are ordered by (max, mean) descending,
//!   then group id. Audio that is in no group never ranks.
//! * **Vibe Match**: [`MatchScale`] min-max scales raw cosines over the returned rows (`s` in [0, 1], clamped; a
//!   single result or a flat set is 100 %). The same scale gives the per-window strip of the playing track
//!   ([`SearchIndex::window_scores`]).
//!
//! # Filters ([`Filters`])
//! Group level: pack, kind (All / Music / SFX, with the pack override applied). Member level (a take group is
//! represented by its best take that passes): duration range, roots ("folder"), online only (an audio is online when
//! any of its locations is in an online root), and tag text.
//!
//! **Tag text is a filter, not a score boost.** Every whitespace-separated term must occur (case-insensitive
//! substring) in the member's title, artist or album tag or in the row name. Reasons: CLAP cosines are uncalibrated
//! (their spread depends on model and query), so any additive boost would either swamp the semantic ranking or vanish,
//! and would distort the relative Vibe Match %; a user typing an artist or title wants those tracks, not a nudge.
//!
//! # Concurrency and updates
//! [`SearchIndex`] is plain data: searching takes `&self`, updates `&mut self` (wrap it in an `RwLock`). Searching
//! never does I/O: online state is passed in by the caller. Nothing is rebuilt during a scan.
//!
//! Catalog updates come in two halves so SQLite I/O never happens under the write lock: a `*_delta` method reads
//! from the store with `&self` (under a read lock), [`SearchIndex::apply_delta`] applies the result with
//! `&mut self` (no I/O). [`SearchIndex::set_vectors`] and [`SearchIndex::remove_audio`] do no I/O either. The
//! one-call helpers (`refresh_audio`, `refresh_groups`, `apply_gc`, `reload_catalog`) do both halves, for the CLI and
//! tests. Which store change needs which update:
//!
//! | Store change | Index update |
//! |---|---|
//! | a track committed (audio, location, embeddings, group) | `set_vectors(audio, windows)` + [`SearchIndex::audio_delta`]`([audio])` |
//! | a group upserted without new audio | [`SearchIndex::groups_delta`] |
//! | any [`GcReport`]: `remove_location`, `remove_container`, `remove_root`, `gc_orphans`, `prune_unseen(..).gc` | [`SearchIndex::gc_delta`], even for a report that deleted nothing (`touched_audio_ids` lost a location, so their roots / online state changed) |
//! | pack override set / cleared, `add_root` (absorbing a root re-homes its locations) | [`SearchIndex::reload_delta`] |
//! | re-embedding for another model, model swap | a new [`SearchIndex::load`] |
//!
//! Volume changes (online / offline, rebinding) need nothing: online state is passed in per search.
//!
//! **Ordering.** A delta must be read *after* its store commit and applied before any other update of the index:
//! every `&mut` method bumps a generation that the `*_delta` methods stamp into the delta, and
//! [`SearchIndex::apply_delta`] refuses a delta read at another generation ([`SearchError::StaleDelta`]). In the app,
//! run every update through one [`SharedIndex`] (store commit, then its updater: set vectors, read the delta, apply).

mod catalog;
mod matrix;
mod shared;
#[cfg(test)]
mod tests;

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::Arc;

use half::f16;
use half::slice::HalfFloatSliceExt;

use crate::audio::WindowConfig;
use crate::model::{ModelError, TextEncoder, apply_template};
use crate::store::{
    AudioId, EMBEDDING_DIM, EmbeddingMatrix, GcReport, GroupId, GroupType, RootId, Store,
    StoreError, TrackKind, WindowEmbedding,
};

pub use catalog::CatalogDelta;
use catalog::{AudioMeta, Catalog, DeltaKind, GroupMeta};
pub use matrix::MatrixBytes;
use matrix::{AudioScore, Matrix};
pub use shared::SharedIndex;

/// Errors from the search engine.
#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    /// The text query is empty after trimming.
    #[error("the query is empty")]
    EmptyQuery,
    /// A query or stored vector has the wrong length, non-finite values or zero length.
    #[error("invalid vector: {0}")]
    InvalidVector(String),
    /// The group does not exist (more-like-this).
    #[error("unknown group {0}")]
    UnknownGroup(i64),
    /// The group has no embedded audio with vectors (more-like-this).
    #[error("group {0} has no embedded audio to search with")]
    NoVectors(i64),
    /// A catalog delta was read against another state of the index than the one it is applied to (an update ran
    /// in between). Deltas must be read and applied under one serialized updater (see [`SharedIndex`]).
    #[error("stale catalog delta (read at generation {delta}, index is at {index})")]
    StaleDelta {
        /// Generation the delta was read at.
        delta: u64,
        /// Current generation of the index.
        index: u64,
    },
    /// A query embedded by one model was put to an index of another (VC-21: vectors of different models are never
    /// compared). Happens only in the instant of a model swap; search again.
    #[error("the query was embedded by {query} but the index holds {index}")]
    ModelMismatch {
        /// Model of the query.
        query: String,
        /// Model of the index.
        index: String,
    },
    /// Text encoding failed (e.g. the query is too long).
    #[error(transparent)]
    Model(#[from] ModelError),
    /// Loading from the store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Result alias for search operations.
pub type Result<T, E = SearchError> = std::result::Result<T, E>;

/// A unit-length query vector of [`EMBEDDING_DIM`] values. Cheap to clone; keep it with the results so the player
/// can ask for per-window scores of the playing track.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryVector(Arc<[f32]>);

impl QueryVector {
    /// Validates (length, finite, non-zero) and L2-normalises `values`.
    pub fn new(mut values: Vec<f32>) -> Result<Self> {
        if values.len() != EMBEDDING_DIM {
            return Err(SearchError::InvalidVector(format!(
                "{} values, expected {EMBEDDING_DIM}",
                values.len()
            )));
        }
        if values.iter().any(|v| !v.is_finite()) {
            return Err(SearchError::InvalidVector("non-finite value".into()));
        }
        let norm = values
            .iter()
            .map(|&v| f64::from(v) * f64::from(v))
            .sum::<f64>()
            .sqrt();
        if norm == 0.0 {
            return Err(SearchError::InvalidVector("zero vector".into()));
        }
        for v in &mut values {
            *v = (f64::from(*v) / norm) as f32;
        }
        Ok(Self(values.into()))
    }

    /// The normalised values.
    pub fn as_slice(&self) -> &[f32] {
        &self.0
    }
}

/// Embeds a text query. `template` is the caption template with `{query}` (e.g.
/// [`crate::model::DEFAULT_QUERY_TEMPLATE`]); `None` uses the query as typed, which is the app's default; the template is opt-in.
pub fn encode_text_query(
    encoder: &mut TextEncoder,
    query: &str,
    template: Option<&str>,
) -> Result<QueryVector> {
    let query = query.trim();
    if query.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    let text = match template {
        Some(t) => apply_template(t, query),
        None => query.to_owned(),
    };
    let emb = encoder.embed(&[&text])?;
    QueryVector::new(emb.row(0).to_vec())
}

/// Music / SFX toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KindFilter {
    /// Everything (default).
    #[default]
    All,
    /// Music only.
    Music,
    /// SFX only.
    Sfx,
}

impl KindFilter {
    fn accepts(self, kind: TrackKind) -> bool {
        match self {
            Self::All => true,
            Self::Music => kind == TrackKind::Music,
            Self::Sfx => kind == TrackKind::Sfx,
        }
    }
}

/// Result filters. The default accepts everything.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filters {
    /// Shortest accepted duration in seconds (audio with unknown duration fails a set bound).
    pub min_duration_sec: Option<f64>,
    /// Longest accepted duration in seconds.
    pub max_duration_sec: Option<f64>,
    /// Only audio with a location in one of these roots ("folder" filter); `None` = all roots.
    pub roots: Option<HashSet<RootId>>,
    /// Only these packs (exact names); `None` = all packs.
    pub packs: Option<HashSet<String>>,
    /// All / Music / SFX.
    pub kind: KindFilter,
    /// Only audio with a location in an online root.
    pub online_only: bool,
    /// Tag text filter: every whitespace-separated term must appear in title/artist/album or the row name.
    pub text: Option<String>,
}

/// One search call's parameters besides the query.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchOptions {
    /// Number of rows to return.
    pub top_k: usize,
    /// Filters.
    pub filters: Filters,
    /// Roots whose volume is currently online (decides each row's `online` flag and the online-only filter).
    pub online_roots: HashSet<RootId>,
    /// Groups never returned (more-like-this adds its own row).
    pub exclude_groups: Vec<GroupId>,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            top_k: 100,
            filters: Filters::default(),
            online_roots: HashSet::new(),
            exclude_groups: Vec::new(),
        }
    }
}

/// Min-max range of the raw cosines of a result set; maps a cosine to `s` in [0, 1].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchScale {
    /// Lowest row cosine in the set.
    pub min: f32,
    /// Highest row cosine in the set.
    pub max: f32,
}

impl MatchScale {
    /// Range below which the set counts as flat.
    const FLAT: f32 = 1e-6;

    /// The scale of a set of cosines, ignoring non-finite ones; `None` when there is none.
    pub fn from_cosines(cosines: impl IntoIterator<Item = f32>) -> Option<Self> {
        cosines
            .into_iter()
            .filter(|c| c.is_finite())
            .fold(None, |acc, c| {
                Some(match acc {
                    None => Self { min: c, max: c },
                    Some(s) => Self {
                        min: s.min.min(c),
                        max: s.max.max(c),
                    },
                })
            })
    }

    /// Whether the range is too small to scale by (one result, or all equal).
    pub fn is_flat(&self) -> bool {
        self.max - self.min <= Self::FLAT
    }

    /// `(cosine - min) / (max - min)` clamped to [0, 1]. For a flat set (one result, or all equal) anything at or
    /// above the top is 1 and anything below is 0.
    pub fn s(&self, cosine: f32) -> f32 {
        let range = self.max - self.min;
        if self.is_flat() {
            return if cosine >= self.max - Self::FLAT {
                1.0
            } else {
                0.0
            };
        }
        ((cosine - self.min) / range).clamp(0.0, 1.0)
    }

    /// Vibe Match percentage, `100 * s`.
    pub fn percent(&self, cosine: f32) -> f32 {
        self.s(cosine) * 100.0
    }
}

/// One member of a row (a song's Main and versions, or a take group's takes), in group order.
#[derive(Debug, Clone, PartialEq)]
pub struct RowMember {
    /// The audio.
    pub audio_id: AudioId,
    /// Display label (`Main`, `Intensity 2`, `Cut 30`, `A`, `01`, ...).
    pub label: String,
    /// Duration in seconds, when known.
    pub duration_sec: Option<f64>,
    /// Embedded and searchable (Main / takes / single), as opposed to a song version.
    pub embedded: bool,
    /// Has a location in an online root.
    pub online: bool,
    /// The member the row ranked by and plays first.
    pub is_best: bool,
    /// Its max window cosine for this query, if it has vectors and was considered.
    pub cosine: Option<f32>,
}

/// One result row, render-ready.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultRow {
    /// 1-based rank.
    pub rank: usize,
    /// The group.
    pub group_id: GroupId,
    /// Song / takes / single.
    pub group_type: GroupType,
    /// Song or sound name.
    pub name: String,
    /// Vendor pack.
    pub pack: String,
    /// Music / SFX after the pack override.
    pub kind: TrackKind,
    /// The audio the row ranked by and plays first (Main, best take, or the single).
    pub audio_id: AudioId,
    /// Its label.
    pub label: String,
    /// Its duration.
    pub duration_sec: Option<f64>,
    /// Its tags.
    pub title: Option<String>,
    /// Its tags.
    pub artist: Option<String>,
    /// Its tags.
    pub album: Option<String>,
    /// Its tagged BPM.
    pub bpm: Option<f64>,
    /// Raw max window cosine (tooltip).
    pub cosine: f32,
    /// Mean window cosine (tie-breaker).
    pub mean_cosine: f32,
    /// Vibe Match: relative % over the returned rows, 0..=100.
    pub match_percent: f32,
    /// Start of the best window, seconds (seek-to-best).
    pub best_start_sec: f32,
    /// The played audio has a location in an online root (otherwise shown greyed).
    pub online: bool,
    /// All members in group order (`members.len() - 1` = "+N versions" / takes).
    pub members: Vec<RowMember>,
}

/// Rows of one search.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResults {
    /// Ranked rows, best first.
    pub rows: Vec<ResultRow>,
    /// The scale of `rows` (`None` when there are none); pass it to [`SearchIndex::window_scores`].
    pub scale: Option<MatchScale>,
    /// The query, for [`SearchIndex::window_scores`].
    pub query: QueryVector,
}

/// Match of one stored window of the playing track (the splice strip).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowScore {
    /// Window start, seconds.
    pub start_sec: f32,
    /// Window length, seconds (the whole clip for a clip of up to 15 s, else the window length).
    pub len_sec: f32,
    /// Match in [0, 1] on the result set's [`MatchScale`], clamped.
    pub s: f32,
    /// Raw cosine.
    pub cosine: f32,
}

/// The in-memory index of one model: vectors plus the row catalog.
#[derive(Debug)]
pub struct SearchIndex {
    model_id: String,
    windows: WindowConfig,
    matrix: Matrix,
    catalog: Catalog,
    /// Bumped by every `&mut` method; stamped into deltas (see the module docs, Ordering).
    generation: u64,
}

/// The candidate a group ranks by.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    group: GroupId,
    audio: AudioId,
    score: AudioScore,
}

fn by_score(a: &AudioScore, b: &AudioScore) -> Ordering {
    b.max
        .total_cmp(&a.max)
        .then_with(|| b.mean.total_cmp(&a.mean))
}

impl SearchIndex {
    /// Loads every vector of `model_id` and the catalog. `windows` must be the windowing the vectors were made
    /// with (it only decides each window's `len_sec`).
    ///
    /// Vectors and catalog are read in one read transaction (one WAL snapshot). Stored windows holding a
    /// non-finite value are skipped (see [`SearchIndex::invalid_windows`]).
    pub fn load(store: &Store, model_id: &str, windows: WindowConfig) -> Result<Self> {
        let (matrix, catalog) = store.atomic(|s| {
            let matrix = Matrix::from_embedding_matrix(s.load_embedding_matrix(model_id)?);
            Ok((matrix, Catalog::load(s)?))
        })?;
        Ok(Self {
            model_id: model_id.to_owned(),
            windows,
            matrix,
            catalog,
            generation: 0,
        })
    }

    /// An index with no vectors and no catalog (the app starts with one while the real one loads in the background).
    pub fn empty(model_id: &str, windows: WindowConfig) -> Self {
        Self {
            model_id: model_id.to_owned(),
            windows,
            matrix: Matrix::from_embedding_matrix(EmbeddingMatrix {
                dim: EMBEDDING_DIM,
                ..EmbeddingMatrix::default()
            }),
            catalog: Catalog::default(),
            generation: 0,
        }
    }

    /// Update counter: every `&mut` method increments it.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn stamp(&self, kind: DeltaKind) -> CatalogDelta {
        CatalogDelta {
            kind,
            generation: self.generation,
        }
    }

    /// The model whose vectors this index holds.
    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    /// [`SearchError::ModelMismatch`] unless this index holds `query_model`'s vectors. Call it under the same read
    /// guard as the search, with the model of the encoder that embedded the query.
    pub fn ensure_model(&self, query_model: &str) -> Result<()> {
        if self.model_id == query_model {
            Ok(())
        } else {
            Err(SearchError::ModelMismatch {
                query: query_model.to_owned(),
                index: self.model_id.clone(),
            })
        }
    }

    /// Live window vectors.
    pub fn window_count(&self) -> usize {
        self.matrix.live_rows()
    }

    /// Audio with vectors.
    pub fn audio_count(&self) -> usize {
        self.matrix.audio_count()
    }

    /// Memory held by the vector matrix: live rows vs allocated capacity.
    pub fn matrix_bytes(&self) -> MatrixBytes {
        self.matrix.bytes()
    }

    /// Stored windows skipped at load because they held a non-finite value (a corrupt row; re-embedding the audio
    /// repairs it).
    pub fn invalid_windows(&self) -> usize {
        self.matrix.invalid_rows()
    }

    /// Threads used to score a query (default `min(available cores, 8)`: scoring is memory-bandwidth bound).
    pub fn set_search_threads(&mut self, threads: usize) {
        self.generation += 1;
        self.matrix.set_threads(threads);
    }

    // ---- updates ------------------------------------------------------------------------------------------------

    /// Replace the vectors of one audio (what the writer just stored for this model). Empty removes them.
    /// Vectors with the wrong length or a non-finite value are refused and nothing changes. No I/O.
    pub fn set_vectors(&mut self, audio: AudioId, windows: &[WindowEmbedding]) -> Result<()> {
        self.generation += 1;
        if let Some(bad) = windows.iter().find(|w| w.vector.len() != self.matrix.dim()) {
            return Err(SearchError::InvalidVector(format!(
                "{} values, expected {}",
                bad.vector.len(),
                self.matrix.dim()
            )));
        }
        if windows
            .iter()
            .any(|w| !w.start_sec.is_finite() || w.vector.iter().any(|v| !v.is_finite()))
        {
            return Err(SearchError::InvalidVector("non-finite value".into()));
        }
        let rows: Vec<(f32, &[f16])> = windows
            .iter()
            .map(|w| (w.start_sec, w.vector.as_slice()))
            .collect();
        self.matrix.set(audio, &rows);
        Ok(())
    }

    /// Reads the catalog facts (tags, duration, locations, group membership) of these audio and of every group they
    /// belong or belonged to. Audio no longer in the store is removed (with its vectors) when applied.
    pub fn audio_delta(&self, store: &Store, ids: &[AudioId]) -> Result<CatalogDelta> {
        Ok(self.stamp(self.catalog.read_delta(store, &[], ids, &[])?))
    }

    /// Reads these groups (e.g. demoted songs); a group that no longer exists is dropped when applied.
    pub fn groups_delta(&self, store: &Store, ids: &[GroupId]) -> Result<CatalogDelta> {
        Ok(self.stamp(self.catalog.read_delta(store, &[], &[], ids)?))
    }

    /// Reads what a store garbage collection changed: deleted audio go (vectors and facts), deleted groups go,
    /// demoted groups and groups that lost a member are re-read, and audio that lost a location but survived
    /// (`touched_audio_ids`) gets its roots re-read.
    pub fn gc_delta(&self, store: &Store, report: &GcReport) -> Result<CatalogDelta> {
        let mut groups = report.group_ids.clone();
        groups.extend(&report.demoted_group_ids);
        Ok(self.stamp(self.catalog.read_delta(
            store,
            &report.audio_ids,
            &report.touched_audio_ids,
            &groups,
        )?))
    }

    /// Reads the whole catalog (after a pack override change or a root being added/absorbed). Vectors are kept.
    pub fn reload_delta(&self, store: &Store) -> Result<CatalogDelta> {
        Ok(self.stamp(DeltaKind::Full(Catalog::load(store)?)))
    }

    /// Applies a delta read by one of the `*_delta` methods. No I/O. Refused with [`SearchError::StaleDelta`]
    /// (nothing changes) if the index was updated since the delta was read.
    pub fn apply_delta(&mut self, delta: CatalogDelta) -> Result<()> {
        if delta.generation != self.generation {
            return Err(SearchError::StaleDelta {
                delta: delta.generation,
                index: self.generation,
            });
        }
        self.generation += 1;
        match delta.kind {
            DeltaKind::Full(catalog) => self.catalog = catalog,
            DeltaKind::Partial {
                removed_audio,
                audio,
                facts,
                groups,
                found,
            } => {
                let gone =
                    self.catalog
                        .apply_partial(&removed_audio, &audio, facts, &groups, found);
                for id in gone {
                    self.matrix.remove(id);
                }
            }
        }
        Ok(())
    }

    /// [`SearchIndex::audio_delta`] + [`SearchIndex::apply_delta`].
    pub fn refresh_audio(&mut self, store: &Store, ids: &[AudioId]) -> Result<()> {
        let delta = self.audio_delta(store, ids)?;
        self.apply_delta(delta)
    }

    /// [`SearchIndex::groups_delta`] + [`SearchIndex::apply_delta`].
    pub fn refresh_groups(&mut self, store: &Store, ids: &[GroupId]) -> Result<()> {
        let delta = self.groups_delta(store, ids)?;
        self.apply_delta(delta)
    }

    /// [`SearchIndex::reload_delta`] + [`SearchIndex::apply_delta`].
    pub fn reload_catalog(&mut self, store: &Store) -> Result<()> {
        let delta = self.reload_delta(store)?;
        self.apply_delta(delta)
    }

    /// [`SearchIndex::gc_delta`] + [`SearchIndex::apply_delta`]. Needed after every call returning a
    /// [`GcReport`] (including `PruneReport::gc`), even one that deleted nothing: `touched_audio_ids` lost a
    /// location, so their roots changed.
    pub fn apply_gc(&mut self, store: &Store, report: &GcReport) -> Result<()> {
        let delta = self.gc_delta(store, report)?;
        self.apply_delta(delta)
    }

    /// Forget audio (vectors, facts and group membership; a group left empty is dropped). No I/O; after a store
    /// deletion prefer [`SearchIndex::gc_delta`], which also re-reads the affected groups.
    pub fn remove_audio(&mut self, ids: &[AudioId]) {
        self.generation += 1;
        for &id in ids {
            self.matrix.remove(id);
            self.catalog.remove_audio(id);
        }
    }

    // ---- queries ------------------------------------------------------------------------------------------------

    /// Ranks rows for `query`.
    pub fn search(&self, query: &QueryVector, opts: &SearchOptions) -> SearchResults {
        let scores = self.matrix.score_all(query.as_slice());
        let terms: Vec<String> = opts
            .filters
            .text
            .as_deref()
            .unwrap_or("")
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let mut candidates: Vec<Candidate> = self
            .catalog
            .groups
            .values()
            .filter(|g| !opts.exclude_groups.contains(&g.group.id))
            .filter(|g| self.group_passes(g, opts))
            .filter_map(|g| self.best_member(g, &scores, opts, &terms))
            .collect();
        let order =
            |a: &Candidate, b: &Candidate| by_score(&a.score, &b.score).then(a.group.cmp(&b.group));
        if opts.top_k == 0 {
            candidates.clear();
        } else if candidates.len() > opts.top_k {
            candidates.select_nth_unstable_by(opts.top_k - 1, order);
            candidates.truncate(opts.top_k);
        }
        candidates.sort_unstable_by(order);
        let scale = MatchScale::from_cosines(candidates.iter().map(|c| c.score.max));
        let rows = candidates
            .iter()
            .enumerate()
            .filter_map(|(i, c)| self.build_row(i + 1, c, &scores, scale, opts))
            .collect();
        SearchResults {
            rows,
            scale,
            query: query.clone(),
        }
    }

    /// More like this: the query is the mean window vector of `audio` (a member of `group`, e.g. the take being
    /// shown) or, if `None`, of the group's representative (a song's Main, else its first embedded member with
    /// vectors). The group itself is excluded from the results.
    pub fn more_like_this(
        &self,
        group: GroupId,
        audio: Option<AudioId>,
        opts: &SearchOptions,
    ) -> Result<SearchResults> {
        let query = self.more_like_this_query(group, audio)?;
        let mut opts = opts.clone();
        opts.exclude_groups.push(group);
        Ok(self.search(&query, &opts))
    }

    /// The more-like-this query vector (see [`SearchIndex::more_like_this`]).
    pub fn more_like_this_query(
        &self,
        group: GroupId,
        audio: Option<AudioId>,
    ) -> Result<QueryVector> {
        let meta = self
            .catalog
            .groups
            .get(&group)
            .ok_or(SearchError::UnknownGroup(group.0))?;
        let has_vectors = |a: AudioId| self.matrix.span(a).is_some();
        let members = &meta.group.members;
        let chosen = match audio {
            Some(a) => members
                .iter()
                .find(|m| m.audio_id == a && m.embedded && has_vectors(a))
                .map(|m| m.audio_id),
            None => meta
                .group
                .main_audio_id
                .filter(|&main| has_vectors(main))
                .or_else(|| {
                    members
                        .iter()
                        .find(|m| m.embedded && has_vectors(m.audio_id))
                        .map(|m| m.audio_id)
                }),
        };
        let span = chosen
            .and_then(|a| self.matrix.span(a))
            .ok_or(SearchError::NoVectors(group.0))?;
        let dim = self.matrix.dim();
        let mut mean = vec![0.0f32; dim];
        let mut row = vec![0.0f32; dim];
        for r in span.range() {
            self.matrix.row(r).convert_to_f32_slice(&mut row);
            for (m, v) in mean.iter_mut().zip(&row) {
                *m += v;
            }
        }
        QueryVector::new(mean)
    }

    /// Every stored window of `audio` (the playing track) scored against `query`, in window order, with `s` on the
    /// result set's `scale` (clamped to [0, 1]). `None` when the audio has no vectors (e.g. a song version). With no
    /// scale (empty result set) or a flat one (a single result, or all tied) the audio's own window range is used,
    /// so the strip still shows where in the track it matches best.
    pub fn window_scores(
        &self,
        audio: AudioId,
        query: &QueryVector,
        scale: Option<MatchScale>,
    ) -> Option<Vec<WindowScore>> {
        let span = self.matrix.span(audio)?;
        let mut cosines = vec![0.0f32; span.len];
        self.matrix
            .score_range(query.as_slice(), span.first, &mut cosines);
        let scale = scale
            .filter(|s| !s.is_flat())
            .or_else(|| MatchScale::from_cosines(cosines.iter().copied()))?;
        let duration = self.catalog.audio.get(&audio).and_then(|m| m.duration_sec);
        Some(
            cosines
                .iter()
                .enumerate()
                .map(|(i, &cosine)| {
                    let start_sec = self.matrix.start_sec(span.first + i);
                    WindowScore {
                        start_sec,
                        len_sec: self.window_len(span.len, start_sec, duration),
                        s: scale.s(cosine),
                        cosine,
                    }
                })
                .collect(),
        )
    }

    /// Length of a stored window (PLAN section 4 windowing): a clip of up to `whole_clip_max_secs` is one window of
    /// its own length; otherwise every window is `window_secs` (cut at the end if the duration says so).
    fn window_len(&self, windows: usize, start_sec: f32, duration: Option<f64>) -> f32 {
        let w = self.windows.window_secs;
        let len = match duration {
            Some(d) if windows == 1 && d <= self.windows.whole_clip_max_secs => d,
            Some(d) => w.min((d - f64::from(start_sec)).max(0.0)),
            None => w,
        };
        len as f32
    }

    // ---- ranking helpers ----------------------------------------------------------------------------------------

    fn group_passes(&self, g: &GroupMeta, opts: &SearchOptions) -> bool {
        let f = &opts.filters;
        f.kind.accepts(g.group.kind) && f.packs.as_ref().is_none_or(|p| p.contains(&g.group.pack))
    }

    fn audio_passes(
        &self,
        meta: &AudioMeta,
        group: &GroupMeta,
        opts: &SearchOptions,
        terms: &[String],
    ) -> bool {
        let f = &opts.filters;
        let in_range = |bound: Option<f64>, ok: fn(f64, f64) -> bool| {
            bound.is_none_or(|b| meta.duration_sec.is_some_and(|d| ok(d, b)))
        };
        in_range(f.min_duration_sec, |d, b| d >= b)
            && in_range(f.max_duration_sec, |d, b| d <= b)
            && f.roots
                .as_ref()
                .is_none_or(|roots| meta.roots.iter().any(|r| roots.contains(r)))
            && (!f.online_only || is_online(meta, &opts.online_roots))
            && terms
                .iter()
                .all(|t| meta.tag_text.contains(t.as_str()) || group.name_text.contains(t.as_str()))
    }

    /// The embedded member with vectors that passes the member filters and scores best.
    fn best_member(
        &self,
        g: &GroupMeta,
        scores: &[f32],
        opts: &SearchOptions,
        terms: &[String],
    ) -> Option<Candidate> {
        let mut best: Option<Candidate> = None;
        for member in g.group.members.iter().filter(|m| m.embedded) {
            let Some(span) = self.matrix.span(member.audio_id) else {
                continue;
            };
            let Some(meta) = self.catalog.audio.get(&member.audio_id) else {
                continue;
            };
            if !self.audio_passes(meta, g, opts, terms) {
                continue;
            }
            let Some(score) = Matrix::aggregate(scores, span) else {
                continue;
            };
            // Strictly better only, so ties keep the earlier member (group order).
            if best
                .as_ref()
                .is_none_or(|b| by_score(&score, &b.score) == Ordering::Less)
            {
                best = Some(Candidate {
                    group: g.group.id,
                    audio: member.audio_id,
                    score,
                });
            }
        }
        best
    }

    fn build_row(
        &self,
        rank: usize,
        c: &Candidate,
        scores: &[f32],
        scale: Option<MatchScale>,
        opts: &SearchOptions,
    ) -> Option<ResultRow> {
        let g = &self.catalog.groups.get(&c.group)?.group;
        let meta = self.catalog.audio.get(&c.audio)?;
        let span = self.matrix.span(c.audio)?;
        let label = g
            .members
            .iter()
            .find(|m| m.audio_id == c.audio)
            .map(|m| m.label.clone())
            .unwrap_or_default();
        let members = g
            .members
            .iter()
            .map(|m| {
                let audio = self.catalog.audio.get(&m.audio_id);
                RowMember {
                    audio_id: m.audio_id,
                    label: m.label.clone(),
                    duration_sec: audio.and_then(|a| a.duration_sec),
                    embedded: m.embedded,
                    online: audio.is_some_and(|a| is_online(a, &opts.online_roots)),
                    is_best: m.audio_id == c.audio,
                    cosine: m
                        .embedded
                        .then(|| self.matrix.span(m.audio_id))
                        .flatten()
                        .and_then(|s| Matrix::aggregate(scores, s))
                        .map(|s| s.max),
                }
            })
            .collect();
        Some(ResultRow {
            rank,
            group_id: g.id,
            group_type: g.group_type,
            name: g.name.clone(),
            pack: g.pack.clone(),
            kind: g.kind,
            audio_id: c.audio,
            label,
            duration_sec: meta.duration_sec,
            title: meta.title.clone(),
            artist: meta.artist.clone(),
            album: meta.album.clone(),
            bpm: meta.bpm,
            cosine: c.score.max,
            mean_cosine: c.score.mean,
            match_percent: scale.map_or(100.0, |s| s.percent(c.score.max)),
            best_start_sec: self.matrix.start_sec(span.first + c.score.best_window),
            online: is_online(meta, &opts.online_roots),
            members,
        })
    }
}

fn is_online(meta: &AudioMeta, online_roots: &HashSet<RootId>) -> bool {
    meta.roots.iter().any(|r| online_roots.contains(r))
}

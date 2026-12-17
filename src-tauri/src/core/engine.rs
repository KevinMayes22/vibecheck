//! Engine loading (text encoder + vector index, in the background) and the search commands.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use vc_core::audio::WindowConfig;
use vc_core::model::{DEFAULT_QUERY_TEMPLATE, ModelFiles, TextEncoder, list_devices};
use vc_core::models::CancelToken;
use vc_core::search::{Filters, QueryVector, SearchOptions, SearchResults, encode_text_query};
use vc_core::store::{AudioId, GroupId, RootId};

use super::{Core, RECENT_SEARCHES, RecentSearch, lock, read};
use crate::dto::{
    ActiveDeviceDto, AppError, DeviceInfoDto, EnginePhase, EngineStage, FiltersDto,
    MoreLikeThisRequestDto, SearchRequestDto, SearchResponseDto, WindowStripDto,
};
use crate::events::{AppEvent, ModelStatusChanged};

/// Rows returned when the request does not say.
const DEFAULT_TOP_K: u32 = 100;
/// Most rows one search returns.
const MAX_TOP_K: u32 = 1000;
/// A song version borrows the Main's splice strip only when it is within this many seconds of the Main's length.
const STRIP_LENGTH_TOLERANCE_SEC: f64 = 1.5;

impl Core {
    /// Startup: hash any model file that was placed by hand (so `Verifying` settles), load the engine, queue the
    /// startup re-scan, drop vectors no model uses any more, and resume a re-index or re-plan (VC-21).
    pub(crate) fn startup_engine(self: &Arc<Self>) {
        let id = self.active_model_id();
        match self
            .models
            .verify(&id, false, &CancelToken::new(), &mut |p| {
                self.emit_progress(p)
            }) {
            Ok(status) => self.emit(AppEvent::ModelStatus(ModelStatusChanged {
                status: status.into(),
            })),
            Err(e) => tracing::warn!(model = %id, error = %e, "startup verification failed"),
        }
        self.load_engine(true);
        self.auto_rescan();
        self.purge_stale_vectors();
        self.retry_model_cleanup();
        self.advance_update();
        self.emit_update();
    }

    /// Loads the text encoder and (when `reload_index` or none is loaded) the index, publishing the state as it goes.
    /// A model that is not fully `Ready` leaves the engine in `NoModel`. Blocking: call from a worker thread.
    pub(crate) fn load_engine(&self, reload_index: bool) {
        let _serial = lock(&self.load_lock);
        let started = Instant::now();
        let model_id = self.active_model_id();
        let dir = match self.models.ready_dir(&model_id) {
            Ok(Some(dir)) => dir,
            Ok(None) => {
                tracing::info!(model = %model_id, "model is not installed; search is disabled");
                lock(&self.engine).text = None;
                self.index_loaded.store(false, Ordering::SeqCst);
                self.set_engine_state(|s| {
                    s.phase = EnginePhase::NoModel;
                    s.stage = None;
                    s.message = None;
                    s.device = None;
                    s.indexed_audio = 0;
                    s.indexed_windows = 0;
                });
                return;
            }
            Err(e) => return self.fail_engine(&e.to_string()),
        };

        self.set_engine_state(|s| {
            s.phase = EnginePhase::Loading;
            s.stage = Some(EngineStage::TextEncoder);
            s.message = None;
        });
        let device = match self.load_text_encoder(&dir, &model_id) {
            Ok(device) => device,
            Err(e) => return self.fail_engine(&e.to_string()),
        };
        tracing::info!(
            device = %device.label,
            fallback = device.fallback_reason.as_deref().unwrap_or(""),
            ms = started.elapsed().as_millis() as u64,
            "text encoder loaded"
        );
        self.set_engine_state(|s| s.device = Some(device));

        if reload_index || !self.index_loaded.load(Ordering::SeqCst) {
            self.set_engine_state(|s| s.stage = Some(EngineStage::Index));
            let index_started = Instant::now();
            if let Err(e) = self.load_index() {
                return self.fail_engine(&e.to_string());
            }
            tracing::info!(
                ms = index_started.elapsed().as_millis() as u64,
                "search index loaded"
            );
        }

        let (audio, windows) = {
            let index = self.index.read();
            (index.audio_count(), index.window_count())
        };
        self.set_engine_state(|s| {
            s.phase = EnginePhase::Ready;
            s.stage = None;
            s.message = None;
            s.indexed_audio = u32::try_from(audio).unwrap_or(u32::MAX);
            s.indexed_windows = u32::try_from(windows).unwrap_or(u32::MAX);
        });
        self.warm_up();
        tracing::info!(
            total_ms = started.elapsed().as_millis() as u64,
            audio,
            windows,
            "search engine ready"
        );
    }

    fn fail_engine(&self, message: &str) {
        tracing::error!(error = message, "search engine failed to load");
        self.set_engine_state(|s| {
            s.phase = EnginePhase::Failed;
            s.stage = None;
            s.message = Some(message.to_owned());
        });
    }

    fn load_text_encoder(&self, dir: &Path, model_id: &str) -> Result<ActiveDeviceDto, AppError> {
        // Free the old session (and its GPU memory) before building the new one.
        lock(&self.engine).text = None;
        let encoder = self.build_text_encoder(dir)?;
        let device = ActiveDeviceDto::from(encoder.device());
        let mut engine = lock(&self.engine);
        engine.text = Some(encoder);
        model_id.clone_into(&mut engine.text_model);
        Ok(device)
    }

    /// Builds a text encoder from a model folder on the preferred device.
    pub(crate) fn build_text_encoder(&self, dir: &Path) -> Result<TextEncoder, AppError> {
        let files = ModelFiles::in_dir(dir);
        if !files.missing().is_empty() {
            return Err(AppError::NoModel);
        }
        files.check_preprocessor()?;
        let preference = lock(&self.settings).device.into();
        Ok(TextEncoder::load(
            &files.text,
            &files.tokenizer,
            preference,
        )?)
    }

    /// Reads the whole library into the shared index. The read (2-4 s for a big library, on its own connection)
    /// happens under the index's updater but not under its write lock, so searches keep using the old index, and a
    /// scan commit or root change lands either in the loaded snapshot or after it, never in between.
    pub(crate) fn load_index(&self) -> Result<(), AppError> {
        let side = self.side_store()?;
        self.index
            .reload(&side, &self.active_model_id(), WindowConfig::default())?;
        self.index_loaded.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// One query after loading: the cold first query takes ~180 ms (page-ins), the next ones ~40 ms.
    fn warm_up(&self) {
        let query = {
            let mut engine = lock(&self.engine);
            let Some(encoder) = engine.text.as_mut() else {
                return;
            };
            encode_text_query(encoder, "warm up", Some(DEFAULT_QUERY_TEMPLATE))
        };
        if let Ok(query) = query {
            let opts = SearchOptions {
                top_k: 1,
                ..SearchOptions::default()
            };
            let _ = self.index.read().search(&query, &opts);
        }
    }

    /// Reloads the text encoder on the new device in the background (the index stays).
    pub(crate) fn reload_encoder_async(self: &Arc<Self>) {
        let core = Arc::clone(self);
        super::spawn_named("vc-engine-reload", move || core.load_engine(false));
    }

    /// The device setting, the loaded encoder's device and the hardware ONNX Runtime sees.
    pub fn device_info(&self) -> DeviceInfoDto {
        DeviceInfoDto {
            preference: lock(&self.settings).device,
            active: lock(&self.engine_state).device.clone(),
            available: list_devices().unwrap_or_default(),
        }
    }

    // ---- search ---------------------------------------------------------------------------------------------------

    /// The error for "the engine cannot search right now", from the published state.
    fn not_ready(&self) -> AppError {
        let state = lock(&self.engine_state);
        match state.phase {
            EnginePhase::NoModel => AppError::NoModel,
            EnginePhase::Failed => AppError::EngineFailed {
                message: state.message.clone().unwrap_or_default(),
            },
            EnginePhase::Loading | EnginePhase::Ready => AppError::EngineLoading,
        }
    }

    /// Vibe search: embeds the query (as typed, or wrapped in the caption template when that setting is on), ranks, and keeps
    /// the query vector for `window_scores`. A newer search arriving while this one waits for the encoder or runs it
    /// supersedes it (`AppError::Superseded`).
    pub fn search(&self, req: &SearchRequestDto) -> Result<SearchResponseDto, AppError> {
        let query = req.query.trim();
        if query.is_empty() {
            return Err(AppError::EmptyQuery);
        }
        let seq = self.search_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let template = {
            let settings = lock(&self.settings);
            settings
                .caption_template
                .then(|| settings.query_template.clone())
        };
        let (vector, model) = {
            let mut guard = lock(&self.engine);
            if self.search_seq.load(Ordering::SeqCst) != seq {
                return Err(AppError::Superseded);
            }
            let engine = &mut *guard;
            let Some(encoder) = engine.text.as_mut() else {
                drop(guard);
                return Err(self.not_ready());
            };
            (
                encode_text_query(encoder, query, template.as_deref())?,
                engine.text_model.clone(),
            )
        };
        if self.search_seq.load(Ordering::SeqCst) != seq {
            return Err(AppError::Superseded);
        }
        self.search_model_vector(
            &model,
            &vector,
            &req.filters,
            req.tag_text.as_deref(),
            req.top_k,
        )
    }

    /// Ranks with a query embedded by the active model's text encoder (tests).
    #[cfg(test)]
    pub(crate) fn search_vector(
        &self,
        vector: &QueryVector,
        filters: &FiltersDto,
        tag_text: Option<&str>,
        top_k: Option<u32>,
    ) -> Result<SearchResponseDto, AppError> {
        self.search_model_vector(&self.active_model_id(), vector, filters, tag_text, top_k)
    }

    /// Ranks with a query embedded by `model`'s text encoder. Refused (`EngineLoading`) when the index holds another
    /// model's vectors (only in the instant of a model swap): queries are never ranked across models.
    pub(crate) fn search_model_vector(
        &self,
        model: &str,
        vector: &QueryVector,
        filters: &FiltersDto,
        tag_text: Option<&str>,
        top_k: Option<u32>,
    ) -> Result<SearchResponseDto, AppError> {
        let opts = self.search_options(filters, tag_text, top_k)?;
        if !self.index_loaded.load(Ordering::SeqCst) {
            return Err(self.not_ready());
        }
        let results = {
            let index = self.index.read();
            index.ensure_model(model)?;
            index.search(vector, &opts)
        };
        Ok(self.finish_results(model, results))
    }

    /// More like this: the row's own embedding is the query. Needs the index, not the text encoder.
    pub fn more_like_this(
        &self,
        req: &MoreLikeThisRequestDto,
    ) -> Result<SearchResponseDto, AppError> {
        let opts = self.search_options(&req.filters, req.tag_text.as_deref(), req.top_k)?;
        if !self.index_loaded.load(Ordering::SeqCst) {
            return Err(self.not_ready());
        }
        let (model, results) = {
            let index = self.index.read();
            let results =
                index.more_like_this(GroupId(req.group_id), req.audio_id.map(AudioId), &opts)?;
            (index.model_id().to_owned(), results)
        };
        Ok(self.finish_results(&model, results))
    }

    /// The splice strip of the playing track: every stored window of `audio_id` scored against the query of
    /// `search_id`, plus where the best one starts. A song version has no windows of its own: with `main_audio_id`
    /// (the row's own audio) it borrows the Main's strip (`borrowed_from_main`) when it is about as long as the Main
    /// (within [`STRIP_LENGTH_TOLERANCE_SEC`]; an unknown length counts as fitting). `None` = show a plain scrubber.
    pub fn window_scores(
        &self,
        search_id: u32,
        audio_id: i64,
        main_audio_id: Option<i64>,
    ) -> Result<Option<WindowStripDto>, AppError> {
        let (query, scale, model) = {
            let recent = lock(&self.recent);
            let found = recent
                .iter()
                .find(|r| r.id == search_id)
                .ok_or(AppError::StaleSearch)?;
            (found.query.clone(), found.scale, found.model.clone())
        };
        if !self.index_loaded.load(Ordering::SeqCst) {
            return Err(self.not_ready());
        }
        let scores = |id: i64| -> Result<Option<Vec<_>>, AppError> {
            let index = self.index.read();
            // A search made before a model swap cannot be scored against the new model's vectors.
            if index.ensure_model(&model).is_err() {
                return Err(AppError::StaleSearch);
            }
            Ok(index
                .window_scores(AudioId(id), &query, scale)
                .map(|scores| scores.into_iter().map(Into::into).collect::<Vec<_>>()))
        };
        if let Some(own) = scores(audio_id)? {
            return Ok(Some(WindowStripDto::new(own, false)));
        }
        let Some(main) = main_audio_id.filter(|&m| m != audio_id) else {
            return Ok(None);
        };
        if !self.similar_length(audio_id, main)? {
            return Ok(None);
        }
        Ok(scores(main)?.map(|windows| WindowStripDto::new(windows, true)))
    }

    /// Whether two audios are within [`STRIP_LENGTH_TOLERANCE_SEC`] of each other (true if either length is unknown).
    fn similar_length(&self, a: i64, b: i64) -> Result<bool, AppError> {
        let store = lock(&self.store);
        let duration = |id: i64| -> Result<Option<f64>, AppError> {
            Ok(store
                .get_audio(AudioId(id))?
                .and_then(|audio| audio.spec.duration_sec))
        };
        Ok(match (duration(a)?, duration(b)?) {
            (Some(a), Some(b)) => (a - b).abs() <= STRIP_LENGTH_TOLERANCE_SEC,
            _ => true,
        })
    }

    fn search_options(
        &self,
        filters: &FiltersDto,
        tag_text: Option<&str>,
        top_k: Option<u32>,
    ) -> Result<SearchOptions, AppError> {
        let online_roots = self.available_root_ids();
        let text = tag_text
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned);
        Ok(SearchOptions {
            top_k: top_k.unwrap_or(DEFAULT_TOP_K).clamp(1, MAX_TOP_K) as usize,
            filters: Filters {
                min_duration_sec: filters.min_duration_sec,
                max_duration_sec: filters.max_duration_sec,
                roots: filters
                    .root_ids
                    .as_ref()
                    .filter(|v| !v.is_empty())
                    .map(|v| v.iter().map(|&id| RootId(id)).collect::<HashSet<_>>()),
                packs: filters
                    .packs
                    .as_ref()
                    .filter(|v| !v.is_empty())
                    .map(|v| v.iter().cloned().collect::<HashSet<_>>()),
                kind: filters.kind.into(),
                online_only: filters.online_only,
                text,
            },
            online_roots,
            exclude_groups: Vec::new(),
        })
    }

    /// The drive name of every audio in `results` that is not online (one query for all of them, so the UI never
    /// asks per row): the label of the first root that holds a location of it.
    fn drive_labels(&self, results: &SearchResults) -> HashMap<i64, String> {
        let offline: Vec<AudioId> = results
            .rows
            .iter()
            .flat_map(|r| {
                std::iter::once((r.audio_id, r.online))
                    .chain(r.members.iter().map(|m| (m.audio_id, m.online)))
            })
            .filter(|(_, online)| !online)
            .map(|(id, _)| id)
            .collect();
        if offline.is_empty() {
            return HashMap::new();
        }
        let facts = match lock(&self.store).audio_facts(&offline) {
            Ok(facts) => facts,
            Err(e) => {
                tracing::warn!(error = %e, "cannot look up the drives of offline results");
                return HashMap::new();
            }
        };
        let cache = read(&self.roots);
        let label_of = |root: &RootId| {
            cache
                .statuses
                .iter()
                .find(|s| s.root.id == *root)
                .map(|s| s.volume_label.clone())
        };
        facts
            .iter()
            .filter_map(|f| {
                f.roots
                    .iter()
                    .find_map(label_of)
                    .map(|label| (f.id.0, label))
            })
            .collect()
    }

    /// Turns engine results into the response and remembers query, scale and the query's model for
    /// `window_scores`.
    fn finish_results(&self, model: &str, results: SearchResults) -> SearchResponseDto {
        let drives = self.drive_labels(&results);
        let starred: HashSet<i64> = lock(&self.store)
            .list_starred()
            .map(|list| list.into_iter().map(|(g, _)| g.0).collect())
            .unwrap_or_default();
        let id = self.next_search_id.fetch_add(1, Ordering::SeqCst);
        {
            let mut recent = lock(&self.recent);
            recent.push_back(RecentSearch {
                id,
                model: model.to_owned(),
                query: results.query.clone(),
                scale: results.scale,
            });
            while recent.len() > RECENT_SEARCHES {
                recent.pop_front();
            }
        }
        SearchResponseDto::new(id, results, &|group| starred.contains(&group), &|audio| {
            drives.get(&audio).cloned()
        })
    }
}

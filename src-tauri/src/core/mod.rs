//! The app's engine state and everything the commands do, free of Tauri types so it can be tested.
//!
//! [`Core`] owns the library [`Store`], the in-memory [`SearchIndex`] (behind an `RwLock`, loaded in the background),
//! the text encoder, the volume watcher, the model manager and the extract cache. Commands (see `commands.rs`) are
//! thin async wrappers that call a `Core` method on a blocking thread.
//!
//! # Locks
//! `store` (main connection) is taken before the index updater (see `vc_core::search::SharedIndex`); every index
//! update goes through the `SharedIndex` methods, which serialize themselves. Anything that
//! can block for long (network shares, model loading, index loading, hashing) uses its own side connection
//! ([`Core::side_store`]) or no store at all, so a slow share cannot stall the commands.

mod dragout;
mod engine;
mod library;
mod models;
mod playback;
mod rescan;
mod scan;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use vc_core::archive::ExtractCache;
use vc_core::audio::WindowConfig;
use vc_core::model::TextEncoder;
use vc_core::models::{CancelToken, ModelManager, TokenStore};
use vc_core::scan::{ClapAudioEmbedder, ScanQueue};
use vc_core::search::{MatchScale, QueryVector, SearchIndex, SharedIndex};
use vc_core::store::{RootId, Store};
use vc_core::volumes::{RootState, RootStatus, RootWatcher, VolumeProvider};

use crate::dto::{AppError, EnginePhase, EngineStateDto};
use crate::events::{AppEvent, EngineStateChanged};
use crate::host::Host;
use crate::paths::AppPaths;
use crate::settings::Settings;

/// How many recent result sets keep their query vector and scale for `window_scores`.
const RECENT_SEARCHES: usize = 8;

/// Poison-tolerant `Mutex::lock`: a panic in one command must not take every later command down with it.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn read<T>(m: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    m.read().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn write<T>(m: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    m.write().unwrap_or_else(PoisonError::into_inner)
}

/// Seconds since the Unix epoch.
pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// What [`Core::new`] needs from the environment.
pub struct CoreConfig {
    /// Data locations.
    pub paths: AppPaths,
    /// Events, asset scope, Explorer.
    pub host: Arc<dyn Host>,
    /// Where the Hugging Face token lives (Credential Manager in the app).
    pub token: Arc<dyn TokenStore>,
    /// The machine's drives.
    pub volumes: Arc<dyn VolumeProvider>,
}

/// The text encoder and where it runs.
#[derive(Default)]
pub(crate) struct Engine {
    pub(crate) text: Option<TextEncoder>,
}

/// Query vector and scale of a finished search, kept for `window_scores`.
pub(crate) struct RecentSearch {
    pub(crate) id: u32,
    pub(crate) query: QueryVector,
    pub(crate) scale: Option<MatchScale>,
}

/// Cached state of every root (refreshed at startup, on watcher events and after root changes).
#[derive(Default)]
pub(crate) struct RootsCache {
    pub(crate) loaded: bool,
    pub(crate) statuses: Vec<RootStatus>,
}

impl RootsCache {
    /// The roots whose files can be read now (online, or readable on an unconfirmed look-alike drive).
    pub(crate) fn available_ids(&self) -> HashSet<RootId> {
        self.statuses
            .iter()
            .filter(|s| available_path(&s.state).is_some())
            .map(|s| s.root.id)
            .collect()
    }
}

/// The folder to read a root from, if it can be read.
pub(crate) fn available_path(state: &RootState) -> Option<&PathBuf> {
    match state {
        RootState::Online { path } | RootState::Unconfirmed { path, .. } => Some(path),
        RootState::Offline | RootState::Missing { .. } | RootState::Unreadable { .. } => None,
    }
}

/// The app's engine. See the module docs.
pub struct Core {
    pub(crate) paths: AppPaths,
    pub(crate) host: Arc<dyn Host>,
    pub(crate) settings: Mutex<Settings>,
    /// Lock order: `store`, then the index updater (inside [`SharedIndex`]). Never call an index update method
    /// while holding a guard from `index.read()`.
    pub(crate) store: Mutex<Store>,
    pub(crate) models: ModelManager,
    /// Manifest id of the model the app searches with.
    pub(crate) model_id: String,
    pub(crate) token: Arc<dyn TokenStore>,
    pub(crate) volumes: Arc<dyn VolumeProvider>,
    /// The one extract cache of the process (`extracted\`, never a user-chosen folder).
    pub(crate) extract: Arc<ExtractCache>,
    pub(crate) engine: Mutex<Engine>,
    pub(crate) engine_state: Mutex<EngineStateDto>,
    /// The search index: empty until [`Core::load_index`] has run (`index_loaded`), shared with the scan queue.
    pub(crate) index: Arc<SharedIndex>,
    /// Whether `index` holds the library (searches before that report `EngineLoading`).
    pub(crate) index_loaded: AtomicBool,
    /// The audio encoder of scans, loaded when the first scan is requested (never at startup); shared with the
    /// queue's embedder. Dropped when the device changes.
    pub(crate) audio: Arc<Mutex<Option<ClapAudioEmbedder>>>,
    /// The scan queue (one worker thread; see `scan.rs`). Set once by [`Core::new`].
    pub(crate) scan: OnceLock<ScanQueue>,
    /// Serialises engine loads (startup, after a download, after a device change).
    pub(crate) load_lock: Mutex<()>,
    pub(crate) roots: RwLock<RootsCache>,
    /// Roots already allowed in the asset scope, so the host is told once.
    pub(crate) allowed_dirs: Mutex<HashSet<PathBuf>>,
    /// Cancel tokens of running model operations, by model id.
    pub(crate) ops: Mutex<HashMap<String, CancelToken>>,
    /// Latest search request number, for superseding.
    pub(crate) search_seq: AtomicU64,
    pub(crate) next_search_id: AtomicU32,
    pub(crate) recent: Mutex<VecDeque<RecentSearch>>,
    pub(crate) watcher: Mutex<Option<RootWatcher>>,
    /// The extract-cache file the player is reading; pinned so no eviction pass deletes it under the `<audio>`.
    pub(crate) playing_pin: Mutex<Option<PathBuf>>,
    /// Number of the latest play request; a `prepare_audio` that finishes after a newer one started must not take
    /// over the playing pin.
    pub(crate) play_seq: AtomicU64,
    /// Cancel tokens of the `prepare_audio` calls in flight, by request id (`cancel_prepare`).
    pub(crate) prepares: Mutex<HashMap<String, CancelToken>>,
    /// The file `start_drag_out` will hand to the OS, prepared by `drag_out_prepare` (audio id, path).
    pub(crate) drag_ready: Mutex<Option<(i64, PathBuf)>>,
    /// Debounce of the automatic re-scans (startup, drive reconnect).
    pub(crate) rescan: Mutex<rescan::RescanGate>,
    /// Roots being removed or merged into another: no scan of them may be queued meanwhile.
    pub(crate) removing: Mutex<HashSet<RootId>>,
    /// Whether queueing a scan loads the audio encoder first (so a missing model is a typed error). Tests that scan
    /// empty folders without the model turn it off.
    pub(crate) preload_encoder: AtomicBool,
}

impl Core {
    /// Opens the database, the extract cache and the model manager. Does not touch the network, load a model or
    /// start threads: see [`Core::start`].
    pub fn new(cfg: CoreConfig) -> Result<Arc<Self>, AppError> {
        cfg.paths
            .create_all()
            .map_err(|e| AppError::other(format!("cannot create the data folders: {e}")))?;
        let settings = Settings::load(&cfg.paths.settings());
        let store = Store::open(&cfg.paths.database())?;
        let models = ModelManager::new(cfg.paths.models())?;
        let model_id = models.manifest().default_model.clone();
        // One cache per process; its own folder, so opening it may wipe `tmp` and eviction may delete files in it.
        let extract = Arc::new(
            ExtractCache::open(cfg.paths.extracted(), settings.cache_limit_bytes())
                .map_err(|e| AppError::other(format!("cannot open the extract cache: {e}")))?,
        );
        let initial = initial_engine_state(&models, &model_id);
        let audio = Arc::new(Mutex::new(None));
        let index = Arc::new(SharedIndex::new(SearchIndex::empty(
            &model_id,
            WindowConfig::default(),
        )));
        let core = Arc::new(Self {
            paths: cfg.paths,
            host: cfg.host,
            settings: Mutex::new(settings),
            store: Mutex::new(store),
            models,
            model_id,
            token: cfg.token,
            volumes: cfg.volumes,
            extract,
            engine: Mutex::new(Engine::default()),
            engine_state: Mutex::new(initial),
            index,
            index_loaded: AtomicBool::new(false),
            audio,
            scan: OnceLock::new(),
            load_lock: Mutex::new(()),
            roots: RwLock::new(RootsCache::default()),
            allowed_dirs: Mutex::new(HashSet::new()),
            ops: Mutex::new(HashMap::new()),
            search_seq: AtomicU64::new(0),
            next_search_id: AtomicU32::new(1),
            recent: Mutex::new(VecDeque::new()),
            watcher: Mutex::new(None),
            playing_pin: Mutex::new(None),
            play_seq: AtomicU64::new(0),
            prepares: Mutex::new(HashMap::new()),
            drag_ready: Mutex::new(None),
            rescan: Mutex::new(rescan::RescanGate::default()),
            removing: Mutex::new(HashSet::new()),
            preload_encoder: AtomicBool::new(true),
        });
        core.start_scan_queue();
        Ok(core)
    }

    /// Starts the background work: the asset scope for the extract cache, the roots and the volume watcher (VC-07
    /// startup flow), and the model check + engine load. Returns immediately.
    pub fn start(self: &Arc<Self>) {
        self.host.allow_asset_dir(&self.paths.extracted());
        let core = Arc::clone(self);
        spawn_named("vc-startup-roots", move || core.startup_roots());
        let core = Arc::clone(self);
        spawn_named("vc-dragout-prune", move || {
            core.prune_dragout(None);
        });
        let core = Arc::clone(self);
        spawn_named("vc-startup-engine", move || core.startup_engine());
    }

    /// Opens another connection to the library for work that may take long (a loaded index, a blocked share), so
    /// the main connection stays free.
    pub(crate) fn side_store(&self) -> Result<Store, AppError> {
        Ok(Store::open(&self.paths.database())?)
    }

    pub(crate) fn emit(&self, event: AppEvent) {
        self.host.emit(event);
    }

    /// Updates the engine state and tells the UI.
    pub(crate) fn set_engine_state(&self, f: impl FnOnce(&mut EngineStateDto)) {
        let state = {
            let mut state = lock(&self.engine_state);
            f(&mut state);
            state.clone()
        };
        self.emit(AppEvent::EngineState(EngineStateChanged { state }));
    }

    /// The current engine state.
    pub fn engine_state(&self) -> EngineStateDto {
        lock(&self.engine_state).clone()
    }

    /// The current settings.
    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }
}

fn initial_engine_state(models: &ModelManager, model_id: &str) -> EngineStateDto {
    use vc_core::models::FileState;
    let verifiable = models
        .status(model_id)
        .is_ok_and(|s| matches!(s.state, FileState::Ready | FileState::Verifying));
    EngineStateDto {
        phase: if verifiable {
            EnginePhase::Loading
        } else {
            EnginePhase::NoModel
        },
        stage: verifiable.then_some(crate::dto::EngineStage::Verifying),
        message: None,
        model_id: model_id.to_owned(),
        device: None,
        indexed_audio: 0,
        indexed_windows: 0,
    }
}

/// `std::thread::spawn` with a name; a failure to spawn is logged (the feature then simply does not start).
pub(crate) fn spawn_named(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.to_owned()).spawn(f) {
        tracing::error!(thread = name, error = %e, "cannot start thread");
    }
}

//! Command-handler tests: the core against a temp data folder, fake drives and a recording host.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use tempfile::TempDir;
use vc_core::models::MemoryTokenStore;
use vc_core::search::QueryVector;
use vc_core::store::{
    AudioSpec, ContainerSource, EMBEDDING_DIM, GroupMemberSpec, GroupSpec, GroupType,
    LocationSource, RootId, TrackKind, WindowEmbedding,
};
use vc_core::volumes::{FakeVolumes, RootEvent};

use super::*;
use crate::dto::{
    EnginePhase, FileStateDto, FiltersDto, KindFilterDto, MoreLikeThisRequestDto,
    PreparedSourceDto, RootAddDto, RootStateDto, SearchRequestDto, SerialMatchDto, TrackKindDto,
    path_string,
};
use crate::events::{LibraryChange, PrepareStage};
use crate::host::testing::TestHost;
use crate::paths::AppPaths;
use crate::settings::DeviceSetting;

struct Env {
    tmp: TempDir,
    core: Arc<Core>,
    host: Arc<TestHost>,
    volumes: Arc<FakeVolumes>,
    key: String,
    /// Real folder the fake drive is mounted at.
    mount: PathBuf,
}

fn core_in(tmp: &Path, host: &Arc<TestHost>, volumes: &Arc<FakeVolumes>) -> Arc<Core> {
    core_with(tmp, host, volumes, None)
}

fn core_with(
    tmp: &Path,
    host: &Arc<TestHost>,
    volumes: &Arc<FakeVolumes>,
    manifest: Option<vc_core::models::Manifest>,
) -> Arc<Core> {
    Core::new(CoreConfig {
        paths: AppPaths::under(tmp),
        host: host.clone(),
        token: Arc::new(MemoryTokenStore::default()),
        volumes: volumes.clone(),
        manifest,
    })
    .unwrap()
}

/// A core with one connected drive "Samples" mounted at a real folder that holds an empty `Music` folder.
fn env() -> Env {
    env_with(None, |_| {})
}

/// [`env`] with another manifest, and `prepare` run on the library before the core opens it.
fn env_with(
    manifest: Option<vc_core::models::Manifest>,
    prepare: impl FnOnce(&vc_core::store::Store),
) -> Env {
    let tmp = tempfile::tempdir().unwrap();
    {
        let paths = AppPaths::under(tmp.path());
        paths.create_all().unwrap();
        prepare(&vc_core::store::Store::open(&paths.database()).unwrap());
    }
    let host = Arc::new(TestHost::default());
    let volumes = Arc::new(FakeVolumes::new());
    let mount = tmp.path().join("drive");
    fs::create_dir_all(mount.join("Music")).unwrap();
    let key = volumes.add_local(
        "11111111-2222-3333-4444-555555555555",
        "AAAA-BBBB",
        "Samples",
    );
    volumes.plug(&key, &[&path_string(&mount)]);
    volumes.mkdir(&key, "Music");
    let core = core_with(tmp.path(), &host, &volumes, manifest);
    Env {
        tmp,
        core,
        host,
        volumes,
        key,
        mount,
    }
}

impl Env {
    fn music(&self) -> String {
        path_string(&self.mount.join("Music"))
    }

    fn add_root(&self) -> i64 {
        match self
            .core
            .root_add(&self.music(), SerialMatchDto::Propose)
            .unwrap()
        {
            RootAddDto::Added { root_id, .. } => root_id,
            other => panic!("not added: {other:?}"),
        }
    }

    /// Writes `Music/<rel>` and records it as a single with one embedded window of `unit(axis)`.
    /// Returns `(audio_id, group_id)`.
    fn loose_track(&self, root: i64, rel: &str, content: &[u8], axis: usize) -> (i64, i64) {
        let path = self.mount.join("Music").join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        self.record(
            root,
            content,
            LocationSource::Loose {
                rel_path: rel.to_owned(),
            },
            rel,
            axis,
        )
    }

    fn record(
        &self,
        root: i64,
        content: &[u8],
        source: LocationSource,
        name: &str,
        axis: usize,
    ) -> (i64, i64) {
        let store = lock(&self.core.store);
        let generation = store.begin_generation().unwrap();
        let size = i64::try_from(content.len()).unwrap();
        let (audio, _) = store
            .record_track(
                &AudioSpec {
                    size,
                    crc32: crc32fast::hash(content),
                    duration_sec: Some(12.0),
                    title: Some(format!("Title of {name}")),
                    ..AudioSpec::default()
                },
                RootId(root),
                &source,
                size,
                1,
                generation,
            )
            .unwrap();
        let group = store
            .upsert_group(&GroupSpec {
                group_type: GroupType::Single,
                pack: "Pack One".into(),
                name: name.to_owned(),
                kind: TrackKind::Music,
                main_audio_id: None,
                members: vec![GroupMemberSpec {
                    audio_id: audio,
                    label: String::new(),
                    sort: 0,
                    embedded: true,
                }],
                source: None,
            })
            .unwrap();
        store
            .replace_embeddings(
                audio,
                &self.core.active_model_id(),
                &[WindowEmbedding::from_f32(0.0, &unit(axis))],
            )
            .unwrap();
        (audio.0, group.0)
    }

    /// Loads the index from the store, as the background load would.
    fn load_index(&self) {
        self.core.load_index().unwrap();
    }
}

mod update;

fn unit(axis: usize) -> Vec<f32> {
    let mut v = vec![0.0; EMBEDDING_DIM];
    v[axis] = 1.0;
    v
}

fn query(axis: usize) -> QueryVector {
    QueryVector::new(unit(axis)).unwrap()
}

fn request(text: &str) -> SearchRequestDto {
    SearchRequestDto {
        query: text.to_owned(),
        ..SearchRequestDto::default()
    }
}

fn library_changes(host: &TestHost) -> Vec<LibraryChange> {
    host.events()
        .into_iter()
        .filter_map(|e| match e {
            AppEvent::LibraryChanged(c) => Some(c.reason),
            _ => None,
        })
        .collect()
}

// ---- startup, models, settings --------------------------------------------------------------------------------

#[test]
fn starts_with_no_model_and_reports_missing() {
    let e = env();
    let overview = e.core.models_overview().unwrap();
    assert_eq!(overview.default_model_id, "xenova-clap-htsat-unfused");
    assert!(!overview.token_set);
    assert_eq!(overview.models.len(), 1);
    let status = &overview.models[0];
    assert_eq!(status.state, FileStateDto::Missing);
    assert!(status.bytes_to_download > 0);
    assert!(
        status
            .files
            .iter()
            .all(|f| f.state == FileStateDto::Missing)
    );
    assert_eq!(e.core.engine_state().phase, EnginePhase::NoModel);

    // The startup pass (verify what is on disk, load what is ready) leaves it that way without touching the network.
    e.core.startup_engine();
    assert_eq!(e.core.engine_state().phase, EnginePhase::NoModel);
    assert!(matches!(
        e.core.search(&request("rainy day in a graveyard")),
        Err(AppError::NoModel)
    ));
    assert!(matches!(
        e.core.search(&request("  ")),
        Err(AppError::EmptyQuery)
    ));
    assert!(matches!(
        e.core.more_like_this(&MoreLikeThisRequestDto::default()),
        Err(AppError::NoModel)
    ));
    assert!(matches!(
        e.core.model_status("no-such-model"),
        Err(AppError::NotFound { .. })
    ));
}

#[test]
fn creates_its_data_folders_and_the_extract_cache_is_the_default_one() {
    let e = env();
    let paths = AppPaths::under(e.tmp.path());
    for dir in [
        paths.models(),
        paths.logs(),
        paths.extracted(),
        paths.spool(),
    ] {
        assert!(dir.is_dir(), "{}", dir.display());
    }
    assert!(paths.database().is_file());
    assert_eq!(e.core.extract.dir(), paths.extracted());
}

#[test]
fn token_is_stored_validated_and_never_returned() {
    let e = env();
    e.core.token_set("hf_secret_token_value").unwrap();
    assert!(e.core.models_overview().unwrap().token_set);
    let err = e.core.token_set("has a space").unwrap_err();
    assert!(!format!("{err:?}").contains("has a space"));
    e.core.token_clear().unwrap();
    assert!(!e.core.models_overview().unwrap().token_set);
}

#[test]
fn model_cancel_with_nothing_running_is_a_no_op() {
    let e = env();
    e.core.model_cancel("xenova-clap-htsat-unfused");
    assert!(lock(&e.core.ops).is_empty());
}

#[test]
fn settings_persist_clamp_and_drive_the_cache_limit() {
    let e = env();
    assert_eq!(e.core.settings(), Settings::default());
    let saved = e
        .core
        .settings_set(Settings {
            device: DeviceSetting::Cpu,
            caption_template: true,
            query_template: "Music like {query}".to_owned(),
            auto_rescan: false,
            extract_cache_limit_mb: 1,
        })
        .unwrap();
    assert_eq!(saved.extract_cache_limit_mb, crate::settings::MIN_CACHE_MB);
    assert_eq!(e.core.extract.limit(), saved.cache_limit_bytes());
    assert_eq!(e.core.device_info().preference, DeviceSetting::Cpu);

    let again = core_in(e.tmp.path(), &e.host, &e.volumes);
    assert_eq!(again.settings(), saved);
}

#[test]
fn open_logs_folder_asks_the_host() {
    let e = env();
    e.core.open_logs_folder().unwrap();
    let opened = e.host.opened.lock().unwrap().clone();
    assert_eq!(opened, vec![AppPaths::under(e.tmp.path()).logs()]);
}

#[test]
fn open_model_page_and_models_folder_ask_the_host() {
    let e = env();
    e.core.open_model_page("xenova-clap-htsat-unfused").unwrap();
    let urls = e.host.urls.lock().unwrap().clone();
    assert_eq!(
        urls,
        vec!["https://huggingface.co/Xenova/clap-htsat-unfused"]
    );
    assert!(e.core.open_model_page("nope").is_err());
    e.core.open_models_folder().unwrap();
    let opened = e.host.opened.lock().unwrap().clone();
    assert_eq!(opened, vec![AppPaths::under(e.tmp.path()).models()]);
}

// ---- roots ------------------------------------------------------------------------------------------------------

#[test]
fn root_lifecycle_add_list_offline_covered_remove() {
    let e = env();
    let root = e.add_root();
    assert_eq!(library_changes(&e.host), vec![LibraryChange::RootAdded]);
    assert!(
        e.host
            .allowed
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.ends_with("Music"))
    );

    let roots = e.core.roots_list().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].id, root);
    assert_eq!(roots[0].state, RootStateDto::Online);
    assert_eq!(roots[0].volume_label, "Samples");
    assert!(roots[0].current_path.as_deref().unwrap().ends_with("Music"));

    // The same folder again is a no-op; a child is refused.
    assert!(matches!(
        e.core
            .root_add(&e.music(), SerialMatchDto::Propose)
            .unwrap(),
        RootAddDto::AlreadyAdded { .. }
    ));
    fs::create_dir_all(e.mount.join("Music").join("Sub")).unwrap();
    e.volumes.mkdir(&e.key, "Music/Sub");
    let sub = path_string(&e.mount.join("Music").join("Sub"));
    assert!(matches!(
        e.core.root_add(&sub, SerialMatchDto::Propose),
        Err(AppError::Covered { .. })
    ));

    // Unplugged: offline, still listed, tracks kept; reconnected: online again.
    e.volumes.unplug(&e.key);
    e.core.refresh_roots().unwrap();
    assert_eq!(e.core.roots_list().unwrap()[0].state, RootStateDto::Offline);
    e.volumes.plug(&e.key, &[&path_string(&e.mount)]);
    e.core.refresh_roots().unwrap();
    assert_eq!(e.core.roots_list().unwrap()[0].state, RootStateDto::Online);

    e.core.root_remove(root).unwrap();
    assert!(e.core.roots_list().unwrap().is_empty());
    assert_eq!(
        library_changes(&e.host),
        vec![LibraryChange::RootAdded, LibraryChange::RootRemoved]
    );
    assert!(matches!(
        e.core.root_remove(root),
        Err(AppError::NotFound { .. })
    ));
}

#[test]
fn missing_root_is_only_removed_after_it_is_really_missing() {
    let e = env();
    let root = e.add_root();
    let (_, _) = e.loose_track(root, "a.wav", b"RIFFaaaa", 0);
    assert!(matches!(
        e.core.root_confirm_missing(root),
        Err(AppError::InvalidArgument { .. })
    ));
    assert_eq!(e.core.roots_list().unwrap().len(), 1);

    // Offline is not missing either.
    e.volumes.unplug(&e.key);
    assert!(matches!(
        e.core.root_confirm_missing(root),
        Err(AppError::InvalidArgument { .. })
    ));
    e.volumes.plug(&e.key, &[&path_string(&e.mount)]);

    e.volumes.remove_dir(&e.key, "Music");
    e.core.refresh_roots().unwrap();
    assert_eq!(e.core.roots_list().unwrap()[0].state, RootStateDto::Missing);
    e.core.root_confirm_missing(root).unwrap();
    assert!(e.core.roots_list().unwrap().is_empty());
    // The track went with its only root.
    assert_eq!(lock(&e.core.store).count_audio().unwrap(), 0);
}

#[test]
fn look_alike_drive_is_proposed_then_rebound_on_confirmation() {
    let e = env();
    let root = e.add_root();
    // The OS gave the disk a new volume id: same serial and label.
    let new_key = e
        .volumes
        .rekey(&e.key, "99999999-8888-7777-6666-555555555555");
    e.core.refresh_roots().unwrap();
    let roots = e.core.roots_list().unwrap();
    assert_eq!(roots[0].id, root);
    assert_eq!(roots[0].state, RootStateDto::Unconfirmed);
    let rebind = roots[0].rebind.clone().unwrap();
    assert_eq!(rebind.key, new_key);
    assert_eq!(rebind.label, "Samples");

    e.core
        .rebind_confirm(rebind.volume_id, &rebind.key, None)
        .unwrap();
    assert_eq!(e.core.roots_list().unwrap()[0].state, RootStateDto::Online);
    assert!(library_changes(&e.host).contains(&LibraryChange::VolumeRebound));
}

#[test]
fn watcher_events_refresh_state_and_reach_the_ui() {
    let e = env();
    let root = e.add_root();
    e.volumes.unplug(&e.key);
    e.core.on_root_event(RootEvent::RootOffline {
        root_id: RootId(root),
        volume_label: "Samples".into(),
    });
    assert_eq!(e.core.roots_list().unwrap()[0].state, RootStateDto::Offline);
    assert!(e.host.events().iter().any(|ev| matches!(
        ev,
        AppEvent::RootOffline(o) if o.root_id == root && o.volume_label == "Samples"
    )));
    e.volumes.plug(&e.key, &[&path_string(&e.mount)]);
    e.core.on_root_event(RootEvent::RootOnline {
        root_id: RootId(root),
        path: e.mount.join("Music"),
    });
    assert_eq!(e.core.roots_list().unwrap()[0].state, RootStateDto::Online);
    assert!(
        e.host
            .events()
            .iter()
            .any(|ev| matches!(ev, AppEvent::RootOnline(o) if o.root_id == root))
    );
}

// ---- automatic re-scans (VC-20) -----------------------------------------------------------------------------------

/// Number of finished scans the host has seen.
fn scans_finished(host: &TestHost) -> usize {
    host.events()
        .iter()
        .filter(|ev| matches!(ev, AppEvent::ScanFinished(_)))
        .count()
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A core with a fake (ready, not loadable) model installed: queueing a scan needs one, but scans of the (empty)
/// test folders never load an encoder.
fn env_scannable() -> Env {
    let e = env_with(Some(update::two_models()), |_| {});
    update::install(&e.core, update::NEW);
    e
}

/// Scans of the (empty) test folders need no model; the settle and cooldown are the given milliseconds.
fn quick_rescans(e: &Env, settle_ms: u64, cooldown_ms: u64) {
    *lock(&e.core.rescan) = rescan::RescanGate::new(
        std::time::Duration::from_millis(settle_ms),
        std::time::Duration::from_millis(cooldown_ms),
    );
}

fn online(e: &Env, root: i64) {
    e.volumes.plug(&e.key, &[&path_string(&e.mount)]);
    e.core.on_root_event(RootEvent::RootOnline {
        root_id: RootId(root),
        path: e.mount.join("Music"),
    });
}

fn offline(e: &Env, root: i64) {
    e.volumes.unplug(&e.key);
    e.core.on_root_event(RootEvent::RootOffline {
        root_id: RootId(root),
        volume_label: "Samples".into(),
    });
}

/// A core whose root is added and already scanned once (so later scans are counted from 1).
fn scanned_env(settle_ms: u64, cooldown_ms: u64) -> (Env, i64) {
    let e = env_scannable();
    quick_rescans(&e, settle_ms, cooldown_ms);
    let root = e.add_root();
    wait_until("the first scan", || scans_finished(&e.host) == 1);
    (e, root)
}

#[test]
fn reconnecting_a_drive_queues_one_rescan_of_its_root() {
    let (e, root) = scanned_env(0, 0);
    offline(&e, root);
    assert_eq!(e.core.roots_list().unwrap()[0].state, RootStateDto::Offline);
    online(&e, root);
    wait_until("the re-scan after reconnect", || {
        scans_finished(&e.host) == 2
    });
    // It went through the queue the UI watches.
    let seen = e
        .host
        .events()
        .iter()
        .filter(|ev| {
            matches!(
                ev,
                AppEvent::ScanQueue(q) if q.queue.running == Some(RootId(root).0)
            )
        })
        .count();
    assert!(seen >= 2, "the queue events never showed the re-scan");
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert_eq!(scans_finished(&e.host), 2);
}

#[test]
fn a_flapping_drive_costs_one_scan_and_then_waits_out_the_cooldown() {
    let (e, root) = scanned_env(300, 60_000);
    for _ in 0..3 {
        online(&e, root);
        offline(&e, root);
    }
    online(&e, root);
    online(&e, root);
    wait_until("one re-scan", || scans_finished(&e.host) == 2);
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert_eq!(scans_finished(&e.host), 2, "the flaps queued more scans");

    // Another reconnect inside the cooldown does not scan again.
    offline(&e, root);
    online(&e, root);
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert_eq!(scans_finished(&e.host), 2, "the cooldown was ignored");
}

#[test]
fn a_drive_that_went_offline_again_is_not_scanned() {
    let (e, root) = scanned_env(300, 0);
    online(&e, root);
    offline(&e, root);
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert_eq!(scans_finished(&e.host), 1);
}

#[test]
fn with_auto_rescan_off_nothing_is_queued_on_reconnect_or_start() {
    let (e, root) = scanned_env(0, 0);
    let mut settings = e.core.settings();
    settings.auto_rescan = false;
    e.core.settings_set(settings).unwrap();
    offline(&e, root);
    online(&e, root);
    e.core.auto_rescan();
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(scans_finished(&e.host), 1);
    assert!(e.core.scan_queue().unwrap().pending.is_empty());

    // On again: the startup re-scan queues the online root, and a reconnect right after it is inside the cooldown.
    let mut settings = e.core.settings();
    settings.auto_rescan = true;
    e.core.settings_set(settings).unwrap();
    *lock(&e.core.rescan) = rescan::RescanGate::new(
        std::time::Duration::ZERO,
        std::time::Duration::from_secs(60),
    );
    e.core.auto_rescan();
    wait_until("the startup re-scan", || scans_finished(&e.host) == 2);
    offline(&e, root);
    online(&e, root);
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(scans_finished(&e.host), 2);
}

#[test]
fn a_scan_cannot_be_queued_for_a_root_that_is_being_removed() {
    let e = env_scannable();
    let root = e.add_root();
    wait_until("the first scan", || scans_finished(&e.host) == 1);
    {
        let _guard = e.core.begin_removal(&[RootId(root)]);
        assert!(matches!(
            e.core.scan_root(root),
            Err(AppError::NotFound { .. })
        ));
        assert_eq!(e.core.scan_all().unwrap(), 0);
    }
    assert!(e.core.scan_root(root).is_ok());
}

#[test]
fn adding_a_parent_takes_the_absorbed_roots_out_of_the_queue_first() {
    let e = env_scannable();
    fs::create_dir_all(e.mount.join("Music").join("Sub")).unwrap();
    e.volumes.mkdir(&e.key, "Music/Sub");
    let sub = path_string(&e.mount.join("Music").join("Sub"));
    let child = match e.core.root_add(&sub, SerialMatchDto::Propose).unwrap() {
        RootAddDto::Added { root_id, .. } => root_id,
        other => panic!("not added: {other:?}"),
    };
    let parent = match e
        .core
        .root_add(&e.music(), SerialMatchDto::Propose)
        .unwrap()
    {
        RootAddDto::Added {
            root_id, absorbed, ..
        } => {
            assert_eq!(absorbed, vec![child]);
            root_id
        }
        other => panic!("not added: {other:?}"),
    };
    assert!(lock(&e.core.removing).is_empty());
    let queue = e.core.scan_queue().unwrap();
    assert!(!queue.pending.contains(&child) && queue.running != Some(child));
    assert!(matches!(
        e.core.scan_root(child),
        Err(AppError::NotFound { .. })
    ));
    let roots = e.core.roots_list().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].id, parent);
}

#[test]
fn a_folder_the_watcher_finds_missing_raises_the_question_and_remove_rechecks_it() {
    let e = env_scannable();
    let root = e.add_root();
    wait_until("the first scan", || scans_finished(&e.host) == 1);
    e.loose_track(root, "a.wav", b"RIFFaaaa", 0);
    e.core.load_index().unwrap();

    e.volumes.remove_dir(&e.key, "Music");
    e.core.on_root_event(RootEvent::RootMissing {
        root_id: RootId(root),
        path: e.mount.join("Music"),
    });
    let queue = e.core.scan_queue().unwrap();
    assert_eq!(queue.awaiting_confirmation.len(), 1);
    assert_eq!(queue.awaiting_confirmation[0].root_id, root);

    // The folder comes back: the question goes away with it.
    e.volumes.mkdir(&e.key, "Music");
    e.core.on_root_event(RootEvent::RootOnline {
        root_id: RootId(root),
        path: e.mount.join("Music"),
    });
    assert!(
        e.core
            .scan_queue()
            .unwrap()
            .awaiting_confirmation
            .is_empty()
    );

    // Gone again: a plain Remove goes through the queue's decision and still empties the library of it.
    e.volumes.remove_dir(&e.key, "Music");
    e.core.refresh_roots().unwrap();
    e.core.root_remove(root).unwrap();
    assert!(e.core.roots_list().unwrap().is_empty());
    assert_eq!(lock(&e.core.store).count_audio().unwrap(), 0);
    assert_eq!(e.core.index.read().audio_count(), 0);
    assert!(
        e.core
            .scan_queue()
            .unwrap()
            .awaiting_confirmation
            .is_empty()
    );
    assert!(lock(&e.core.removing).is_empty());
}

// ---- library: stars, packs ----------------------------------------------------------------------------------------

#[test]
fn stars_and_shortlist_survive_offline_and_flag_it() {
    let e = env();
    let root = e.add_root();
    let (audio, group) = e.loose_track(root, "a.wav", b"RIFFaaaa", 0);
    assert!(matches!(
        e.core.star(group + 100),
        Err(AppError::NotFound { .. })
    ));
    e.core.star(group).unwrap();
    e.core.star(group).unwrap();
    let list = e.core.shortlist_list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].group_id, group);
    assert_eq!(list[0].audio_id, audio);
    assert_eq!(list[0].pack, "Pack One");
    assert!(list[0].online);
    assert_eq!(list[0].volume_label, None);

    e.volumes.unplug(&e.key);
    e.core.refresh_roots().unwrap();
    let list = e.core.shortlist_list().unwrap();
    assert_eq!(list.len(), 1);
    assert!(!list[0].online);
    assert_eq!(list[0].volume_label.as_deref(), Some("Samples"));

    e.core.unstar(group).unwrap();
    assert!(e.core.shortlist_list().unwrap().is_empty());
}

#[test]
fn shortlist_entries_carry_their_members_and_the_best_window_of_the_latest_search() {
    let e = env();
    let root = e.add_root();
    let (audio, group) = e.loose_track(root, "a.wav", b"RIFFaaaa", 0);
    e.load_index();
    e.core.star(group).unwrap();
    let list = e.core.shortlist_list().unwrap();
    assert_eq!(list[0].members.len(), 1);
    assert_eq!(list[0].members[0].audio_id, audio);
    assert!(list[0].members[0].is_best && list[0].members[0].online);
    assert_eq!(list[0].best_start_sec, None, "no search has run yet");

    e.core
        .search_vector(&query(0), &FiltersDto::default(), None, None)
        .unwrap();
    let list = e.core.shortlist_list().unwrap();
    assert_eq!(list[0].best_start_sec, Some(0.0));
}

#[test]
fn roots_list_counts_each_roots_scan_errors() {
    let e = env();
    let root = e.add_root();
    assert_eq!(e.core.roots_list().unwrap()[0].error_count, 0);
    {
        let store = lock(&e.core.store);
        store
            .add_scan_error(RootId(root), "a.wav", "cannot decode", 1)
            .unwrap();
        store
            .add_scan_error(RootId(root), "b.wav", "cannot decode", 2)
            .unwrap();
    }
    assert_eq!(e.core.roots_list().unwrap()[0].error_count, 2);
}

#[test]
fn packs_list_and_kind_override_reach_the_index() {
    let e = env();
    let root = e.add_root();
    let (_, group) = e.loose_track(root, "a.wav", b"RIFFaaaa", 0);
    e.load_index();
    let packs = e.core.packs_list().unwrap();
    assert_eq!(packs.len(), 1);
    assert_eq!(packs[0].pack, "Pack One");
    assert_eq!(packs[0].kind, TrackKindDto::Music);
    assert!(!packs[0].overridden);
    assert_eq!(packs[0].group_count, 1);

    let sfx_only = FiltersDto {
        kind: KindFilterDto::Sfx,
        ..FiltersDto::default()
    };
    let hits = |e: &Env| {
        e.core
            .search_vector(&query(0), &sfx_only, None, None)
            .unwrap()
            .rows
            .len()
    };
    assert_eq!(hits(&e), 0);
    e.core
        .pack_kind_override("Pack One", Some(TrackKindDto::Sfx))
        .unwrap();
    assert_eq!(e.core.packs_list().unwrap()[0].kind, TrackKindDto::Sfx);
    assert!(e.core.packs_list().unwrap()[0].overridden);
    assert_eq!(hits(&e), 1, "the override must reach the loaded index");
    e.core.pack_kind_override("Pack One", None).unwrap();
    assert_eq!(hits(&e), 0);
    let _ = group;
    assert!(library_changes(&e.host).contains(&LibraryChange::PackOverride));
}

#[test]
fn scan_errors_are_listed_per_root() {
    let e = env();
    let root = e.add_root();
    lock(&e.core.store)
        .add_scan_error(RootId(root), "E:\\Music\\bad.wav", "cannot decode", 5)
        .unwrap();
    let errors = e.core.scan_errors_list(root).unwrap();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].location, "E:\\Music\\bad.wav");
    assert!(e.core.scan_errors_list(root + 1).unwrap().is_empty());
}

// ---- search -----------------------------------------------------------------------------------------------------

#[test]
fn search_ranks_filters_flags_stars_and_keeps_the_query_for_window_scores() {
    let e = env();
    let root = e.add_root();
    let (a, ga) = e.loose_track(root, "alpha.wav", b"RIFFalpha", 0);
    let (_, gb) = e.loose_track(root, "bravo.wav", b"RIFFbravo!", 1);
    let (_, _) = e.loose_track(root, "charlie.wav", b"RIFFcharlie", 2);
    e.core.star(ga).unwrap();
    e.load_index();

    let found = e
        .core
        .search_vector(&query(0), &FiltersDto::default(), None, None)
        .unwrap();
    assert_eq!(found.rows.len(), 3);
    assert_eq!(found.rows[0].group_id, ga);
    assert_eq!(found.rows[0].audio_id, a);
    assert_eq!(found.rows[0].rank, 1);
    assert!((found.rows[0].match_percent - 100.0).abs() < 1e-3);
    assert!(found.rows[0].starred);
    assert!(found.rows[0].online);
    assert!(!found.rows[1].starred);
    assert!(found.scale.is_some());

    // Tag text is a filter (title tag "Title of bravo.wav"), not a boost.
    let only_bravo = e
        .core
        .search_vector(&query(0), &FiltersDto::default(), Some(" BRAVO "), None)
        .unwrap();
    assert_eq!(only_bravo.rows.len(), 1);
    assert_eq!(only_bravo.rows[0].group_id, gb);

    // Empty id / pack lists mean "no filter".
    let empty_lists = FiltersDto {
        root_ids: Some(Vec::new()),
        packs: Some(Vec::new()),
        ..FiltersDto::default()
    };
    assert_eq!(
        e.core
            .search_vector(&query(0), &empty_lists, None, Some(2))
            .unwrap()
            .rows
            .len(),
        2
    );

    // Offline rows stay listed, flagged; "online only" drops them.
    e.volumes.unplug(&e.key);
    e.core.refresh_roots().unwrap();
    let offline = e
        .core
        .search_vector(&query(0), &FiltersDto::default(), None, None)
        .unwrap();
    assert!(offline.rows.iter().all(|r| !r.online));
    let online_only = FiltersDto {
        online_only: true,
        ..FiltersDto::default()
    };
    assert!(
        e.core
            .search_vector(&query(0), &online_only, None, None)
            .unwrap()
            .rows
            .is_empty()
    );

    // The per-window strip of the playing track comes from the stored query and scale.
    let strip = e
        .core
        .window_scores(found.search_id, a, None)
        .unwrap()
        .unwrap();
    assert_eq!(strip.windows.len(), 1);
    assert!(!strip.borrowed_from_main);
    assert_eq!(strip.best_start_sec, Some(strip.windows[0].start_sec));
    assert!((strip.windows[0].cosine - 1.0).abs() < 1e-3);
    assert!(matches!(
        e.core.window_scores(found.search_id + 1000, a, None),
        Err(AppError::StaleSearch)
    ));
}

#[test]
fn recent_searches_are_bounded() {
    let e = env();
    let root = e.add_root();
    e.loose_track(root, "alpha.wav", b"RIFFalpha", 0);
    e.load_index();
    let first = e
        .core
        .search_vector(&query(0), &FiltersDto::default(), None, None)
        .unwrap();
    for _ in 0..RECENT_SEARCHES {
        e.core
            .search_vector(&query(0), &FiltersDto::default(), None, None)
            .unwrap();
    }
    assert!(matches!(
        e.core.window_scores(first.search_id, 1, None),
        Err(AppError::StaleSearch)
    ));
}

#[test]
fn more_like_this_excludes_the_row_itself() {
    let e = env();
    let root = e.add_root();
    let (_, ga) = e.loose_track(root, "alpha.wav", b"RIFFalpha", 0);
    e.loose_track(root, "bravo.wav", b"RIFFbravo!", 1);
    e.load_index();
    let found = e
        .core
        .more_like_this(&MoreLikeThisRequestDto {
            group_id: ga,
            ..MoreLikeThisRequestDto::default()
        })
        .unwrap();
    assert_eq!(found.rows.len(), 1);
    assert!(found.rows.iter().all(|r| r.group_id != ga));
    assert!(matches!(
        e.core.more_like_this(&MoreLikeThisRequestDto {
            group_id: ga + 1000,
            ..MoreLikeThisRequestDto::default()
        }),
        Err(AppError::NotFound { .. })
    ));
}

#[test]
fn a_newer_search_supersedes_one_still_waiting_for_the_encoder() {
    let e = env();
    let held = lock(&e.core.engine);
    let first = {
        let core = Arc::clone(&e.core);
        std::thread::spawn(move || core.search(&request("first")))
    };
    // Wait until the first search has taken its number and queued on the encoder.
    while e.core.search_seq.load(Ordering::SeqCst) < 1 {
        std::thread::yield_now();
    }
    let second = {
        let core = Arc::clone(&e.core);
        std::thread::spawn(move || core.search(&request("second")))
    };
    while e.core.search_seq.load(Ordering::SeqCst) < 2 {
        std::thread::yield_now();
    }
    drop(held);
    assert!(matches!(first.join().unwrap(), Err(AppError::Superseded)));
    // The newest one is not superseded; here it just finds no model.
    assert!(matches!(second.join().unwrap(), Err(AppError::NoModel)));
}

#[test]
fn background_index_load_reads_vectors_and_catalog() {
    let e = env();
    let root = e.add_root();
    e.loose_track(root, "alpha.wav", b"RIFFalpha", 0);
    e.loose_track(root, "bravo.wav", b"RIFFbravo!", 1);
    assert!(!e.core.index_loaded.load(Ordering::SeqCst));
    e.core.load_index().unwrap();
    {
        let index = e.core.index.read();
        assert_eq!((index.audio_count(), index.window_count()), (2, 2));
    }
    let found = e
        .core
        .search_vector(&query(1), &FiltersDto::default(), None, None)
        .unwrap();
    assert_eq!(found.rows[0].name, "bravo.wav");
}

// ---- playback ---------------------------------------------------------------------------------------------------

#[test]
fn prepare_returns_the_loose_file_and_reports_offline_and_missing() {
    let e = env();
    let root = e.add_root();
    let (audio, _) = e.loose_track(root, "sub/a.wav", b"RIFFaaaa", 0);

    let ready = e.core.prepare_audio("r1", audio).unwrap();
    assert_eq!(ready.source, PreparedSourceDto::Loose);
    assert_eq!(
        PathBuf::from(&ready.path),
        e.mount.join("Music").join("sub").join("a.wav")
    );
    assert!(e.core.check_location_online(audio).unwrap().online);

    // File gone from a connected drive: not "offline".
    fs::remove_file(&ready.path).unwrap();
    assert!(matches!(
        e.core.prepare_audio("r2", audio),
        Err(AppError::FileMissing { .. })
    ));
    assert!(e.core.check_location_online(audio).unwrap().online);

    // Drive unplugged: "Connect Samples to play".
    e.volumes.unplug(&e.key);
    e.core.refresh_roots().unwrap();
    let offline = e.core.prepare_audio("r3", audio).unwrap_err();
    assert_eq!(offline.to_string(), "Connect Samples to play");
    let check = e.core.check_location_online(audio).unwrap();
    assert!(!check.online);
    assert_eq!(check.volume_label.as_deref(), Some("Samples"));
    assert!(matches!(
        e.core.prepare_audio("r4", 9999),
        Err(AppError::NotFound { .. })
    ));
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in entries {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn zip_entries_play_from_the_extract_cache_and_reveal_and_extract_work() {
    let e = env();
    let root = e.add_root();
    let content: &[u8] = b"RIFF-zipped-audio";
    write_zip(
        &e.mount.join("Music").join("pack.zip"),
        &[("Song/Main.wav", content)],
    );
    let container = {
        let store = lock(&e.core.store);
        let generation = store.begin_generation().unwrap();
        store
            .ensure_container(
                RootId(root),
                &ContainerSource::OnDisk {
                    rel_path: "pack.zip".into(),
                },
                generation,
            )
            .unwrap()
    };
    let (audio, _) = e.record(
        root,
        content,
        LocationSource::Entry {
            container_id: container.id,
            entry_path: "Song/Main.wav".into(),
        },
        "Main",
        0,
    );

    let prepared = e.core.prepare_audio("req-zip", audio).unwrap();
    assert_eq!(prepared.source, PreparedSourceDto::ExtractCache);
    let cached = PathBuf::from(&prepared.path);
    assert!(cached.starts_with(AppPaths::under(e.tmp.path()).extracted()));
    assert_eq!(fs::read(&cached).unwrap(), content);
    assert!(e.host.events().iter().any(|ev| matches!(
        ev,
        AppEvent::PreparePack(p) if p.request_id == "req-zip" && p.audio_id == audio && p.stage == PrepareStage::Extracting
    )));
    // Second play is the same cached file.
    assert_eq!(
        e.core.prepare_audio("req-zip-2", audio).unwrap().path,
        prepared.path
    );

    e.core.reveal_audio("req-reveal", audio).unwrap();
    assert_eq!(
        e.host.revealed.lock().unwrap().clone(),
        vec![cached.clone()]
    );

    let out = e.tmp.path().join("out");
    let copy = PathBuf::from(
        e.core
            .extract_audio_to("req-x", audio, &path_string(&out))
            .unwrap(),
    );
    assert_eq!(copy.file_name().unwrap(), "Main.wav");
    assert_eq!(fs::read(&copy).unwrap(), content);
    let again = PathBuf::from(
        e.core
            .extract_audio_to("req-x", audio, &path_string(&out))
            .unwrap(),
    );
    assert_ne!(copy, again, "never overwrites");

    let info = e.core.extract_cache_info().unwrap();
    assert!(info.bytes >= content.len() as u64);
    // The file being played is pinned: clearing the cache leaves it under the player's `<audio>`...
    let cleared = e.core.extract_cache_clear().unwrap();
    assert_eq!(cleared.removed, 0);
    assert_eq!(fs::read(&cached).unwrap(), content);
    // ...until the player moves on to another track (here a loose file, which needs no cache).
    let (other, _) = e.loose_track(root, "next.wav", b"RIFFnext", 1);
    assert_eq!(
        e.core.prepare_audio("req-next", other).unwrap().source,
        PreparedSourceDto::Loose
    );
    assert!(e.core.extract_cache_clear().unwrap().removed >= 1);
    assert_eq!(e.core.extract_cache_info().unwrap().bytes, 0);
}

/// An entry "Song/Main.wav" of `pack.zip` in the test library; returns its audio id.
fn zipped_track(e: &Env, root: i64, content: &[u8]) -> i64 {
    zipped_track_in(e, root, "pack.zip", content)
}

/// An entry "Song/Main.wav" of the zip `zip_name` in the test library; returns its audio id.
fn zipped_track_in(e: &Env, root: i64, zip_name: &str, content: &[u8]) -> i64 {
    write_zip(
        &e.mount.join("Music").join(zip_name),
        &[("Song/Main.wav", content)],
    );
    let container = {
        let store = lock(&e.core.store);
        let generation = store.begin_generation().unwrap();
        store
            .ensure_container(
                RootId(root),
                &ContainerSource::OnDisk {
                    rel_path: zip_name.into(),
                },
                generation,
            )
            .unwrap()
    };
    e.record(
        root,
        content,
        LocationSource::Entry {
            container_id: container.id,
            entry_path: "Song/Main.wav".into(),
        },
        "Main",
        0,
    )
    .0
}

#[test]
fn drag_out_hands_the_os_a_backend_resolved_stable_file() {
    let e = env();
    let root = e.add_root();
    let content: &[u8] = b"RIFF-zipped-audio";
    let zipped = zipped_track(&e, root, content);
    let (loose, _) = e.loose_track(root, "a.wav", b"RIFFaaaa", 1);

    // Nothing is draggable until it was prepared, and only the prepared audio is.
    assert!(matches!(
        e.core.start_drag_out(zipped),
        Err(AppError::InvalidArgument { .. })
    ));
    e.core.drag_out_prepare("d1", loose).unwrap();
    assert!(matches!(
        e.core.start_drag_out(zipped),
        Err(AppError::InvalidArgument { .. })
    ));
    e.core.start_drag_out(loose).unwrap();
    assert_eq!(
        e.host.dragged.lock().unwrap().clone(),
        vec![e.mount.join("Music").join("a.wav")],
        "a loose file is dragged in place, never copied"
    );

    // A zip entry is dragged from a copy outside the extract cache, which survives the cache being emptied.
    e.core.drag_out_prepare("d2", zipped).unwrap();
    e.core.start_drag_out(zipped).unwrap();
    let dragged = e.host.dragged.lock().unwrap().last().cloned().unwrap();
    let paths = AppPaths::under(e.tmp.path());
    assert!(dragged.starts_with(paths.dragout()));
    assert!(!dragged.starts_with(paths.extracted()));
    e.core.extract_cache_clear().unwrap();
    assert_eq!(fs::read(&dragged).unwrap(), content);
    // Dragging it again reuses the copy.
    e.core.drag_out_prepare("d3", zipped).unwrap();
    e.core.start_drag_out(zipped).unwrap();
    assert_eq!(e.host.dragged.lock().unwrap().last(), Some(&dragged));
    assert_eq!(fs::read_dir(dragged.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn extract_to_refuses_the_apps_own_data_folders() {
    let e = env();
    let root = e.add_root();
    let (audio, _) = e.loose_track(root, "a.wav", b"RIFFaaaa", 0);
    let paths = AppPaths::under(e.tmp.path());
    for dest in [
        paths.extracted(),
        paths.local.join("anything"),
        paths.dragout(),
        paths.roaming.clone(),
    ] {
        assert!(
            matches!(
                e.core.extract_audio_to("r", audio, &path_string(&dest)),
                Err(AppError::InvalidArgument { .. })
            ),
            "{} must be refused",
            dest.display()
        );
    }
    assert_eq!(
        fs::read_dir(paths.extracted().join("audio"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn extract_to_refuses_library_folders_and_copies_loose_files() {
    let e = env();
    let root = e.add_root();
    let (audio, _) = e.loose_track(root, "a.wav", b"RIFFaaaa", 0);
    let inside = e.mount.join("Music").join("copies");
    assert!(matches!(
        e.core.extract_audio_to("r", audio, &path_string(&inside)),
        Err(AppError::DestinationInLibrary { .. })
    ));
    assert!(!inside.exists(), "nothing is created in the library");
    assert!(matches!(
        e.core.extract_audio_to("r", audio, "  "),
        Err(AppError::InvalidArgument { .. })
    ));

    let out = e.tmp.path().join("exports");
    let copy = PathBuf::from(
        e.core
            .extract_audio_to("r", audio, &path_string(&out))
            .unwrap(),
    );
    assert_eq!(fs::read(copy).unwrap(), b"RIFFaaaa");
    // The original is untouched.
    assert!(e.mount.join("Music").join("a.wav").is_file());
}

// ---- scans ----------------------------------------------------------------------------------------------------

#[test]
fn scanning_without_the_model_is_a_typed_error_and_adding_a_root_still_works() {
    let e = env();
    let added = e
        .core
        .root_add(&e.music(), SerialMatchDto::Propose)
        .unwrap();
    let RootAddDto::Added {
        root_id,
        scan_queued,
        scan_error,
        ..
    } = added
    else {
        panic!("not added: {added:?}");
    };
    assert!(!scan_queued);
    assert!(scan_error.is_some());
    assert!(matches!(e.core.scan_root(root_id), Err(AppError::NoModel)));
    assert!(matches!(e.core.scan_all(), Err(AppError::NoModel)));
    assert!(matches!(
        e.core.scan_root(root_id + 99),
        Err(AppError::NotFound { .. })
    ));
    let queue = e.core.scan_queue().unwrap();
    assert_eq!(queue.running, None);
    assert!(queue.pending.is_empty());
}

#[test]
fn confirming_a_missing_root_goes_through_the_queue_and_leaves_it_empty() {
    let e = env();
    let root = e.add_root();
    e.loose_track(root, "a.wav", b"RIFFaaaa", 0);
    e.core.load_index().unwrap();
    e.volumes.remove_dir(&e.key, "Music");
    e.core.refresh_roots().unwrap();
    e.core.root_confirm_missing(root).unwrap();
    let queue = e.core.scan_queue().unwrap();
    assert!(queue.awaiting_confirmation.is_empty());
    assert!(e.core.roots_list().unwrap().is_empty());
    // The index lost the track with its root.
    assert_eq!(e.core.index.read().audio_count(), 0);
    assert!(
        e.host
            .events()
            .iter()
            .any(|ev| matches!(ev, AppEvent::ScanQueue(_)))
    );
}

#[test]
fn keeping_a_missing_root_only_clears_a_pending_decision() {
    let e = env();
    let root = e.add_root();
    // Not awaiting anything: fine.
    e.core.root_keep_missing(root).unwrap();
    assert_eq!(e.core.roots_list().unwrap().len(), 1);
}

#[test]
fn offline_rows_and_members_name_their_drive() {
    let e = env();
    let root = e.add_root();
    e.loose_track(root, "alpha.wav", b"RIFFalpha", 0);
    e.core.load_index().unwrap();
    let online = e
        .core
        .search_vector(&query(0), &FiltersDto::default(), None, None)
        .unwrap();
    assert_eq!(online.rows[0].volume_label, None);

    e.volumes.unplug(&e.key);
    e.core.refresh_roots().unwrap();
    let offline = e
        .core
        .search_vector(&query(0), &FiltersDto::default(), None, None)
        .unwrap();
    let row = &offline.rows[0];
    assert!(!row.online);
    assert_eq!(row.volume_label.as_deref(), Some("Samples"));
    assert_eq!(row.members[0].volume_label.as_deref(), Some("Samples"));
}

/// The models folder of the main checkout (or `VC_MODELS_DIR`), when it holds the default model.
fn real_model_dir() -> Option<PathBuf> {
    let base = std::env::var_os("VC_MODELS_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
            let main = manifest
                .ancestors()
                .find(|p| p.file_name().is_some_and(|n| n == ".worktrees"))
                .and_then(Path::parent)
                .or_else(|| manifest.parent())?;
            Some(main.join("models"))
        })?;
    let dir = base.join("xenova-clap-htsat-unfused");
    dir.join("onnx").is_dir().then_some(dir)
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn wait_for_scan_finished(host: &TestHost, what: &str) -> crate::dto::ScanFinishedDto {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(180);
    loop {
        let found = host.events().into_iter().find_map(|ev| match ev {
            AppEvent::ScanFinished(f) => Some(f.result),
            _ => None,
        });
        if let Some(f) = found {
            return f;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{what} did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// End to end with the real model: adding a root scans it (audio encoder loaded on demand), progress and finish
/// events reach the host, the search index is updated live and a search finds the files.
#[test]
fn adding_a_root_scans_it_and_search_finds_the_tracks() {
    let Some(model) = real_model_dir() else {
        assert!(
            std::env::var("VC_REQUIRE_MODELS").map_or(true, |v| v.trim() != "1"),
            "VC_REQUIRE_MODELS=1 but the model is not available"
        );
        eprintln!("SKIP: no model (set VC_MODELS_DIR)");
        return;
    };
    let e = env();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/audio");
    for f in fs::read_dir(fixtures).unwrap() {
        let f = f.unwrap();
        if f.path().extension().is_some_and(|x| x != "md") {
            fs::copy(f.path(), e.mount.join("Music").join(f.file_name())).unwrap();
        }
    }
    copy_dir(
        &model,
        &e.core.paths.models().join("xenova-clap-htsat-unfused"),
    );
    e.core
        .models
        .verify(
            &e.core.active_model_id(),
            false,
            &vc_core::models::CancelToken::new(),
            &mut |_| {},
        )
        .unwrap();
    e.core.load_engine(true);
    assert_eq!(e.core.engine_state().phase, EnginePhase::Ready);

    let root = e.add_root();
    let finished = wait_for_scan_finished(&e.host, "the scan");
    assert_eq!(finished.root_id, root);
    assert!(
        matches!(
            finished.outcome,
            crate::dto::ScanOutcomeDto::Completed { .. }
        ),
        "{:?}",
        finished.outcome
    );
    assert!(finished.progress.embedded >= 8, "{:?}", finished.progress);
    // The corrupt mp3 and the empty wav become recorded errors, not crashes.
    assert!(finished.progress.errors >= 2, "{:?}", finished.progress);
    assert!(e.core.scan_errors_list(root).unwrap().len() >= 2);
    assert!(library_changes(&e.host).contains(&LibraryChange::Scan));
    assert!(
        e.host
            .events()
            .iter()
            .any(|ev| matches!(ev, AppEvent::ScanProgress(_)))
    );
    assert!(e.core.index.read().audio_count() >= 8, "the index is live");

    let found = e.core.search(&request("synth hip hop beat")).unwrap();
    assert!(!found.rows.is_empty());
    let listed = e.core.roots_list().unwrap();
    assert!(listed[0].track_count >= 8);
    assert!(listed[0].last_scanned_at.is_some());

    // Re-scan: everything is unchanged, nothing is embedded again.
    e.host.events.lock().unwrap().clear();
    e.core.scan_root(root).unwrap();
    let again = wait_for_scan_finished(&e.host, "the re-scan");
    assert_eq!(again.progress.embedded, 0, "{:?}", again.progress);
    assert!(again.progress.skipped >= 8);
}

#[test]
fn older_prepare_finishing_later_does_not_displace_the_newer_pin() {
    let e = env();
    let root = e.add_root();
    let a = zipped_track_in(&e, root, "a.zip", b"RIFF-track-a");
    let b = zipped_track_in(&e, root, "b.zip", b"RIFF-track-b-longer");

    // Play A starts (slow: preparing its pack) and takes its number...
    let seq_a = e.core.play_seq.fetch_add(1, Ordering::SeqCst) + 1;
    let (_, source) = e
        .core
        .resolve(vc_core::store::AudioId(a), &e.core.statuses().unwrap())
        .unwrap();
    let playback::Source::Archive(location) = source else {
        panic!("a zip entry resolves to an archive location");
    };
    let path_a = e.core.extract.get_pinned(&location, &mut |_| {}).unwrap();
    // ...the user plays B meanwhile, and B finishes first and is pinned...
    let path_b = PathBuf::from(e.core.prepare_audio("rb", b).unwrap().path);
    assert!(e.core.extract.is_pinned(&path_b));
    // ...then A finishes late: it must release itself and leave B pinned.
    e.core.set_playing_pin(seq_a, Some(path_a.clone()));
    assert!(
        e.core.extract.is_pinned(&path_b),
        "the newer play keeps its pin"
    );
    assert!(
        !e.core.extract.is_pinned(&path_a),
        "the stale play is released"
    );
    e.core.extract_cache_clear().unwrap();
    assert!(path_b.exists(), "the playing file survives eviction");
    assert!(!path_a.exists());
}

fn aiff_fixture() -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fixtures/audio/synth_hiphop_6s_mono_44k1_16bit.aiff"),
    )
    .unwrap()
}

fn wav_spec(path: &Path) -> (u32, u16, u32) {
    let reader = hound::WavReader::open(path).unwrap();
    let spec = reader.spec();
    (spec.sample_rate, spec.channels, reader.duration())
}

#[test]
fn aiff_plays_from_a_wav_but_reveal_drag_and_extract_keep_the_original() {
    let e = env();
    let root = e.add_root();
    let aiff = aiff_fixture();
    // Loose AIFF in the library.
    let (loose, _) = e.loose_track(root, "kick.aiff", &aiff, 0);
    let original = e.mount.join("Music").join("kick.aiff");
    let before = fs::read(&original).unwrap();

    let played = e.core.prepare_audio("p1", loose).unwrap();
    assert_eq!(played.source, PreparedSourceDto::ExtractCache);
    let wav = PathBuf::from(&played.path);
    assert!(wav.starts_with(AppPaths::under(e.tmp.path()).extracted()));
    assert_eq!(wav.extension().unwrap(), "wav");
    let (rate, channels, frames) = wav_spec(&wav);
    assert_eq!((rate, channels), (44_100, 1));
    assert!((f64::from(frames) / 44_100.0 - 6.0).abs() < 0.1);
    // The same content is not transcoded twice, and the WAV is pinned while it plays.
    assert_eq!(e.core.prepare_audio("p2", loose).unwrap().path, played.path);
    assert!(e.core.extract.is_pinned(&wav));
    assert_eq!(e.core.extract_cache_clear().unwrap().removed, 0);

    // Reveal, drag-out and Extract to... keep the AIFF.
    e.core.reveal_audio("rv", loose).unwrap();
    assert_eq!(
        e.host.revealed.lock().unwrap().clone(),
        vec![original.clone()]
    );
    e.core.drag_out_prepare("d", loose).unwrap();
    e.core.start_drag_out(loose).unwrap();
    assert_eq!(
        e.host.dragged.lock().unwrap().clone(),
        vec![original.clone()]
    );
    let out = e.tmp.path().join("out");
    let copy = PathBuf::from(
        e.core
            .extract_audio_to("x", loose, &path_string(&out))
            .unwrap(),
    );
    assert_eq!(copy.file_name().unwrap(), "kick.aiff");
    assert_eq!(fs::read(&copy).unwrap(), aiff);
    assert_eq!(
        fs::read(&original).unwrap(),
        before,
        "library file untouched"
    );

    // A WAV is still played as is.
    let (plain, _) = e.loose_track(root, "plain.wav", b"RIFFplain", 2);
    assert_eq!(
        e.core.prepare_audio("w", plain).unwrap().source,
        PreparedSourceDto::Loose
    );
    assert!(
        !e.core.extract.is_pinned(&wav),
        "a play of another track released the AIFF's WAV"
    );
}

#[test]
fn an_aiff_inside_a_zip_plays_from_a_wav_and_drags_as_the_aiff() {
    let e = env();
    let root = e.add_root();
    let aiff = aiff_fixture();
    write_zip(
        &e.mount.join("Music").join("aiffs.zip"),
        &[("Pack/hit.aif", &aiff)],
    );
    let container = {
        let store = lock(&e.core.store);
        let generation = store.begin_generation().unwrap();
        store
            .ensure_container(
                RootId(root),
                &ContainerSource::OnDisk {
                    rel_path: "aiffs.zip".into(),
                },
                generation,
            )
            .unwrap()
    };
    let (zipped, _) = e.record(
        root,
        &aiff,
        LocationSource::Entry {
            container_id: container.id,
            entry_path: "Pack/hit.aif".into(),
        },
        "hit",
        1,
    );
    let zplayed = e.core.prepare_audio("z1", zipped).unwrap();
    let zwav = PathBuf::from(&zplayed.path);
    assert_eq!(zwav.extension().unwrap(), "wav");
    assert_eq!(wav_spec(&zwav).0, 44_100);
    assert!(e.core.extract.is_pinned(&zwav));
    // The original (pinned only while it was being transcoded) is released: only the WAV is held.
    let original = e.core.extract.cached(&aiff_location(&e, zipped)).unwrap();
    assert!(!e.core.extract.is_pinned(&original));
    e.core.drag_out_prepare("zd", zipped).unwrap();
    e.core.start_drag_out(zipped).unwrap();
    let dragged = e.host.dragged.lock().unwrap().last().cloned().unwrap();
    assert_eq!(dragged.extension().unwrap(), "aif");
    assert_eq!(fs::read(&dragged).unwrap(), aiff);
    let out = e.tmp.path().join("out");
    let copy = PathBuf::from(
        e.core
            .extract_audio_to("zx", zipped, &path_string(&out))
            .unwrap(),
    );
    assert_eq!(copy.file_name().unwrap(), "hit.aif");
    assert_eq!(fs::read(&copy).unwrap(), aiff);
    // A second play is a hit.
    assert_eq!(
        e.core.prepare_audio("z2", zipped).unwrap().path,
        zplayed.path
    );
}

#[test]
fn an_undecodable_aiff_fails_the_play_cleanly() {
    let e = env();
    let root = e.add_root();
    let (bad, _) = e.loose_track(root, "bad.aiff", b"FORM\0\0\0\x04AIFFnot audio", 0);
    assert!(e.core.prepare_audio("b", bad).is_err());
    assert_eq!(e.core.extract_cache_info().unwrap().bytes, 0);
}

/// `pack.zip` holding `Inner Pack.zip` holding `Song/Main.wav`; returns the audio id of the entry.
fn nested_track(e: &Env, root: i64, content: &[u8]) -> i64 {
    let mut inner = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut inner));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("Song/Main.wav", options).unwrap();
        zip.write_all(content).unwrap();
        zip.finish().unwrap();
    }
    write_zip(
        &e.mount.join("Music").join("pack.zip"),
        &[("Inner Pack.zip", &inner)],
    );
    let inner_id = {
        let store = lock(&e.core.store);
        let generation = store.begin_generation().unwrap();
        let outer = store
            .ensure_container(
                RootId(root),
                &ContainerSource::OnDisk {
                    rel_path: "pack.zip".into(),
                },
                generation,
            )
            .unwrap();
        store
            .ensure_container(
                RootId(root),
                &ContainerSource::Inner {
                    parent: outer.id,
                    entry_path: "Inner Pack.zip".into(),
                },
                generation,
            )
            .unwrap()
            .id
    };
    e.record(
        root,
        content,
        LocationSource::Entry {
            container_id: inner_id,
            entry_path: "Song/Main.wav".into(),
        },
        "Main",
        0,
    )
    .0
}

#[test]
fn cancel_prepare_stops_the_pack_copy_and_keeps_the_pin_state_right() {
    let e = env();
    let root = e.add_root();
    let content = vec![7u8; 3 << 20];
    let nested = nested_track(&e, root, &content);
    let extracted = AppPaths::under(e.tmp.path()).extracted();
    let files = |sub: &str| fs::read_dir(extracted.join(sub)).map_or(0, Iterator::count);

    // Something is playing and pinned.
    let playing = zipped_track_in(&e, root, "other.zip", b"RIFF-playing");
    let playing_path = PathBuf::from(e.core.prepare_audio("first", playing).unwrap().path);
    assert!(e.core.extract.is_pinned(&playing_path));

    // The user cancels as soon as "Preparing pack..." starts.
    let weak = Arc::downgrade(&e.core);
    *e.host.on_event.lock().unwrap() = Some(Box::new(move |ev| {
        if let AppEvent::PreparePack(p) = ev
            && p.stage == PrepareStage::PreparingPack
            && let Some(core) = weak.upgrade()
        {
            core.cancel_prepare(&p.request_id);
        }
    }));
    let result = e.core.prepare_audio("nest", nested);
    assert!(matches!(result, Err(AppError::Cancelled)), "{result:?}");
    *e.host.on_event.lock().unwrap() = None;
    assert_eq!((files("packs"), files("tmp")), (0, 0), "no partial file");
    assert_eq!(files("audio"), 1, "only the audio that was already there");
    assert!(
        !e.core.extract.is_pinned(&playing_path),
        "the cancelled play left the player with nothing playing"
    );
    assert!(lock(&e.core.prepares).is_empty(), "the token is forgotten");
    // Cancelling an unknown or finished request is harmless.
    e.core.cancel_prepare("nest");
    e.core.cancel_prepare("nobody");

    // Playing it again works and is pinned.
    let again = PathBuf::from(e.core.prepare_audio("nest2", nested).unwrap().path);
    assert_eq!(fs::read(&again).unwrap(), content);
    assert!(e.core.extract.is_pinned(&again));
    assert_eq!(files("packs"), 1);
}

#[test]
fn a_cancel_of_an_older_play_leaves_the_newer_pin_alone() {
    let e = env();
    let root = e.add_root();
    let b = zipped_track_in(&e, root, "b.zip", b"RIFF-track-b-longer");
    let seq_a = e.core.play_seq.fetch_add(1, Ordering::SeqCst) + 1;
    let path_b = PathBuf::from(e.core.prepare_audio("rb", b).unwrap().path);
    // The older play is cancelled after B took the pin: its "release" is stale and changes nothing.
    e.core.set_playing_pin(seq_a, None);
    assert!(e.core.extract.is_pinned(&path_b));
}

fn aiff_location(e: &Env, audio: i64) -> vc_core::archive::ArchiveLocation {
    let (_, source) = e
        .core
        .resolve(vc_core::store::AudioId(audio), &e.core.statuses().unwrap())
        .unwrap();
    let playback::Source::Archive(location) = source else {
        panic!("a zip entry resolves to an archive location");
    };
    location
}

fn age(path: &Path, days: u64) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(
            std::time::SystemTime::now() - std::time::Duration::from_secs(days * 24 * 3600),
        )
        .unwrap();
}

#[test]
fn drag_out_prunes_old_copies_but_never_the_one_being_dragged() {
    let e = env();
    let root = e.add_root();
    let dragout = AppPaths::under(e.tmp.path()).dragout();
    // A stale copy of some other audio, last used long ago.
    let stale = dragout.join("999").join("old.wav");
    fs::create_dir_all(stale.parent().unwrap()).unwrap();
    fs::write(&stale, b"RIFFold").unwrap();
    age(&stale, 40);

    let zipped = zipped_track(&e, root, b"RIFF-zipped-audio");
    e.core.drag_out_prepare("d", zipped).unwrap();
    assert!(!stale.exists(), "expired copy pruned");
    assert!(!dragout.join("999").exists());
    e.core.start_drag_out(zipped).unwrap();
    let dragged = e.host.dragged.lock().unwrap().last().cloned().unwrap();
    assert!(dragged.is_file());

    // Re-dragging a copy that had expired keeps it (it was just used).
    age(&dragged, 40);
    e.core.drag_out_prepare("d2", zipped).unwrap();
    assert!(dragged.is_file());

    // The startup pass uses the same rules.
    let stale2 = dragout.join("998").join("old.wav");
    fs::create_dir_all(stale2.parent().unwrap()).unwrap();
    fs::write(&stale2, b"RIFFold").unwrap();
    age(&stale2, 40);
    e.core.prune_dragout(None);
    assert!(!stale2.exists() && dragged.is_file());
}

fn set_duration(e: &Env, audio: i64, secs: f64) {
    let store = lock(&e.core.store);
    let id = vc_core::store::AudioId(audio);
    let mut spec = store.get_audio(id).unwrap().unwrap().spec;
    spec.duration_sec = Some(secs);
    store.upsert_audio(&spec).unwrap();
}

#[test]
fn a_version_borrows_the_mains_strip_only_when_about_as_long() {
    let e = env();
    let root = e.add_root();
    let (main, _) = e.loose_track(root, "song main.wav", b"RIFFmain-audio", 0);
    // A version: its own audio with no windows.
    let (version, _) = e.loose_track(root, "song alt.wav", b"RIFFalt-audio!", 1);
    lock(&e.core.store)
        .replace_embeddings(
            vc_core::store::AudioId(version),
            &e.core.active_model_id(),
            &[],
        )
        .unwrap();
    e.load_index();
    let found = e
        .core
        .search_vector(&query(0), &FiltersDto::default(), None, None)
        .unwrap();

    // Own windows: not borrowed.
    let own = e
        .core
        .window_scores(found.search_id, main, Some(main))
        .unwrap()
        .unwrap();
    assert!(!own.borrowed_from_main);
    // No Main given: nothing for a track without windows.
    assert!(
        e.core
            .window_scores(found.search_id, version, None)
            .unwrap()
            .is_none()
    );
    // Both 12 s: the Main's strip is borrowed, with its best start.
    let borrowed = e
        .core
        .window_scores(found.search_id, version, Some(main))
        .unwrap()
        .unwrap();
    assert!(borrowed.borrowed_from_main);
    assert_eq!(borrowed.windows, own.windows);
    assert_eq!(borrowed.best_start_sec, Some(0.0));
    // 3 s shorter than the Main: a plain scrubber.
    set_duration(&e, version, 9.0);
    assert!(
        e.core
            .window_scores(found.search_id, version, Some(main))
            .unwrap()
            .is_none()
    );
    // Within the tolerance it still borrows.
    set_duration(&e, version, 13.4);
    assert!(
        e.core
            .window_scores(found.search_id, version, Some(main))
            .unwrap()
            .is_some()
    );
}

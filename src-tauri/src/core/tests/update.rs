//! VC-21 in the app: the update prompt, background re-index scheduling, the swap's guards, and queries that are only
//! ever ranked against their own model's vectors. Fake models are "ready" (their bytes match the manifest) but are not
//! ONNX, so nothing here loads an encoder: the roots are empty (a scan of them embeds nothing) and a swap fails at the
//! text encoder, which must leave everything as it was.

use sha2::{Digest, Sha256};
use vc_core::models::{CancelToken, FileRole, FileSpec, Manifest, ModelSpec};
use vc_core::store::{AudioId, ModelRef, Store};

use super::*;
use crate::dto::{AppError, ModelUpdatePhase};

const OLD: &str = "old-model";
pub(super) const NEW: &str = "new-model";

fn body(id: &str, path: &str) -> Vec<u8> {
    format!("{id}:{path}").into_bytes()
}

fn fake_spec(id: &str, revision: &str) -> ModelSpec {
    let files = [
        (FileRole::AudioEncoder, "onnx/audio_model.onnx"),
        (FileRole::TextEncoder, "onnx/text_model.onnx"),
        (FileRole::Tokenizer, "tokenizer.json"),
        (FileRole::PreprocessorConfig, "preprocessor_config.json"),
    ]
    .map(|(role, path)| {
        let bytes = body(id, path);
        FileSpec {
            role,
            path: path.to_owned(),
            url: format!("https://example.invalid/{id}/{path}"),
            sha256: Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            size: bytes.len() as u64,
        }
    });
    ModelSpec {
        id: id.to_owned(),
        display_name: format!("Model {id}"),
        revision: revision.to_owned(),
        dir: None,
        model_page_url: None,
        files: files.to_vec(),
    }
}

/// The old model (still listed) and its new revision, the default.
pub(super) fn two_models() -> Manifest {
    Manifest {
        schema: 1,
        default_model: NEW.to_owned(),
        models: vec![fake_spec(OLD, "r1"), fake_spec(NEW, "r2")],
    }
}

/// A library searched with the old model: it is active and has vectors.
fn old_library(store: &Store) {
    store.set_active_model(&ModelRef::new(OLD, "r1")).unwrap();
    let audio = store
        .upsert_audio(&AudioSpec {
            size: 1,
            crc32: 1,
            ..AudioSpec::default()
        })
        .unwrap();
    store
        .replace_embeddings(audio, OLD, &[WindowEmbedding::from_f32(0.0, &unit(0))])
        .unwrap();
}

/// Places a fake model's files and verifies them: `Ready`, though not loadable.
pub(super) fn install(core: &Core, id: &str) {
    let dir = core.models.model_dir(id).unwrap();
    for f in &core.models.manifest().model(id).unwrap().files {
        let path = dir.join(&f.path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body(id, &f.path)).unwrap();
    }
    core.models
        .verify(id, false, &CancelToken::new(), &mut |_| {})
        .unwrap();
    assert!(core.models.status(id).unwrap().is_ready());
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn root_model(e: &Env, root: i64) -> Option<String> {
    e.core
        .side_store()
        .unwrap()
        .root_index_state(RootId(root))
        .unwrap()
        .map(|s| s.model_id)
}

#[test]
fn a_new_library_records_the_default_and_offers_nothing() {
    let e = env_with(Some(two_models()), |_| {});
    assert_eq!(e.core.active_model_id(), NEW);
    let state = e.core.model_update_state().unwrap();
    assert_eq!(state.phase, ModelUpdatePhase::None);
    assert_eq!(state.active_model_id, NEW);
    assert_eq!(e.core.models_overview().unwrap().default_model_id, NEW);
}

#[test]
fn an_update_is_offered_with_its_size_and_later_hides_it_for_the_session() {
    let e = env_with(Some(two_models()), old_library);
    assert_eq!(e.core.active_model_id(), OLD);
    // The Setup screen and the engine keep using the library's model.
    assert_eq!(e.core.models_overview().unwrap().default_model_id, OLD);
    assert_eq!(e.core.engine_state().model_id, OLD);
    let state = e.core.model_update_state().unwrap();
    assert_eq!(state.phase, ModelUpdatePhase::Available);
    assert_eq!(state.to_model_id.as_deref(), Some(NEW));
    assert_eq!(state.to_display_name.as_deref(), Some("Model new-model"));
    assert_eq!(
        state.download_bytes,
        two_models().model(NEW).unwrap().total_size()
    );
    assert!(!state.dismissed);

    let later = e.core.model_update_later().unwrap();
    assert!(later.dismissed);
    assert_eq!(later.phase, ModelUpdatePhase::Available);
    assert!(e.host.events().iter().any(|ev| matches!(
        ev,
        AppEvent::ModelUpdate(u) if u.update.dismissed
    )));
    // Nothing accepted, nothing downloaded: scans stay on the active model and switching is refused.
    assert_eq!(e.core.scan_model_id(), OLD);
    assert!(e.core.model_update_switch_now().is_err());
    assert_eq!(e.core.active_model_id(), OLD);
}

#[test]
fn accepted_update_reindexes_in_the_background_and_a_failed_swap_changes_nothing() {
    let e = env_with(Some(two_models()), old_library);
    install(&e.core, OLD);
    let root = e.add_root();
    wait_until("the first scan records the root", || {
        root_model(&e, root).as_deref() == Some(OLD)
    });
    e.load_index();

    // "Update": the files are in place already (download_missing finds nothing to fetch, so no network), the target
    // is recorded and the root is queued for a scan with the new model.
    install(&e.core, NEW);
    e.core.model_update_start().unwrap();
    assert_eq!(e.core.scan_model_id(), NEW);
    wait_until("the root is re-indexed with the new model", || {
        root_model(&e, root).as_deref() == Some(NEW)
    });

    // Every root is done: the swap runs on its own and fails at the (fake) text encoder. Nothing changed.
    wait_until("the background swap attempt ends", || {
        !e.core.switching.load(Ordering::SeqCst)
            && e.core.model_update_state().unwrap().phase == ModelUpdatePhase::WaitingForDrives
    });
    let err = loop {
        match e.core.swap_model(false) {
            Err(AppError::Busy) => std::thread::sleep(std::time::Duration::from_millis(20)),
            other => break other.unwrap_err(),
        }
    };
    assert!(!matches!(err, AppError::Busy));
    let store = e.core.side_store().unwrap();
    assert_eq!(store.active_model().unwrap().unwrap().id, OLD);
    assert_eq!(store.target_model().unwrap().unwrap().id, NEW);
    assert_eq!(e.core.active_model_id(), OLD);
    assert_eq!(e.core.index.model_id(), OLD);
    assert_eq!(
        store.embedding_count(OLD).unwrap(),
        1,
        "old vectors are kept"
    );
    let state = e.core.model_update_state().unwrap();
    assert_eq!(state.phase, ModelUpdatePhase::WaitingForDrives);
    assert_eq!((state.roots_done, state.roots_total), (1, 1));
    assert!(state.offline_drives.is_empty());
    // The queue ran dry: no encoder is held.
    assert!(lock(&e.core.audio).is_none());
}

#[test]
fn an_offline_folder_is_waited_for_and_a_cancelled_one_is_left_alone() {
    let e = env_with(Some(two_models()), old_library);
    install(&e.core, OLD);
    install(&e.core, NEW);
    let root = e.add_root();
    wait_until("the first scan records the root", || {
        root_model(&e, root).is_some()
    });
    e.volumes.unplug(&e.key);
    e.core.refresh_roots().unwrap();
    e.core
        .side_store()
        .unwrap()
        .set_target_model(Some(&ModelRef::new(NEW, "r2")))
        .unwrap();
    let state = e.core.model_update_state().unwrap();
    assert_eq!(state.phase, ModelUpdatePhase::WaitingForDrives);
    assert_eq!(state.offline_drives, vec!["Samples".to_owned()]);
    assert_eq!((state.roots_done, state.roots_total), (0, 1));

    // Back online but cancelled by the user: background work leaves it alone until it is scanned by hand.
    e.volumes.plug(&e.key, &[&path_string(&e.mount)]);
    e.core.refresh_roots().unwrap();
    e.core.scan_cancel(root).unwrap();
    e.core.resume_index_work();
    assert!(e.core.scan_queue().unwrap().pending.is_empty());
    assert_eq!(
        e.core.model_update_state().unwrap().phase,
        ModelUpdatePhase::Reindexing
    );
    e.core.scan_root(root).unwrap();
    wait_until("the root is re-indexed", || {
        root_model(&e, root).as_deref() == Some(NEW)
    });
}

#[test]
fn background_index_work_follows_the_setting_unless_an_update_was_accepted() {
    let e = env_with(Some(two_models()), old_library);
    let mut settings = e.core.settings();
    settings.auto_rescan = false;
    e.core.settings_set(settings).unwrap();
    assert!(!e.core.background_index_work_allowed());
    e.core
        .side_store()
        .unwrap()
        .set_target_model(Some(&ModelRef::new(NEW, "r2")))
        .unwrap();
    assert!(
        e.core.background_index_work_allowed(),
        "accepting an update is the consent to re-index"
    );
}

#[test]
fn re_index_does_not_queue_a_root_that_is_being_removed() {
    let e = env_with(Some(two_models()), old_library);
    install(&e.core, OLD);
    install(&e.core, NEW);
    let root = e.add_root();
    wait_until("the first scan records the root", || {
        root_model(&e, root).is_some()
    });
    e.core
        .side_store()
        .unwrap()
        .set_target_model(Some(&ModelRef::new(NEW, "r2")))
        .unwrap();
    {
        let _guard = e.core.begin_removal(&[RootId(root)]);
        e.core.resume_index_work();
        let queue = e.core.scan_queue().unwrap();
        assert!(queue.pending.is_empty() && queue.running.is_none());
    }
    e.core.resume_index_work();
    wait_until("the root is re-indexed", || {
        root_model(&e, root).as_deref() == Some(NEW)
    });
}

#[test]
fn a_cleanup_a_swap_left_behind_is_retried_and_never_touches_other_models() {
    let e = env_with(Some(two_models()), old_library);
    install(&e.core, OLD);
    install(&e.core, NEW);
    let old_dir = e.core.models.model_dir(OLD).unwrap();
    let new_dir = e.core.models.model_dir(NEW).unwrap();
    let side = e.core.side_store().unwrap();

    // Nothing noted: a model that is neither active nor the target stays (the user may have downloaded it).
    e.core.retry_model_cleanup();
    assert!(new_dir.exists());

    // The active model is never deleted, whatever the note says.
    side.set_meta("model_files_pending_cleanup", OLD).unwrap();
    e.core.retry_model_cleanup();
    assert!(old_dir.exists());

    // A noted old model is deleted and the note cleared.
    side.set_meta("model_files_pending_cleanup", NEW).unwrap();
    e.core.retry_model_cleanup();
    assert!(!new_dir.exists());
    assert_eq!(
        side.get_meta("model_files_pending_cleanup")
            .unwrap()
            .as_deref(),
        Some("")
    );
}

#[test]
fn switch_now_needs_the_new_model_downloaded() {
    let e = env_with(Some(two_models()), old_library);
    e.core
        .side_store()
        .unwrap()
        .set_target_model(Some(&ModelRef::new(NEW, "r2")))
        .unwrap();
    let state = e.core.model_update_state().unwrap();
    assert_eq!(state.phase, ModelUpdatePhase::Paused);
    assert!(e.core.model_update_switch_now().is_err());
    assert_eq!(e.core.active_model_id(), OLD);
    assert_eq!(e.core.scan_model_id(), OLD, "scans wait for the download");
}

#[test]
fn queries_are_only_ranked_against_their_own_model() {
    let e = env();
    let root = e.add_root();
    e.loose_track(root, "a.wav", b"aaaa", 0);
    e.load_index();
    let active = e.core.active_model_id();
    assert!(
        e.core
            .search_model_vector(&active, &query(0), &FiltersDto::default(), None, None)
            .is_ok()
    );
    assert!(matches!(
        e.core.search_model_vector(
            "another-model",
            &query(0),
            &FiltersDto::default(),
            None,
            None
        ),
        Err(AppError::EngineLoading)
    ));
    // A search made before a swap cannot be scored against the new vectors.
    let response = e
        .core
        .search_vector(&query(0), &FiltersDto::default(), None, None)
        .unwrap();
    let audio = response.rows[0].audio_id;
    assert!(
        e.core
            .window_scores(response.search_id, audio, None)
            .unwrap()
            .is_some()
    );
    for recent in lock(&e.core.recent).iter_mut() {
        recent.model = "another-model".to_owned();
    }
    assert!(matches!(
        e.core.window_scores(response.search_id, audio, None),
        Err(AppError::StaleSearch)
    ));
}

#[test]
fn vectors_of_models_no_longer_in_use_are_purged() {
    let e = env_with(Some(two_models()), |store| {
        old_library(store);
        store
            .replace_embeddings(
                AudioId(1),
                "ghost",
                &[WindowEmbedding::from_f32(0.0, &unit(1))],
            )
            .unwrap();
    });
    e.core.purge_stale_vectors();
    let store = e.core.side_store().unwrap();
    assert_eq!(store.embedding_models().unwrap(), vec![OLD.to_owned()]);
}

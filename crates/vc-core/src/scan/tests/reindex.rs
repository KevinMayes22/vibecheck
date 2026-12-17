//! VC-21: re-indexing to a second (fake) model, its interruption and resume, the swap, and the rules re-plan.

use super::*;
use crate::models::Manifest;
use crate::reindex::{ActiveInit, IndexStatus, RULES_VERSION, init_active_model};
use crate::search::SearchError;
use crate::store::ModelRef;

const NEW_MODEL: &str = "fake-model-v2";

/// The compiled manifest plus a second model `id`, made the default (a new revision ships as a new entry).
fn manifest_with_update(id: &str) -> Manifest {
    let mut manifest = Manifest::compiled().unwrap();
    let mut old = manifest.models[0].clone();
    old.id = MODEL.to_owned();
    old.revision = "r1".to_owned();
    let mut new = old.clone();
    new.id = id.to_owned();
    new.revision = "r2".to_owned();
    manifest.models = vec![old, new];
    manifest.default_model = id.to_owned();
    manifest
}

fn status(lib: &Lib, manifest: &Manifest) -> IndexStatus {
    IndexStatus::read(
        &lib.store(),
        manifest,
        true,
        &[lib.root].into_iter().collect(),
    )
    .unwrap()
}

/// `(audio, windows)` with vectors for `model`, from the store.
fn counts(store: &Store, model: &str) -> (usize, usize) {
    let m = store.load_embedding_matrix(model).unwrap();
    let audio: HashSet<AudioId> = m.audio_ids.iter().copied().collect();
    (audio.len(), m.rows())
}

#[test]
fn reindex_to_a_new_model_never_mixes_resumes_and_swaps_atomically() {
    let lib = Lib::new();
    mixed(&lib);
    completed(&lib.scan());
    let store = lib.store();
    let manifest = manifest_with_update(NEW_MODEL);
    store.set_active_model(&ModelRef::new(MODEL, "r1")).unwrap();
    let (old_audio, old_windows) = counts(&store, MODEL);
    assert!(old_audio > 0);

    // The update is offered; accepting it makes it the target and scans embed with it.
    let st = status(&lib, &manifest);
    assert_eq!(st.offer, Some(ModelRef::new(NEW_MODEL, "r2")));
    assert!(
        st.roots_to_scan().is_empty(),
        "nothing to do before the update is accepted"
    );
    store
        .set_target_model(Some(&ModelRef::new(NEW_MODEL, "r2")))
        .unwrap();
    let st = status(&lib, &manifest);
    assert_eq!(st.offer, None);
    assert_eq!(st.scan_model, NEW_MODEL);
    assert_eq!(st.roots_to_scan(), vec![lib.root]);
    assert!(!st.target_complete(true));
    // Not downloaded yet: scans keep using the active model.
    let not_ready =
        IndexStatus::read(&store, &manifest, false, &[lib.root].into_iter().collect()).unwrap();
    assert_eq!(not_ready.scan_model, MODEL);
    assert!(not_ready.roots_to_scan().is_empty());

    // Interrupted re-index: some tracks get vectors for the new model, the root is not done.
    let flag = Arc::new(AtomicBool::new(false));
    lib.use_model(NEW_MODEL, Some((1, Arc::clone(&flag))));
    let before = lib.windows_embedded();
    let r = lib.scan_with(&flag);
    assert_eq!(r.outcome, ScanOutcome::Cancelled);
    let partial = lib.windows_embedded() - before;
    assert!(partial > 0);
    let (_, new_windows) = counts(&store, NEW_MODEL);
    assert!(
        new_windows < old_windows,
        "the cancel stopped the re-index early"
    );
    let st = status(&lib, &manifest);
    assert!(!st.roots[0].reindexed);
    assert!(st.roots[0].tracks_left > 0);
    assert_eq!(st.roots_to_scan(), vec![lib.root]);

    // Search never saw the new vectors: the live index is exactly the old model's.
    assert_eq!(lib.index().model_id(), MODEL);
    assert_eq!(lib.index().read().window_count(), old_windows);
    lib.assert_index_fresh();

    // Resume: only what is still missing is embedded; the old vectors are untouched.
    lib.use_model(NEW_MODEL, None);
    let before = lib.windows_embedded();
    completed(&lib.scan());
    let resumed = lib.windows_embedded() - before;
    assert_eq!(
        new_windows + resumed,
        old_windows,
        "resume embeds only the rest"
    );
    assert_eq!(counts(&store, NEW_MODEL), (old_audio, old_windows));
    assert_eq!(counts(&store, MODEL), (old_audio, old_windows));
    lib.assert_index_fresh();
    let st = status(&lib, &manifest);
    assert!(st.roots[0].reindexed);
    assert_eq!(st.roots[0].tracks_left, 0);
    assert!(st.target_complete(true));
    assert!(st.roots_to_scan().is_empty());

    // Same audio, different vectors per model (the fake rotates the new model's rows).
    let some_audio = store.load_embedding_matrix(MODEL).unwrap().audio_ids[0];
    assert_ne!(
        store.embedding_windows(some_audio, MODEL).unwrap(),
        store.embedding_windows(some_audio, NEW_MODEL).unwrap()
    );

    // Swap: refused by a failing install (old index stays), then done in one go.
    let index = lib.index();
    let err = index.reload_with(&store, NEW_MODEL, WindowConfig::default(), || {
        Err::<(), _>(SearchError::EmptyQuery)
    });
    assert!(err.is_err());
    assert_eq!(index.model_id(), MODEL);
    index
        .reload_with(&store, NEW_MODEL, WindowConfig::default(), || {
            Ok(store.swap_active_model(&ModelRef::new(NEW_MODEL, "r2"))?)
        })
        .unwrap();
    assert_eq!(index.model_id(), NEW_MODEL);
    assert_eq!(index.read().window_count(), old_windows);
    assert_eq!(
        store.active_model().unwrap(),
        Some(ModelRef::new(NEW_MODEL, "r2"))
    );
    assert_eq!(store.target_model().unwrap(), None);
    // A query embedded by the old text encoder is refused by the new index.
    assert!(matches!(
        index.read().ensure_model(MODEL),
        Err(SearchError::ModelMismatch { .. })
    ));
    index.read().ensure_model(NEW_MODEL).unwrap();

    // Old vectors go; the next scan finds nothing to embed.
    let removed = store.delete_embeddings_except(&[NEW_MODEL]).unwrap();
    assert_eq!(removed, old_windows);
    assert_eq!(
        store.embedding_models().unwrap(),
        vec![NEW_MODEL.to_owned()]
    );
    let before = lib.windows_embedded();
    completed(&lib.scan());
    assert_eq!(lib.windows_embedded(), before);
    let st = status(&lib, &manifest);
    assert_eq!(st.active.id, NEW_MODEL);
    assert_eq!(st.offer, None);
    assert!(st.roots_to_scan().is_empty());
}

#[test]
fn searchers_see_one_model_or_the_other_during_a_swap() {
    let lib = Lib::new();
    mixed(&lib);
    completed(&lib.scan());
    lib.use_model(NEW_MODEL, None);
    completed(&lib.scan());
    let store = lib.store();
    let (_, windows) = counts(&store, MODEL);
    let index = lib.index();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let mut seen = HashSet::new();
                while !stop.load(Ordering::SeqCst) {
                    let ix = index.read();
                    // Every snapshot is a whole index of one model: all its vectors, none of the other's.
                    assert_eq!(ix.window_count(), windows);
                    ix.ensure_model(ix.model_id()).unwrap();
                    seen.insert(ix.model_id().to_owned());
                }
                seen
            });
        }
        for model in [NEW_MODEL, MODEL, NEW_MODEL] {
            index
                .reload_with(&store, model, WindowConfig::default(), || Ok(()))
                .unwrap();
            assert_eq!(index.model_id(), model);
        }
        stop.store(true, Ordering::SeqCst);
    });
}

#[test]
fn active_model_is_recorded_for_old_libraries_and_skipped_when_nothing_was_indexed() {
    let lib = Lib::new();
    let store = lib.store();
    let manifest = manifest_with_update(NEW_MODEL);
    // A library from before VC-21 has no active model: the default is recorded.
    let (active, what) = init_active_model(&store, &manifest).unwrap();
    assert_eq!(active, ModelRef::new(NEW_MODEL, "r2"));
    assert_eq!(what, ActiveInit::Recorded);
    // An old model with nothing indexed is replaced without a re-index.
    store.set_active_model(&ModelRef::new(MODEL, "r1")).unwrap();
    store
        .set_target_model(Some(&ModelRef::new("abandoned", "r0")))
        .unwrap();
    let (active, what) = init_active_model(&store, &manifest).unwrap();
    assert_eq!(active.id, NEW_MODEL);
    assert!(matches!(what, ActiveInit::Switched { .. }));
    assert_eq!(store.target_model().unwrap(), None);
    // With vectors it stays, and the update is offered.
    store.set_active_model(&ModelRef::new(MODEL, "r1")).unwrap();
    mixed(&lib);
    completed(&lib.scan());
    let (active, what) = init_active_model(&store, &manifest).unwrap();
    assert_eq!(active.id, MODEL);
    assert_eq!(what, ActiveInit::Kept);
    assert_eq!(
        status(&lib, &manifest).offer.map(|m| m.id),
        Some(NEW_MODEL.into())
    );
}

#[test]
fn offline_root_is_reindexed_when_it_reconnects() {
    let lib = Lib::new();
    mixed(&lib);
    completed(&lib.scan());
    let store = lib.store();
    let manifest = manifest_with_update(NEW_MODEL);
    store.set_active_model(&ModelRef::new(MODEL, "r1")).unwrap();
    store
        .set_target_model(Some(&ModelRef::new(NEW_MODEL, "r2")))
        .unwrap();
    lib.use_model(NEW_MODEL, None);

    // Offline: the scan changes nothing; only "switch now" is possible, the root waits.
    lib.fake.unplug(&lib.key);
    assert_eq!(lib.scan().outcome, ScanOutcome::Offline);
    let offline = IndexStatus::read(&store, &manifest, true, &HashSet::new()).unwrap();
    assert!(offline.roots_to_scan().is_empty());
    assert!(!offline.target_complete(true));
    assert!(
        offline.online_complete(true),
        "no online root is left to wait for"
    );
    assert_eq!(offline.offline_pending(), vec![lib.root]);

    // "Switch now": the swap goes ahead; the offline root's tracks have no vectors for it (hidden from search).
    store
        .swap_active_model(&ModelRef::new(NEW_MODEL, "r2"))
        .unwrap();
    store.delete_embeddings_except(&[NEW_MODEL]).unwrap();
    assert_eq!(counts(&store, NEW_MODEL), (0, 0));

    // Reconnected: the root is listed for a scan with the (now active) model, which re-indexes it.
    lib.fake.plug(
        &lib.key,
        &[&lib.root_dir.parent().unwrap().to_string_lossy()],
    );
    let st = status(&lib, &manifest);
    assert_eq!(st.scan_model, NEW_MODEL);
    assert_eq!(st.roots_to_scan(), vec![lib.root]);
    completed(&lib.scan());
    assert!(counts(&store, NEW_MODEL).0 > 0);
    assert!(status(&lib, &manifest).roots_to_scan().is_empty());
}

#[test]
fn rules_version_bump_replans_kinds_without_re_embedding() {
    let lib = Lib::new();
    // Short files under a `Music` folder / zip are Music by the VC-11 rule (they would be SFX by duration).
    lib.write("Music Stingers/Logo Hit.wav", &sine(440.0, 2.0));
    lib.zip(
        "Zips/Game Music.zip",
        vec![Item::File("Jingles/Win Jingle.wav", sine(660.0, 2.0))],
    );
    completed(&lib.scan());
    let store = lib.store();
    let kinds = |store: &Store| -> Vec<(String, TrackKind)> {
        let mut k: Vec<_> = store
            .list_groups()
            .unwrap()
            .into_iter()
            .map(|g| (g.name, g.kind))
            .collect();
        k.sort();
        k
    };
    assert_eq!(
        kinds(&store),
        vec![
            ("Logo Hit".to_owned(), TrackKind::Music),
            ("Win Jingle".to_owned(), TrackKind::Music)
        ]
    );
    let state = store.root_index_state(lib.root).unwrap().unwrap();
    assert_eq!(
        (state.model_id.as_str(), state.rules_version),
        (MODEL, RULES_VERSION)
    );

    // A library grouped by the old rules (kind by duration only) and recorded with an older rules version.
    store
        .conn()
        .execute_batch("UPDATE groups SET kind = 'sfx'")
        .unwrap();
    store
        .set_root_indexed(lib.root, MODEL, RULES_VERSION - 1, 1)
        .unwrap();
    let manifest = manifest_with_update(MODEL);
    assert_eq!(status(&lib, &manifest).roots_to_scan(), vec![lib.root]);

    let before = lib.windows_embedded();
    let r = lib.scan();
    completed(&r);
    assert_eq!(lib.windows_embedded(), before, "a re-plan embeds nothing");
    assert_eq!(
        r.progress.zips_opened, 1,
        "the unchanged zip was re-planned too"
    );
    assert!(kinds(&store).iter().all(|(_, k)| *k == TrackKind::Music));
    assert_eq!(
        store
            .root_index_state(lib.root)
            .unwrap()
            .unwrap()
            .rules_version,
        RULES_VERSION
    );
    lib.assert_index_fresh();
    assert!(status(&lib, &manifest).roots_to_scan().is_empty());

    // Done: the next scan skips again. A root with no recorded state (pre-VC-21 library) re-plans once.
    let r = lib.scan();
    assert_eq!((r.progress.zips_opened, r.progress.zips_skipped), (0, 1));
    store
        .conn()
        .execute_batch("DELETE FROM root_index")
        .unwrap();
    assert_eq!(lib.scan().progress.zips_opened, 1);
    assert_eq!(lib.windows_embedded(), before);
}

use half::f16;
use rusqlite::params;

use super::*;

const MODEL: &str = "test-model";

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

fn volume(s: &Store, guid: &str) -> VolumeId {
    s.upsert_volume(guid, Some("1234"), "Drive", 1).unwrap()
}

fn root(s: &Store, vol: VolumeId, rel: &str) -> RootId {
    s.add_root(vol, rel, &format!("E:\\{rel}"), 1)
        .unwrap()
        .root_id
}

fn audio(s: &Store, size: i64, crc32: u32) -> AudioId {
    s.upsert_audio(&AudioSpec {
        size,
        crc32,
        ..AudioSpec::default()
    })
    .unwrap()
}

fn loose(rel: &str) -> LocationSource {
    LocationSource::Loose {
        rel_path: rel.to_owned(),
    }
}

fn entry(container_id: ContainerId, path: &str) -> LocationSource {
    LocationSource::Entry {
        container_id,
        entry_path: path.to_owned(),
    }
}

fn zip(s: &Store, root: RootId, rel: &str, gen_: Generation) -> ContainerId {
    s.ensure_container(
        root,
        &ContainerSource::OnDisk {
            rel_path: rel.to_owned(),
        },
        gen_,
    )
    .unwrap()
    .id
}

fn vector(seed: f32) -> Vec<f32> {
    (0..EMBEDDING_DIM)
        .map(|i| (seed + i as f32 * 0.01).sin())
        .collect()
}

fn embed(s: &Store, audio: AudioId, seed: f32) {
    let windows = [
        WindowEmbedding::from_f32(0.0, &vector(seed)),
        WindowEmbedding::from_f32(10.0, &vector(seed + 1.0)),
    ];
    s.replace_embeddings(audio, MODEL, &windows).unwrap();
}

fn single(audio: AudioId, name: &str) -> GroupSpec {
    GroupSpec {
        group_type: GroupType::Single,
        pack: "Pack".into(),
        name: name.into(),
        kind: TrackKind::Sfx,
        main_audio_id: None,
        source: None,
        members: vec![GroupMemberSpec {
            audio_id: audio,
            label: name.into(),
            sort: 0,
            embedded: true,
        }],
    }
}

fn song(main: AudioId, versions: &[AudioId]) -> GroupSpec {
    let mut members = vec![GroupMemberSpec {
        audio_id: main,
        label: "Main".into(),
        sort: 0,
        embedded: true,
    }];
    for (i, v) in versions.iter().enumerate() {
        members.push(GroupMemberSpec {
            audio_id: *v,
            label: format!("Intensity {}", i + 1),
            sort: i as i64 + 1,
            embedded: false,
        });
    }
    GroupSpec {
        group_type: GroupType::Song,
        pack: "Ovani Pack".into(),
        name: "Song".into(),
        kind: TrackKind::Music,
        main_audio_id: Some(main),
        source: None,
        members,
    }
}

fn takes(audios: &[AudioId]) -> GroupSpec {
    GroupSpec {
        group_type: GroupType::Takes,
        pack: "SFX".into(),
        name: "Sword Combo".into(),
        kind: TrackKind::Sfx,
        main_audio_id: None,
        source: None,
        members: audios
            .iter()
            .enumerate()
            .map(|(i, a)| GroupMemberSpec {
                audio_id: *a,
                label: ((b'A' + i as u8) as char).to_string(),
                sort: i as i64,
                embedded: true,
            })
            .collect(),
    }
}

// ---- migrations ----------------------------------------------------------------------------

#[test]
fn migrates_from_empty_and_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    {
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), migrations::latest_version());
        let mode: String = s
            .conn()
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        let fk: i64 = s
            .conn()
            .pragma_query_value(None, "foreign_keys", |r| r.get(0))
            .unwrap();
        assert_eq!(fk, 1);
        s.set_meta("k", "v").unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version().unwrap(), migrations::latest_version());
    assert_eq!(s.get_meta("k").unwrap().as_deref(), Some("v"));
}

#[test]
fn rejects_database_from_newer_app() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    drop(Store::open(&path).unwrap());
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", 99).unwrap();
    drop(conn);
    match Store::open(&path) {
        Err(StoreError::SchemaTooNew { found: 99, .. }) => {}
        other => panic!("expected SchemaTooNew, got {:?}", other.err()),
    }
}

// ---- vectors -------------------------------------------------------------------------------

#[test]
fn vectors_round_trip_bit_exact_little_endian() {
    let s = store();
    let a = audio(&s, 100, 1);
    let mut v: Vec<f16> = vec![f16::ZERO; EMBEDDING_DIM];
    v[0] = f16::from_f32(1.0);
    v[1] = f16::from_f32(-2.5);
    v[2] = f16::MAX;
    v[3] = f16::MIN_POSITIVE_SUBNORMAL;
    v[EMBEDDING_DIM - 1] = f16::from_f32(0.333);
    let w = WindowEmbedding {
        start_sec: 12.5,
        vector: v.clone(),
    };
    s.replace_embeddings(a, MODEL, std::slice::from_ref(&w))
        .unwrap();

    let back = s.embedding_windows(a, MODEL).unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].start_sec, 12.5);
    for (x, y) in back[0].vector.iter().zip(&v) {
        assert_eq!(x.to_bits(), y.to_bits());
    }

    let blob: Vec<u8> = s
        .conn()
        .query_row("SELECT vector FROM embeddings", [], |r| r.get(0))
        .unwrap();
    assert_eq!(blob.len(), EMBEDDING_DIM * 2);
    assert_eq!(&blob[0..2], &[0x00, 0x3C]); // 1.0 = 0x3C00, low byte first
}

#[test]
fn embedding_dimension_is_validated_and_windows_replace() {
    let s = store();
    let a = audio(&s, 100, 1);
    let bad = WindowEmbedding::from_f32(0.0, &[0.0; 7]);
    assert!(matches!(
        s.replace_embeddings(a, MODEL, &[bad]),
        Err(StoreError::Invalid(_))
    ));
    embed(&s, a, 0.0);
    assert_eq!(s.embedding_windows(a, MODEL).unwrap().len(), 2);
    s.replace_embeddings(a, MODEL, &[WindowEmbedding::from_f32(0.0, &vector(5.0))])
        .unwrap();
    assert_eq!(s.embedding_windows(a, MODEL).unwrap().len(), 1);
    // A failed replace leaves the previous vectors alone.
    let bad = WindowEmbedding::from_f32(0.0, &[0.0; 7]);
    assert!(s.replace_embeddings(a, MODEL, &[bad]).is_err());
    assert_eq!(s.embedding_windows(a, MODEL).unwrap().len(), 1);
}

#[test]
fn models_are_kept_apart_and_matrix_loads_one_model() {
    let s = store();
    let a = audio(&s, 100, 1);
    let b = audio(&s, 200, 2);
    embed(&s, a, 0.0);
    embed(&s, b, 3.0);
    s.replace_embeddings(a, "other", &[WindowEmbedding::from_f32(0.0, &vector(9.0))])
        .unwrap();

    let m = s.load_embedding_matrix(MODEL).unwrap();
    assert_eq!(m.rows(), 4);
    assert_eq!(m.dim, EMBEDDING_DIM);
    assert_eq!(m.data.len(), 4 * EMBEDDING_DIM);
    assert_eq!(m.start_secs.len(), 4);
    let row = (0..m.rows())
        .find(|i| m.audio_ids[*i] == b && m.window_idx[*i] == 1)
        .unwrap();
    assert_eq!(m.start_secs[row], 10.0);
    let expected = f16::from_f32(vector(4.0)[0]);
    assert_eq!(m.data[row * EMBEDDING_DIM], expected);

    assert_eq!(s.load_embedding_matrix("other").unwrap().rows(), 1);
    assert_eq!(s.load_embedding_matrix("nope").unwrap().rows(), 0);
    assert_eq!(s.delete_model_embeddings("other").unwrap(), 1);
    assert!(!s.has_embeddings(a, "other").unwrap());
    assert!(s.has_embeddings(a, MODEL).unwrap());
}

#[test]
fn audio_missing_embeddings_lists_only_embedded_members() {
    let s = store();
    let main = audio(&s, 1, 1);
    let version = audio(&s, 2, 2);
    s.upsert_group(&song(main, &[version])).unwrap();
    assert_eq!(s.audio_missing_embeddings(MODEL).unwrap(), vec![main]);
    embed(&s, main, 0.0);
    assert!(s.audio_missing_embeddings(MODEL).unwrap().is_empty());
}

// ---- audio / locations ---------------------------------------------------------------------

#[test]
fn same_audio_in_two_locations_is_stored_once() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g = s.begin_generation().unwrap();
    let a1 = audio(&s, 5000, 0xDEADBEEF);
    let a2 = audio(&s, 5000, 0xDEADBEEF);
    assert_eq!(a1, a2);
    assert_eq!(s.count_audio().unwrap(), 1);

    let z = zip(&s, r, "pack.zip", g);
    s.upsert_location(a1, r, &loose("Extracted/a.wav"), 5000, 10, g)
        .unwrap();
    s.upsert_location(a2, r, &entry(z, "pack/a.wav"), 5000, 11, g)
        .unwrap();
    assert_eq!(s.locations_for_audio(a1).unwrap().len(), 2);
    assert_eq!(s.count_audio().unwrap(), 1);
    assert_eq!(s.find_audio(5000, 0xDEADBEEF).unwrap().unwrap().id, a1);
    assert!(s.find_audio(5000, 1).unwrap().is_none());
}

#[test]
fn removing_a_location_keeps_audio_until_the_last_one() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g = s.begin_generation().unwrap();
    let a = audio(&s, 5000, 7);
    let l1 = s
        .upsert_location(a, r, &loose("a.wav"), 5000, 1, g)
        .unwrap();
    let l2 = s
        .upsert_location(a, r, &loose("copy/a.wav"), 5000, 1, g)
        .unwrap();
    embed(&s, a, 1.0);
    let gid = s.upsert_group(&single(a, "a")).unwrap();
    s.star_group(gid, 5).unwrap();

    let report = s.remove_location(l1).unwrap();
    assert_eq!(
        report,
        GcReport {
            touched_audio_ids: vec![a],
            ..GcReport::default()
        },
        "the surviving audio lost a location"
    );
    assert!(s.get_audio(a).unwrap().is_some());
    assert!(s.has_embeddings(a, MODEL).unwrap());
    assert!(s.get_group(gid).unwrap().is_some());

    let report = s.remove_location(l2).unwrap();
    assert_eq!(report.audio_deleted, 1);
    assert_eq!(report.groups_deleted, 1);
    assert!(s.get_audio(a).unwrap().is_none());
    assert!(!s.has_embeddings(a, MODEL).unwrap());
    assert_eq!(s.load_embedding_matrix(MODEL).unwrap().rows(), 0);
    assert!(s.get_group(gid).unwrap().is_none());
    assert!(!s.is_starred(gid).unwrap());
    // Removing something already gone is a no-op.
    assert_eq!(s.remove_location(l2).unwrap(), GcReport::default());
}

#[test]
fn repointing_a_location_leaves_the_old_audio_to_prune() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g1 = s.begin_generation().unwrap();
    let old = audio(&s, 1, 1);
    let new = audio(&s, 2, 2);
    let l1 = s
        .upsert_location(old, r, &loose("a.wav"), 1, 1, g1)
        .unwrap();
    let g = s.begin_generation().unwrap();
    let l2 = s.upsert_location(new, r, &loose("a.wav"), 2, 2, g).unwrap();
    assert_eq!(l1, l2);
    assert_eq!(s.get_location(l1).unwrap().unwrap().audio_id, new);
    // Not collected yet: the content may merely have moved to a path scanned later.
    assert!(s.get_audio(old).unwrap().is_some());

    s.finish_root_scan(r, g).unwrap();
    let report = s.prune_unseen(r, g, RootAvailability::Available).unwrap();
    assert_eq!(report.gc.audio_deleted, 1);
    assert_eq!(report.gc.audio_ids, vec![old]);
    assert!(s.get_audio(old).unwrap().is_none());
    assert!(s.get_audio(new).unwrap().is_some());
}

#[test]
fn content_swapping_paths_in_one_pass_keeps_vectors_group_and_star() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g1 = s.begin_generation().unwrap();
    let x = audio(&s, 1, 1);
    s.upsert_location(x, r, &loose("a.wav"), 1, 1, g1).unwrap();
    embed(&s, x, 1.0);
    let group = s.upsert_group(&single(x, "x")).unwrap();
    s.star_group(group, 7).unwrap();

    // Next scan: a.wav now holds new content, X moved to c.wav which is visited later.
    let g2 = s.begin_generation().unwrap();
    let z = audio(&s, 3, 3);
    s.upsert_location(z, r, &loose("a.wav"), 3, 2, g2).unwrap();
    let (x_again, _) = s
        .record_track(
            &AudioSpec {
                size: 1,
                crc32: 1,
                ..AudioSpec::default()
            },
            r,
            &loose("c.wav"),
            1,
            2,
            g2,
        )
        .unwrap();
    assert_eq!(x_again, x);
    s.finish_root_scan(r, g2).unwrap();
    let report = s.prune_unseen(r, g2, RootAvailability::Available).unwrap();
    assert_eq!(report.gc, GcReport::default());
    assert!(s.has_embeddings(x, MODEL).unwrap());
    assert_eq!(s.group_of_audio(x).unwrap(), Some(group));
    assert!(s.is_starred(group).unwrap());
}

#[test]
fn audio_metadata_is_merged_not_erased() {
    let s = store();
    let id = s
        .upsert_audio(&AudioSpec {
            size: 9,
            crc32: 9,
            title: Some("Title".into()),
            ..AudioSpec::default()
        })
        .unwrap();
    s.upsert_audio(&AudioSpec {
        size: 9,
        crc32: 9,
        duration_sec: Some(3.5),
        ..AudioSpec::default()
    })
    .unwrap();
    let a = s.get_audio(id).unwrap().unwrap();
    assert_eq!(a.spec.title.as_deref(), Some("Title"));
    assert_eq!(a.spec.duration_sec, Some(3.5));
}

#[test]
fn preferred_location_orders_online_then_loose_zip_nested() {
    let s = store();
    let v_on = volume(&s, "on");
    let v_off = volume(&s, "off");
    let r_on = root(&s, v_on, "Music");
    let r_off = root(&s, v_off, "Music");
    let g = s.begin_generation().unwrap();
    let a = audio(&s, 1, 1);

    let z_on = zip(&s, r_on, "pack.zip", g);
    let inner = s
        .ensure_container(
            r_on,
            &ContainerSource::Inner {
                parent: z_on,
                entry_path: "inner.zip".into(),
            },
            g,
        )
        .unwrap()
        .id;
    let nested = s
        .upsert_location(a, r_on, &entry(inner, "x.wav"), 1, 1, g)
        .unwrap();
    let online = |v: VolumeId| v == v_on;
    assert_eq!(s.preferred_location(a, online).unwrap().unwrap().id, nested);
    assert_eq!(
        s.get_location(nested).unwrap().unwrap().kind,
        LocationKind::Nested
    );

    let in_zip = s
        .upsert_location(a, r_on, &entry(z_on, "x.wav"), 1, 1, g)
        .unwrap();
    let kind = s.get_location(in_zip).unwrap().unwrap().kind;
    assert_eq!(kind, LocationKind::Zip);
    assert_eq!(s.preferred_location(a, online).unwrap().unwrap().id, in_zip);

    let l_on = s
        .upsert_location(a, r_on, &loose("x.wav"), 1, 1, g)
        .unwrap();
    assert_eq!(s.preferred_location(a, online).unwrap().unwrap().id, l_on);

    // A loose file on an offline volume loses to any online location...
    let l_off = s
        .upsert_location(a, r_off, &loose("x.wav"), 1, 1, g)
        .unwrap();
    assert_eq!(s.preferred_location(a, online).unwrap().unwrap().id, l_on);
    // ...but is chosen when nothing is online.
    assert_eq!(
        s.preferred_location(a, |_| false).unwrap().unwrap().id,
        l_on
    );
    assert_eq!(
        s.preferred_location(a, |vol| vol == v_off)
            .unwrap()
            .unwrap()
            .id,
        l_off
    );
    assert!(
        s.preferred_location(AudioId(9999), online)
            .unwrap()
            .is_none()
    );
}

#[test]
fn nesting_deeper_than_one_level_and_cross_root_use_are_rejected() {
    let s = store();
    let v = volume(&s, "g1");
    let r1 = root(&s, v, "A");
    let r2 = root(&s, v, "B");
    let g = s.begin_generation().unwrap();
    let outer = zip(&s, r1, "p.zip", g);
    let inner = s
        .ensure_container(
            r1,
            &ContainerSource::Inner {
                parent: outer,
                entry_path: "i.zip".into(),
            },
            g,
        )
        .unwrap()
        .id;
    let deeper = s.ensure_container(
        r1,
        &ContainerSource::Inner {
            parent: inner,
            entry_path: "d.zip".into(),
        },
        g,
    );
    assert!(matches!(deeper, Err(StoreError::Invalid(_))));
    let a = audio(&s, 1, 1);
    assert!(matches!(
        s.upsert_location(a, r2, &entry(outer, "x.wav"), 1, 1, g),
        Err(StoreError::Invalid(_))
    ));
}

// ---- containers ----------------------------------------------------------------------------

#[test]
fn container_stat_is_only_recorded_when_completed() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g1 = s.begin_generation().unwrap();
    let c = s
        .ensure_container(
            r,
            &ContainerSource::OnDisk {
                rel_path: "p.zip".into(),
            },
            g1,
        )
        .unwrap();
    assert!(!c.is_unchanged(100, 5)); // never completed: must be scanned
    s.complete_container(c.id, 100, 5).unwrap();
    let g2 = s.begin_generation().unwrap();
    let again = zip(&s, r, "P.zip".replace('P', "p").as_str(), g2);
    assert_eq!(again, c.id);
    let c = s.get_container(c.id).unwrap().unwrap();
    assert!(c.is_unchanged(100, 5));
    assert!(!c.is_unchanged(101, 5));
    assert!(!c.is_unchanged(100, 6));
}

// ---- roots ---------------------------------------------------------------------------------

#[test]
fn child_and_duplicate_roots_are_rejected() {
    let s = store();
    let v = volume(&s, "g1");
    let other = volume(&s, "g2");
    s.add_root(v, "Music", "E:\\Music", 1).unwrap();
    for path in ["Music", "music", "Music\\Ovani", "MUSIC/a/b/"] {
        match s.add_root(v, path, "E:\\x", 1) {
            Err(StoreError::RootCovered { existing }) => assert_eq!(existing, "E:\\Music"),
            other => panic!("{path}: expected RootCovered, got {other:?}"),
        }
    }
    // Sibling with a shared name prefix is not covered, nor is the same path on another volume.
    s.add_root(v, "Music2", "E:\\Music2", 1).unwrap();
    s.add_root(other, "Music", "F:\\Music", 1).unwrap();
    assert!(matches!(
        s.add_root(v, "../x", "E:\\x", 1),
        Err(StoreError::Invalid(_))
    ));
    assert_eq!(s.list_roots().unwrap().len(), 3);
}

#[test]
fn adding_a_parent_absorbs_children_keeping_embeddings_and_stars() {
    let s = store();
    let v = volume(&s, "g1");
    let ovani = root(&s, v, "Music/Ovani");
    let sfx = root(&s, v, "Music/SFX");
    let unrelated = root(&s, v, "Other");
    let g = s.begin_generation().unwrap();

    let z = zip(&s, ovani, "Pack.zip", g);
    s.complete_container(z, 100, 5).unwrap();
    let a_loose = audio(&s, 1, 1);
    let a_zip = audio(&s, 2, 2);
    let a_sfx = audio(&s, 3, 3);
    let a_other = audio(&s, 4, 4);
    s.upsert_location(a_loose, ovani, &loose("Extracted/Song/Main.wav"), 1, 1, g)
        .unwrap();
    let loc_zip = s
        .upsert_location(a_zip, ovani, &entry(z, "Song/Main.wav"), 2, 2, g)
        .unwrap();
    s.upsert_location(a_sfx, sfx, &loose("Hits/hit.wav"), 3, 3, g)
        .unwrap();
    s.upsert_location(a_other, unrelated, &loose("x.wav"), 4, 4, g)
        .unwrap();
    s.add_scan_error(ovani, "Pack.zip > bad.wav", "decode failed", 7)
        .unwrap();
    for (a, seed) in [(a_loose, 1.0), (a_zip, 2.0), (a_sfx, 3.0)] {
        embed(&s, a, seed);
    }
    let group = s.upsert_group(&song(a_loose, &[])).unwrap();
    s.star_group(group, 9).unwrap();
    let before = s.load_embedding_matrix(MODEL).unwrap().rows();

    let out = s.add_root(v, "Music", "E:\\Music", 2).unwrap();
    assert_eq!(out.absorbed, vec![ovani, sfx]);
    let new_root = out.root_id;

    let roots: Vec<_> = s.list_roots().unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(roots, vec![unrelated, new_root]);
    assert_eq!(s.get_root(new_root).unwrap().unwrap().last_scanned_at, None);

    let l = s
        .find_loose_location(new_root, "Ovani/Extracted/Song/Main.wav")
        .unwrap()
        .unwrap();
    assert_eq!(l.audio_id, a_loose);
    assert!(
        s.find_loose_location(new_root, "Hits/hit.wav")
            .unwrap()
            .is_none()
    );
    assert!(
        s.find_loose_location(new_root, "SFX/Hits/hit.wav")
            .unwrap()
            .is_some()
    );
    let moved = s.get_location(loc_zip).unwrap().unwrap();
    assert_eq!(moved.root_id, new_root);
    assert_eq!(moved.entry_path.as_deref(), Some("Song/Main.wav"));
    let c = s.get_container(z).unwrap().unwrap();
    assert_eq!(c.root_id, new_root);
    assert_eq!(
        c.source,
        ContainerSource::OnDisk {
            rel_path: "Ovani/Pack.zip".into()
        }
    );
    assert!(c.is_unchanged(100, 5)); // a completed zip stays skippable
    assert_eq!(s.list_scan_errors(new_root).unwrap().len(), 1);

    assert_eq!(s.load_embedding_matrix(MODEL).unwrap().rows(), before);
    assert!(s.is_starred(group).unwrap());
    assert_eq!(s.count_audio().unwrap(), 4);
    assert_eq!(s.count_locations(new_root).unwrap(), 3);
}

#[test]
fn absorbing_into_a_volume_top_root_prefixes_the_old_root_path() {
    let s = store();
    let v = volume(&s, "g1");
    let child = root(&s, v, "Lib");
    let g = s.begin_generation().unwrap();
    let a = audio(&s, 1, 1);
    s.upsert_location(a, child, &loose("a.wav"), 1, 1, g)
        .unwrap();
    let out = s.add_root(v, "", "E:\\", 2).unwrap();
    assert!(
        s.find_loose_location(out.root_id, "Lib/a.wav")
            .unwrap()
            .is_some()
    );
}

#[test]
fn removing_a_root_cascades_but_keeps_audio_still_referenced_elsewhere() {
    let s = store();
    let v = volume(&s, "g1");
    let r1 = root(&s, v, "A");
    let r2 = root(&s, v, "B");
    let g = s.begin_generation().unwrap();
    let shared = audio(&s, 1, 1);
    let only_a = audio(&s, 2, 2);
    let z = zip(&s, r1, "p.zip", g);
    s.upsert_location(shared, r1, &loose("s.wav"), 1, 1, g)
        .unwrap();
    s.upsert_location(shared, r2, &loose("s.wav"), 1, 1, g)
        .unwrap();
    s.upsert_location(only_a, r1, &entry(z, "x.wav"), 2, 1, g)
        .unwrap();
    s.add_scan_error(r1, "p.zip", "bad", 1).unwrap();
    embed(&s, shared, 1.0);
    embed(&s, only_a, 2.0);
    let gs = s.upsert_group(&single(shared, "s")).unwrap();
    let ga = s.upsert_group(&single(only_a, "x")).unwrap();
    s.star_group(gs, 1).unwrap();
    s.star_group(ga, 1).unwrap();

    let report = s.remove_root(r1).unwrap();
    assert_eq!(report.audio_deleted, 1);
    assert_eq!(report.groups_deleted, 1);
    assert!(s.get_container(z).unwrap().is_none());
    assert!(s.list_scan_errors(r1).unwrap().is_empty());
    assert!(s.get_audio(only_a).unwrap().is_none());
    assert!(!s.has_embeddings(only_a, MODEL).unwrap());
    assert!(s.get_audio(shared).unwrap().is_some());
    assert!(s.has_embeddings(shared, MODEL).unwrap());
    assert!(s.is_starred(gs).unwrap());
    assert!(!s.is_starred(ga).unwrap());
    assert!(matches!(s.remove_root(r1), Err(StoreError::NotFound(_))));
}

#[test]
fn a_volume_with_roots_cannot_be_deleted() {
    let s = store();
    let v = volume(&s, "g1");
    root(&s, v, "A");
    let r = s
        .conn()
        .execute("DELETE FROM volumes WHERE id = ?1", params![v]);
    assert!(r.is_err());
}

// ---- groups --------------------------------------------------------------------------------

#[test]
fn songs_dedupe_by_main_audio_across_copies() {
    let s = store();
    // The zip copy and the Extracted copy dedupe to the same audio ids, so the same group.
    let main = audio(&s, 10, 1);
    let int1 = audio(&s, 11, 2);
    let cut = audio(&s, 12, 3);
    let g1 = s.upsert_group(&song(main, &[int1, cut])).unwrap();
    s.star_group(g1, 3).unwrap();
    let g2 = s.upsert_group(&song(main, &[int1, cut])).unwrap();
    assert_eq!(g1, g2);
    assert_eq!(s.list_groups().unwrap().len(), 1);
    assert!(s.is_starred(g2).unwrap());

    // A later scan that only sees Main (versions on another drive) must not drop the versions.
    let g3 = s.upsert_group(&song(main, &[])).unwrap();
    assert_eq!(g1, g3);
    let g = s.get_group(g1).unwrap().unwrap();
    assert_eq!(g.members.len(), 3);
    assert_eq!(g.main_audio_id, Some(main));
    assert_eq!(g.members[0].audio_id, main);
    assert!(g.members[0].embedded && !g.members[1].embedded);
    assert_eq!(s.group_of_audio(cut).unwrap(), Some(g1));
}

#[test]
fn take_groups_dedupe_by_member_set_and_grow() {
    let s = store();
    let a: Vec<_> = (0..5).map(|i| audio(&s, 100 + i, i as u32)).collect();
    let g1 = s.upsert_group(&takes(&a)).unwrap();
    let g2 = s.upsert_group(&takes(&a)).unwrap();
    assert_eq!(g1, g2);
    let extra = audio(&s, 999, 99);
    let mut more = a.clone();
    more.push(extra);
    let g3 = s.upsert_group(&takes(&more)).unwrap();
    assert_eq!(g1, g3);
    assert_eq!(s.get_group(g1).unwrap().unwrap().members.len(), 6);
    assert_eq!(s.list_groups().unwrap().len(), 1);
}

#[test]
fn regrouping_moves_members_merges_stars_and_deletes_emptied_groups() {
    let s = store();
    let main = audio(&s, 1, 1);
    let v1 = audio(&s, 2, 2);
    let v2 = audio(&s, 3, 3);
    // First seen as two singles (no Main yet recognised), one starred.
    let g_v1 = s.upsert_group(&single(v1, "v1")).unwrap();
    let g_v2 = s.upsert_group(&single(v2, "v2")).unwrap();
    s.star_group(g_v2, 4).unwrap();
    assert_ne!(g_v1, g_v2);

    let g_song = s.upsert_group(&song(main, &[v1, v2])).unwrap();
    assert_eq!(g_song, g_v1); // lowest holder wins
    assert_eq!(s.list_groups().unwrap().len(), 1);
    assert!(s.is_starred(g_song).unwrap()); // star followed the emptied group
    let g = s.get_group(g_song).unwrap().unwrap();
    assert_eq!(g.group_type, GroupType::Song);
    assert_eq!(g.members.len(), 3);

    // Main disappears (audio GC'd): the song loses its main but keeps its versions.
    let r = s
        .conn()
        .execute("DELETE FROM audio WHERE id = ?1", params![main])
        .unwrap();
    assert_eq!(r, 1);
    let g = s.get_group(g_song).unwrap().unwrap();
    assert_eq!(g.main_audio_id, None);
    assert_eq!(g.members.len(), 2);
    // The next scan regroups the leftovers as takes, same group id and star.
    let g2 = s.upsert_group(&takes(&[v1, v2])).unwrap();
    assert_eq!(g2, g_song);
    assert_eq!(
        s.get_group(g2).unwrap().unwrap().group_type,
        GroupType::Takes
    );
    assert!(s.is_starred(g2).unwrap());
}

#[test]
fn invalid_group_specs_are_rejected() {
    let s = store();
    let a = audio(&s, 1, 1);
    let b = audio(&s, 2, 2);
    let mut no_main = song(a, &[b]);
    no_main.main_audio_id = None;
    let mut version_embedded = song(a, &[b]);
    version_embedded.members[1].embedded = true;
    let mut take_not_embedded = takes(&[a, b]);
    take_not_embedded.members[0].embedded = false;
    let mut two_singles = single(a, "a");
    two_singles.members.push(two_singles.members[0].clone());
    let mut empty = takes(&[a]);
    empty.members.clear();
    for spec in [
        no_main,
        version_embedded,
        take_not_embedded,
        two_singles,
        empty,
    ] {
        assert!(
            matches!(s.upsert_group(&spec), Err(StoreError::Invalid(_))),
            "{spec:?}"
        );
    }
    assert!(s.list_groups().unwrap().is_empty());
}

#[test]
fn pack_override_changes_effective_kind_only() {
    let s = store();
    let a = audio(&s, 1, 1);
    let g = s.upsert_group(&song(a, &[])).unwrap();
    assert_eq!(s.get_group(g).unwrap().unwrap().kind, TrackKind::Music);
    s.set_pack_override("Ovani Pack", TrackKind::Sfx).unwrap();
    let grp = s.get_group(g).unwrap().unwrap();
    assert_eq!(grp.kind, TrackKind::Sfx);
    assert_eq!(grp.scanned_kind, TrackKind::Music);
    assert_eq!(s.list_pack_overrides().unwrap().len(), 1);
    s.clear_pack_override("Ovani Pack").unwrap();
    assert_eq!(s.get_group(g).unwrap().unwrap().kind, TrackKind::Music);
}

#[test]
fn stars_are_idempotent_and_listed_newest_first() {
    let s = store();
    let a = audio(&s, 1, 1);
    let b = audio(&s, 2, 2);
    let ga = s.upsert_group(&single(a, "a")).unwrap();
    let gb = s.upsert_group(&single(b, "b")).unwrap();
    s.star_group(ga, 1).unwrap();
    s.star_group(gb, 2).unwrap();
    s.star_group(ga, 99).unwrap();
    assert_eq!(s.list_starred().unwrap(), vec![(gb, 2), (ga, 1)]);
    s.unstar_group(ga).unwrap();
    assert!(!s.is_starred(ga).unwrap());
}

// ---- pruning / data safety -----------------------------------------------------------------

/// Two locations in a root (a loose file and a zip entry); returns what is needed to prune.
struct Fixture {
    s: Store,
    root: RootId,
    zip: ContainerId,
    loose_loc: LocationId,
    entry_loc: LocationId,
    a_loose: AudioId,
    a_entry: AudioId,
}

fn fixture() -> Fixture {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g = s.begin_generation().unwrap();
    let z = zip(&s, r, "p.zip", g);
    let a_loose = audio(&s, 1, 1);
    let a_entry = audio(&s, 2, 2);
    let loose_loc = s
        .upsert_location(a_loose, r, &loose("a.wav"), 1, 1, g)
        .unwrap();
    let entry_loc = s
        .upsert_location(a_entry, r, &entry(z, "b.wav"), 2, 1, g)
        .unwrap();
    embed(&s, a_loose, 1.0);
    embed(&s, a_entry, 2.0);
    s.complete_container(z, 50, 1).unwrap();
    Fixture {
        s,
        root: r,
        zip: z,
        loose_loc,
        entry_loc,
        a_loose,
        a_entry,
    }
}

#[test]
fn prune_refuses_when_volume_offline_or_root_missing_and_touches_nothing() {
    let f = fixture();
    let g = f.s.begin_generation().unwrap(); // nothing marked seen in this generation
    for state in [
        RootAvailability::VolumeOffline,
        RootAvailability::RootMissing,
        RootAvailability::VolumeUnconfirmed,
    ] {
        match f.s.prune_unseen(f.root, g, state) {
            Err(StoreError::PruneRefused(s)) => assert_eq!(s, state),
            other => panic!("expected refusal, got {other:?}"),
        }
    }
    assert_eq!(f.s.count_locations(f.root).unwrap(), 2);
    assert_eq!(f.s.count_audio().unwrap(), 2);
    assert!(f.s.get_container(f.zip).unwrap().is_some());
    assert_eq!(f.s.load_embedding_matrix(MODEL).unwrap().rows(), 4);
}

#[test]
fn prune_removes_only_unseen_and_collects_orphans() {
    let f = fixture();
    let g = f.s.begin_generation().unwrap();
    // The scan saw the loose file again, but the zip is gone.
    f.s.mark_locations_seen(&[f.loose_loc], g).unwrap();
    f.s.finish_root_scan(f.root, g).unwrap();
    let report =
        f.s.prune_unseen(f.root, g, RootAvailability::Available)
            .unwrap();
    assert_eq!(report.locations_removed, 1);
    assert_eq!(report.containers_removed, 1);
    assert_eq!(report.gc.audio_deleted, 1);
    assert!(f.s.get_location(f.entry_loc).unwrap().is_none());
    assert!(f.s.get_audio(f.a_entry).unwrap().is_none());
    assert!(!f.s.has_embeddings(f.a_entry, MODEL).unwrap());
    assert!(f.s.get_audio(f.a_loose).unwrap().is_some());
    assert!(f.s.get_location(f.loose_loc).unwrap().is_some());
}

#[test]
fn skipped_unchanged_zip_survives_pruning_via_mark_container_seen() {
    let f = fixture();
    let g = f.s.begin_generation().unwrap();
    f.s.mark_locations_seen(&[f.loose_loc], g).unwrap();
    // Unchanged zip: skipped without opening it, marked seen as a whole.
    let c =
        f.s.ensure_container(
            f.root,
            &ContainerSource::OnDisk {
                rel_path: "p.zip".into(),
            },
            g,
        )
        .unwrap();
    assert!(c.is_unchanged(50, 1));
    f.s.mark_container_seen(c.id, g).unwrap();
    f.s.finish_root_scan(f.root, g).unwrap();
    let report =
        f.s.prune_unseen(f.root, g, RootAvailability::Available)
            .unwrap();
    assert_eq!(report, PruneReport::default());
    assert!(f.s.get_location(f.entry_loc).unwrap().is_some());
}

#[test]
fn mark_container_seen_covers_inner_zips() {
    let f = fixture();
    let g0 = f.s.begin_generation().unwrap();
    let inner =
        f.s.ensure_container(
            f.root,
            &ContainerSource::Inner {
                parent: f.zip,
                entry_path: "in.zip".into(),
            },
            g0,
        )
        .unwrap()
        .id;
    let a = audio(&f.s, 77, 77);
    let l =
        f.s.upsert_location(a, f.root, &entry(inner, "deep.wav"), 77, 1, g0)
            .unwrap();

    let g = f.s.begin_generation().unwrap();
    f.s.mark_locations_seen(&[f.loose_loc], g).unwrap();
    f.s.mark_container_seen(f.zip, g).unwrap();
    f.s.finish_root_scan(f.root, g).unwrap();
    let report =
        f.s.prune_unseen(f.root, g, RootAvailability::Available)
            .unwrap();
    assert_eq!(report, PruneReport::default());
    assert!(f.s.get_location(l).unwrap().is_some());
    assert!(f.s.get_container(inner).unwrap().is_some());
}

#[test]
fn prune_is_scoped_to_its_root() {
    let f = fixture();
    let v2 = volume(&f.s, "g2");
    let r2 = root(&f.s, v2, "Other");
    let g1 = f.s.begin_generation().unwrap();
    let a = audio(&f.s, 55, 55);
    let l =
        f.s.upsert_location(a, r2, &loose("o.wav"), 55, 1, g1)
            .unwrap();
    let g2 = f.s.begin_generation().unwrap();
    f.s.finish_root_scan(f.root, g2).unwrap();
    f.s.prune_unseen(f.root, g2, RootAvailability::Available)
        .unwrap();
    assert!(f.s.get_location(l).unwrap().is_some());
    assert_eq!(f.s.count_locations(f.root).unwrap(), 0);
}

#[test]
fn atomic_rolls_back_everything_on_error() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g = s.begin_generation().unwrap();
    let result: Result<()> = s.atomic(|s| {
        let a = s.upsert_audio(&AudioSpec {
            size: 1,
            crc32: 1,
            ..AudioSpec::default()
        })?;
        s.upsert_location(
            a,
            r,
            &LocationSource::Loose {
                rel_path: "a.wav".into(),
            },
            1,
            1,
            g,
        )?;
        s.replace_embeddings(a, MODEL, &[WindowEmbedding::from_f32(0.0, &[0.0; 3])])?;
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(s.count_audio().unwrap(), 0);
    assert_eq!(s.count_locations(r).unwrap(), 0);
}

#[test]
fn generations_increase_and_scan_errors_round_trip() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g1 = s.begin_generation().unwrap();
    let g2 = s.begin_generation().unwrap();
    assert!(g2 > g1);
    s.add_scan_error(r, "a.wav", "corrupt", 1).unwrap();
    s.add_scan_error(r, "p.zip > b.wav", "encrypted", 2)
        .unwrap();
    let errs = s.list_scan_errors(r).unwrap();
    assert_eq!(errs[0].location, "p.zip > b.wav");
    assert_eq!(s.clear_scan_errors(r).unwrap(), 2);
    s.set_root_scanned(r, 5).unwrap();
    assert_eq!(s.get_root(r).unwrap().unwrap().last_scanned_at, Some(5));
}

// ---- relpath -------------------------------------------------------------------------------

#[test]
fn relpath_helpers() {
    use super::relpath::*;
    assert_eq!(normalize("\\Music\\\\Ovani/./x/").unwrap(), "Music/Ovani/x");
    assert_eq!(normalize("").unwrap(), "");
    assert!(normalize("a/../b").is_err());
    assert!(is_within("", "anything/at/all"));
    assert!(is_within("Music", "music/Ovani"));
    assert!(is_within("Music", "Music"));
    assert!(!is_within("Music", "Music2"));
    assert!(!is_strictly_within("Music", "Music"));
    assert_eq!(
        strip_parent("Music", "Music/Ovani/x").as_deref(),
        Some("Ovani/x")
    );
    assert_eq!(strip_parent("", "Lib").as_deref(), Some("Lib"));
    assert_eq!(strip_parent("A", "B/C"), None);
    assert_eq!(join("", "a"), "a");
    assert_eq!(join("a", "b"), "a/b");
}

// ---- review fix round 1 ---------------------------------------------------------------------

#[test]
fn negative_user_version_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    drop(Store::open(&path).unwrap());
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", -1).unwrap();
    drop(conn);
    assert!(matches!(Store::open(&path), Err(StoreError::Corrupt(_))));
}

#[test]
fn single_subset_does_not_hijack_takes() {
    let s = store();
    let a: Vec<_> = (0..3).map(|i| audio(&s, 100 + i, i as u32)).collect();
    let g = s.upsert_group(&takes(&a)).unwrap();
    s.star_group(g, 1).unwrap();
    // A lone copy of one take is seen elsewhere (e.g. a loose file with the same content).
    let again = s.upsert_group(&single(a[2], "Hit C")).unwrap();
    assert_eq!(again, g);
    let group = s.get_group(g).unwrap().unwrap();
    assert_eq!(group.group_type, GroupType::Takes);
    assert_eq!(group.members.len(), 3);
    assert_eq!(group.name, "Sword Combo");
    assert_eq!(s.list_groups().unwrap().len(), 1);
    assert!(s.is_starred(g).unwrap());
}

#[test]
fn single_inside_a_song_is_a_noop_but_single_in_single_refreshes() {
    let s = store();
    let main = audio(&s, 1, 1);
    let g_song = s.upsert_group(&song(main, &[])).unwrap();
    assert_eq!(s.upsert_group(&single(main, "m")).unwrap(), g_song);
    assert_eq!(
        s.get_group(g_song).unwrap().unwrap().group_type,
        GroupType::Song
    );

    let a = audio(&s, 2, 2);
    let g1 = s.upsert_group(&single(a, "old name")).unwrap();
    let g2 = s.upsert_group(&single(a, "new name")).unwrap();
    assert_eq!(g1, g2);
    assert_eq!(s.get_group(g1).unwrap().unwrap().name, "new name");
}

#[test]
fn partial_take_overlap_across_folders_stays_takes() {
    let s = store();
    let a: Vec<_> = (0..4).map(|i| audio(&s, 100 + i, i as u32)).collect();
    // Folder one saw A, B, C; folder two saw C, D (C is the same content in both).
    let g1 = s.upsert_group(&takes(&a[0..3])).unwrap();
    s.star_group(g1, 2).unwrap();
    let g2 = s.upsert_group(&takes(&a[2..4])).unwrap();
    assert_eq!(g1, g2);
    let group = s.get_group(g1).unwrap().unwrap();
    assert_eq!(group.group_type, GroupType::Takes);
    assert_eq!(group.members.len(), 4);
    assert_eq!(s.list_groups().unwrap().len(), 1);
    assert!(s.is_starred(g1).unwrap());
}

#[test]
fn takes_do_not_steal_from_songs_but_songs_take_from_takes() {
    let s = store();
    let main = audio(&s, 1, 1);
    let v1 = audio(&s, 2, 2);
    let other = audio(&s, 3, 3);
    let g_song = s.upsert_group(&song(main, &[v1])).unwrap();

    // Takes naming a song's version and a fresh file: the version stays in the song.
    let g_takes = s.upsert_group(&takes(&[v1, other])).unwrap();
    assert_ne!(g_takes, g_song);
    assert_eq!(s.group_of_audio(v1).unwrap(), Some(g_song));
    assert_eq!(s.get_group(g_song).unwrap().unwrap().members.len(), 2);
    assert_eq!(s.get_group(g_takes).unwrap().unwrap().members.len(), 1);

    // A song may take members out of a takes group that has more members than the song names.
    let t: Vec<_> = (0..3).map(|i| audio(&s, 50 + i, 50 + i as u32)).collect();
    let g_t = s.upsert_group(&takes(&t)).unwrap();
    let new_main = audio(&s, 60, 60);
    let g_s2 = s.upsert_group(&song(new_main, &[t[0]])).unwrap();
    assert_ne!(g_s2, g_t);
    assert_eq!(s.group_of_audio(t[0]).unwrap(), Some(g_s2));
    let rest = s.get_group(g_t).unwrap().unwrap();
    assert_eq!(rest.group_type, GroupType::Takes);
    assert_eq!(rest.members.len(), 2);
}

#[test]
fn a_song_never_takes_another_songs_main_audio() {
    let s = store();
    let m1 = audio(&s, 1, 1);
    let m2 = audio(&s, 2, 2);
    let g1 = s.upsert_group(&song(m1, &[])).unwrap();
    let g2 = s.upsert_group(&song(m2, &[m1])).unwrap();
    assert_ne!(g1, g2);
    assert_eq!(s.group_of_audio(m1).unwrap(), Some(g1));
    assert_eq!(s.get_group(g1).unwrap().unwrap().main_audio_id, Some(m1));
    assert_eq!(s.get_group(g2).unwrap().unwrap().members.len(), 1);
}

#[test]
fn atomic_rolls_back_on_panic() {
    let s = store();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: Result<()> = s.atomic(|s| {
            audio(s, 1, 1);
            panic!("boom");
        });
    }));
    assert!(outcome.is_err());
    assert_eq!(s.count_audio().unwrap(), 0);
    assert!(s.conn().is_autocommit());
    // The connection is usable and not stuck inside the abandoned savepoint.
    s.atomic(|s| {
        audio(s, 2, 2);
        Ok(())
    })
    .unwrap();
    assert_eq!(s.count_audio().unwrap(), 1);
    assert!(s.conn().is_autocommit());
}

#[test]
fn atomic_rolls_back_when_release_fails() {
    let s = store();
    // A deferred foreign key violation only surfaces when the outermost savepoint is released.
    let result: Result<()> = s.atomic(|s| {
        s.conn().execute_batch("PRAGMA defer_foreign_keys = ON")?;
        s.conn().execute(
            "INSERT INTO group_members (group_id, audio_id, label, sort, embedded)
             VALUES (999, 999, 'x', 0, 1)",
            [],
        )?;
        audio(s, 5, 5);
        Ok(())
    });
    assert!(result.is_err());
    assert!(s.conn().is_autocommit());
    assert_eq!(s.count_audio().unwrap(), 0);
    let members: i64 = s
        .conn()
        .query_row("SELECT COUNT(*) FROM group_members", [], |r| r.get(0))
        .unwrap();
    assert_eq!(members, 0);
}

#[test]
fn nested_atomic_inner_error_rolls_back_only_the_inner_unit() {
    let s = store();
    s.atomic(|s| {
        audio(s, 1, 1);
        let inner: Result<()> = s.atomic(|s| {
            audio(s, 2, 2);
            Err(StoreError::Invalid("inner".into()))
        });
        assert!(inner.is_err());
        Ok(())
    })
    .unwrap();
    assert_eq!(s.count_audio().unwrap(), 1);
    assert!(s.find_audio(1, 1).unwrap().is_some());
}

#[test]
fn prune_refuses_any_generation_that_was_not_finished() {
    let f = fixture();
    // Never finished (e.g. cancelled scan): refused, nothing touched.
    let g = f.s.begin_generation().unwrap();
    assert!(matches!(
        f.s.prune_unseen(f.root, g, RootAvailability::Available),
        Err(StoreError::Invalid(_))
    ));
    assert_eq!(f.s.count_locations(f.root).unwrap(), 2);
    // A finished generation is accepted only for that generation.
    f.s.finish_root_scan(f.root, g).unwrap();
    let later = f.s.begin_generation().unwrap();
    assert!(matches!(
        f.s.prune_unseen(f.root, later, RootAvailability::Available),
        Err(StoreError::Invalid(_))
    ));
    assert_eq!(f.s.count_locations(f.root).unwrap(), 2);
    f.s.prune_unseen(f.root, g, RootAvailability::Available)
        .unwrap();
    assert!(matches!(
        f.s.finish_root_scan(RootId(999), g),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn mark_subtree_seen_protects_unreadable_directories_and_zips() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g1 = s.begin_generation().unwrap();
    let mut locs = Vec::new();
    for (i, path) in ["Bad/a.wav", "bad/sub/b.wav", "Badger/c.wav", "Ok/d.wav"]
        .iter()
        .enumerate()
    {
        let a = audio(&s, 10 + i as i64, i as u32);
        locs.push(s.upsert_location(a, r, &loose(path), 1, 1, g1).unwrap());
    }
    let z = zip(&s, r, "Bad/pack.zip", g1);
    let inner = s
        .ensure_container(
            r,
            &ContainerSource::Inner {
                parent: z,
                entry_path: "in.zip".into(),
            },
            g1,
        )
        .unwrap()
        .id;
    let za = audio(&s, 90, 90);
    let in_zip = s
        .upsert_location(za, r, &entry(inner, "deep.wav"), 90, 1, g1)
        .unwrap();
    let broken = zip(&s, r, "Ok/broken.zip", g1);
    let ba = audio(&s, 91, 91);
    let in_broken = s
        .upsert_location(ba, r, &entry(broken, "x.wav"), 91, 1, g1)
        .unwrap();

    // Next scan: directory `Bad` could not be listed, `Ok/broken.zip` failed to open; the rest
    // of `Ok` was seen normally.
    let g2 = s.begin_generation().unwrap();
    s.mark_subtree_seen(r, "Bad", g2).unwrap();
    s.mark_subtree_seen(r, "Ok/broken.zip", g2).unwrap();
    s.mark_locations_seen(&[locs[3]], g2).unwrap();
    s.finish_root_scan(r, g2).unwrap();
    let report = s.prune_unseen(r, g2, RootAvailability::Available).unwrap();

    // Only the sibling `Badger` (not below `Bad`) was pruned.
    assert_eq!(report.locations_removed, 1);
    assert!(s.get_location(locs[0]).unwrap().is_some());
    assert!(s.get_location(locs[1]).unwrap().is_some());
    assert!(s.get_location(locs[2]).unwrap().is_none());
    assert!(s.get_location(in_zip).unwrap().is_some());
    assert!(s.get_container(inner).unwrap().is_some());
    assert!(s.get_location(in_broken).unwrap().is_some());
}

#[test]
fn record_track_creates_audio_and_location_together() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g = s.begin_generation().unwrap();
    let spec = AudioSpec {
        size: 4,
        crc32: 4,
        title: Some("T".into()),
        ..AudioSpec::default()
    };
    let (a, l) = s.record_track(&spec, r, &loose("a.wav"), 4, 9, g).unwrap();
    assert_eq!(s.get_location(l).unwrap().unwrap().audio_id, a);
    assert_eq!(
        s.get_audio(a).unwrap().unwrap().spec.title.as_deref(),
        Some("T")
    );
    // A location that fails validation leaves no audio behind.
    let spec2 = AudioSpec {
        size: 5,
        crc32: 5,
        ..AudioSpec::default()
    };
    assert!(s.record_track(&spec2, r, &loose(""), 5, 1, g).is_err());
    assert!(s.find_audio(5, 5).unwrap().is_none());
}

#[test]
fn remove_container_collects_what_only_it_held_and_reports_ids() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g = s.begin_generation().unwrap();
    let z = zip(&s, r, "p.zip", g);
    let inner = s
        .ensure_container(
            r,
            &ContainerSource::Inner {
                parent: z,
                entry_path: "in.zip".into(),
            },
            g,
        )
        .unwrap()
        .id;
    let only_zip = audio(&s, 1, 1);
    let only_inner = audio(&s, 2, 2);
    let shared = audio(&s, 3, 3);
    s.upsert_location(only_zip, r, &entry(z, "a.wav"), 1, 1, g)
        .unwrap();
    s.upsert_location(only_inner, r, &entry(inner, "b.wav"), 2, 1, g)
        .unwrap();
    s.upsert_location(shared, r, &entry(z, "c.wav"), 3, 1, g)
        .unwrap();
    s.upsert_location(shared, r, &loose("c.wav"), 3, 1, g)
        .unwrap();
    let group = s.upsert_group(&single(only_zip, "a")).unwrap();
    s.upsert_group(&single(shared, "c")).unwrap();
    embed(&s, only_zip, 1.0);

    let report = s.remove_container(z).unwrap();
    assert!(s.get_container(z).unwrap().is_none());
    assert!(s.get_container(inner).unwrap().is_none());
    assert_eq!(report.audio_deleted, 2);
    let mut ids = report.audio_ids.clone();
    ids.sort();
    assert_eq!(ids, vec![only_zip, only_inner]);
    assert_eq!(report.group_ids, vec![group]);
    assert_eq!(report.groups_deleted, 1);
    assert!(!s.has_embeddings(only_zip, MODEL).unwrap());
    assert!(s.get_audio(shared).unwrap().is_some());
    assert_eq!(s.locations_for_audio(shared).unwrap().len(), 1);
    // Removing a container that is already gone is harmless.
    assert_eq!(s.remove_container(z).unwrap(), GcReport::default());
}

#[test]
fn absorbing_a_root_with_an_inner_zip_keeps_everything_reachable() {
    let s = store();
    let v = volume(&s, "g1");
    let child = root(&s, v, "Music/Ovani");
    let g = s.begin_generation().unwrap();
    let z = zip(&s, child, "Packs/p.zip", g);
    let inner = s
        .ensure_container(
            child,
            &ContainerSource::Inner {
                parent: z,
                entry_path: "bonus/in.zip".into(),
            },
            g,
        )
        .unwrap()
        .id;
    s.complete_container(z, 10, 1).unwrap();
    s.complete_container(inner, 5, 1).unwrap();
    let a = audio(&s, 1, 1);
    let loc = s
        .upsert_location(a, child, &entry(inner, "deep/x.wav"), 1, 1, g)
        .unwrap();
    s.add_scan_error(child, "Packs/p.zip > bonus/in.zip > bad.wav", "decode", 3)
        .unwrap();
    s.add_scan_error(child, "dir/c.wav", "decode", 4).unwrap();

    let out = s.add_root(v, "Music", "E:\\Music", 2).unwrap();
    assert_eq!(out.absorbed, vec![child]);
    let new_root = out.root_id;

    let zc = s.get_container(z).unwrap().unwrap();
    assert_eq!(zc.root_id, new_root);
    assert_eq!(
        zc.source,
        ContainerSource::OnDisk {
            rel_path: "Ovani/Packs/p.zip".into()
        }
    );
    let ic = s.get_container(inner).unwrap().unwrap();
    assert_eq!(ic.root_id, new_root);
    assert_eq!(
        ic.source,
        ContainerSource::Inner {
            parent: z,
            entry_path: "bonus/in.zip".into()
        }
    );
    assert!(ic.is_unchanged(5, 1));
    let l = s.get_location(loc).unwrap().unwrap();
    assert_eq!(l.root_id, new_root);
    assert_eq!(l.kind, LocationKind::Nested);
    assert_eq!(l.entry_path.as_deref(), Some("deep/x.wav"));
    // The absorbed zip is found again by its new root-relative path (no duplicate container).
    let g2 = s.begin_generation().unwrap();
    assert_eq!(zip(&s, new_root, "Ovani/Packs/p.zip", g2), z);
    let mut locations: Vec<_> = s
        .list_scan_errors(new_root)
        .unwrap()
        .into_iter()
        .map(|e| e.location)
        .collect();
    locations.sort();
    assert_eq!(
        locations,
        vec![
            "Ovani/Packs/p.zip > bonus/in.zip > bad.wav".to_owned(),
            "Ovani/dir/c.wav".to_owned()
        ]
    );
    // The new root has no completed scan, so nothing can be pruned from it yet.
    assert!(matches!(
        s.prune_unseen(new_root, g2, RootAvailability::Available),
        Err(StoreError::Invalid(_))
    ));
}

#[test]
fn gc_reports_deleted_ids_for_matrix_updates() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g = s.begin_generation().unwrap();
    let a = audio(&s, 1, 1);
    let l = s.upsert_location(a, r, &loose("a.wav"), 1, 1, g).unwrap();
    let group = s.upsert_group(&single(a, "a")).unwrap();
    let report = s.remove_location(l).unwrap();
    assert_eq!(report.audio_ids, vec![a]);
    assert_eq!(report.group_ids, vec![group]);
    assert_eq!((report.audio_deleted, report.groups_deleted), (1, 1));
}

// ---- fix round 2 -----------------------------------------------------------------------------

#[test]
fn takes_whose_members_are_all_in_a_song_are_a_noop_and_do_not_abort_the_unit() {
    let s = store();
    let m = audio(&s, 1, 1);
    let v1 = audio(&s, 2, 2);
    let v2 = audio(&s, 3, 3);
    let g_song = s.upsert_group(&song(m, &[v1, v2])).unwrap();

    // The Extracted folder has `X Intensity 1/2` but no Main; scanned after the zip held the song.
    let outcome = s
        .atomic(|s| {
            let extra = s.upsert_audio(&AudioSpec {
                size: 9,
                crc32: 9,
                ..AudioSpec::default()
            })?;
            let g = s.upsert_group(&takes(&[v1, v2]))?;
            Ok((extra, g))
        })
        .unwrap();
    assert_eq!(outcome.1, g_song);
    // The unit's other writes survived, and no group was created.
    assert!(s.get_audio(outcome.0).unwrap().is_some());
    assert_eq!(s.list_groups().unwrap().len(), 1);
    let song_group = s.get_group(g_song).unwrap().unwrap();
    assert_eq!(song_group.group_type, GroupType::Song);
    assert_eq!(song_group.members.len(), 3);
    // Idempotent: every scan yields the same answer.
    assert_eq!(s.upsert_group(&takes(&[v2, v1])).unwrap(), g_song);
    assert_eq!(s.list_groups().unwrap().len(), 1);
}

#[test]
fn a_song_absorbing_a_takes_group_drops_the_versions_embeddings() {
    let s = store();
    let m = audio(&s, 1, 1);
    let v1 = audio(&s, 2, 2);
    let v2 = audio(&s, 3, 3);
    // Takes first (the Extracted folder), then the song from the zip.
    let g_takes = s.upsert_group(&takes(&[v1, v2])).unwrap();
    s.star_group(g_takes, 5).unwrap();
    for (a, seed) in [(m, 1.0), (v1, 2.0), (v2, 3.0)] {
        embed(&s, a, seed);
    }
    assert_eq!(s.load_embedding_matrix(MODEL).unwrap().rows(), 6);

    let g = s
        .atomic(|s| {
            let g = s.upsert_group(&song(m, &[v1, v2]))?;
            // And the takes spec again in the same unit changes nothing.
            assert_eq!(s.upsert_group(&takes(&[v1, v2]))?, g);
            Ok(g)
        })
        .unwrap();
    assert_eq!(g, g_takes);
    let group = s.get_group(g).unwrap().unwrap();
    assert_eq!(group.group_type, GroupType::Song);
    assert_eq!(group.members.len(), 3);
    assert!(s.is_starred(g).unwrap());
    assert_eq!(s.list_groups().unwrap().len(), 1);

    // Only the Main still ranks.
    let matrix = s.load_embedding_matrix(MODEL).unwrap();
    assert_eq!(matrix.rows(), 2);
    assert!(matrix.audio_ids.iter().all(|a| *a == m));
    assert!(!s.has_embeddings(v1, MODEL).unwrap());
    assert!(!s.has_embeddings(v2, MODEL).unwrap());
}

#[test]
fn a_one_member_takes_group_is_downgraded_by_a_later_single() {
    let s = store();
    let t: Vec<_> = (0..2).map(|i| audio(&s, 10 + i, 10 + i as u32)).collect();
    let new_main = audio(&s, 20, 20);
    let g_t = s.upsert_group(&takes(&t)).unwrap();
    // A song steals one take: the remainder is a takes group with one member.
    s.upsert_group(&song(new_main, &[t[0]])).unwrap();
    let rest = s.get_group(g_t).unwrap().unwrap();
    assert_eq!((rest.group_type, rest.members.len()), (GroupType::Takes, 1));
    // A later single spec for that audio downgrades it.
    assert_eq!(s.upsert_group(&single(t[1], "t1")).unwrap(), g_t);
    assert_eq!(
        s.get_group(g_t).unwrap().unwrap().group_type,
        GroupType::Single
    );
}

#[test]
fn prune_of_one_root_keeps_orphans_left_by_a_cancelled_scan_of_another() {
    let s = store();
    let v = volume(&s, "g1");
    let root_a = root(&s, v, "A");
    let root_b = root(&s, v, "B");
    let g1 = s.begin_generation().unwrap();
    let x = audio(&s, 1, 1);
    let y = audio(&s, 2, 2);
    let stale = audio(&s, 3, 3);
    let loc_a = s
        .upsert_location(x, root_a, &loose("a.wav"), 1, 1, g1)
        .unwrap();
    s.upsert_location(stale, root_b, &loose("stale.wav"), 3, 3, g1)
        .unwrap();
    embed(&s, x, 1.0);
    let group = s.upsert_group(&single(x, "x")).unwrap();
    s.star_group(group, 7).unwrap();

    // A scan of root A re-points a.wav to different content (x moved to a path not scanned yet)
    // and is then cancelled: it is never finished.
    let g2 = s.begin_generation().unwrap();
    s.upsert_location(y, root_a, &loose("a.wav"), 2, 2, g2)
        .unwrap();
    assert_eq!(s.get_location(loc_a).unwrap().unwrap().audio_id, y);

    // A complete scan + prune of root B must not collect x.
    let g3 = s.begin_generation().unwrap();
    s.finish_root_scan(root_b, g3).unwrap();
    let report = s
        .prune_unseen(root_b, g3, RootAvailability::Available)
        .unwrap();
    assert_eq!(report.locations_removed, 1);
    assert_eq!(report.gc.audio_ids, vec![stale]);
    assert!(s.get_audio(x).unwrap().is_some());
    assert!(s.has_embeddings(x, MODEL).unwrap());
    assert!(s.is_starred(group).unwrap());

    // So does removing root B.
    assert_eq!(s.remove_root(root_b).unwrap(), GcReport::default());
    assert!(s.get_audio(x).unwrap().is_some());

    // A later complete scan of root A that does not find x anywhere collects it.
    let g4 = s.begin_generation().unwrap();
    s.mark_subtree_seen(root_a, "", g4).unwrap();
    s.finish_root_scan(root_a, g4).unwrap();
    let report = s
        .prune_unseen(root_a, g4, RootAvailability::Available)
        .unwrap();
    assert_eq!(report.gc.audio_ids, vec![x]);
    assert_eq!(report.gc.group_ids, vec![group]);
    assert!(s.get_audio(x).unwrap().is_none());
    assert!(!s.is_starred(group).unwrap());
    assert!(s.get_audio(y).unwrap().is_some());
}

#[test]
fn orphan_found_again_in_the_same_root_is_not_collected_and_gc_orphans_stays_global() {
    let s = store();
    let v = volume(&s, "g1");
    let root_a = root(&s, v, "A");
    let g1 = s.begin_generation().unwrap();
    let x = audio(&s, 1, 1);
    let y = audio(&s, 2, 2);
    s.upsert_location(x, root_a, &loose("a.wav"), 1, 1, g1)
        .unwrap();
    // Content swap in one pass: a.wav now holds y, b.wav now holds x.
    let g2 = s.begin_generation().unwrap();
    s.upsert_location(y, root_a, &loose("a.wav"), 2, 2, g2)
        .unwrap();
    s.upsert_location(x, root_a, &loose("b.wav"), 1, 1, g2)
        .unwrap();
    s.finish_root_scan(root_a, g2).unwrap();
    let report = s
        .prune_unseen(root_a, g2, RootAvailability::Available)
        .unwrap();
    assert_eq!(report, PruneReport::default());
    assert!(s.get_audio(x).unwrap().is_some());

    // A location-less audio nobody marked is only collected by the explicit call.
    let stray = audio(&s, 5, 5);
    let g3 = s.begin_generation().unwrap();
    s.mark_subtree_seen(root_a, "", g3).unwrap();
    s.finish_root_scan(root_a, g3).unwrap();
    s.prune_unseen(root_a, g3, RootAvailability::Available)
        .unwrap();
    assert!(s.get_audio(stray).unwrap().is_some());
    let report = s.gc_orphans().unwrap();
    assert_eq!(report.audio_ids, vec![stray]);
}

#[test]
fn removing_a_root_collects_what_its_cancelled_scans_orphaned() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "A");
    let g1 = s.begin_generation().unwrap();
    let x = audio(&s, 1, 1);
    let y = audio(&s, 2, 2);
    s.upsert_location(x, r, &loose("a.wav"), 1, 1, g1).unwrap();
    let g2 = s.begin_generation().unwrap();
    s.upsert_location(y, r, &loose("a.wav"), 2, 2, g2).unwrap();
    let report = s.remove_root(r).unwrap();
    assert_eq!(report.audio_deleted, 2);
    assert_eq!(s.count_audio().unwrap(), 0);
}

#[test]
fn absorbing_a_root_keeps_its_orphan_marks_and_empty_scan_error_locations() {
    let s = store();
    let v = volume(&s, "g1");
    let child = root(&s, v, "Music/Ovani");
    let g1 = s.begin_generation().unwrap();
    let x = audio(&s, 1, 1);
    let y = audio(&s, 2, 2);
    s.upsert_location(x, child, &loose("a.wav"), 1, 1, g1)
        .unwrap();
    let g2 = s.begin_generation().unwrap();
    s.upsert_location(y, child, &loose("a.wav"), 2, 2, g2)
        .unwrap();
    s.add_scan_error(child, "", "could not list root", 3)
        .unwrap();

    let out = s.add_root(v, "Music", "E:\\Music", 2).unwrap();
    let errors = s.list_scan_errors(out.root_id).unwrap();
    assert_eq!(errors[0].location, "Ovani");

    // The orphan mark follows the absorbed root, so the parent's own prune still collects it.
    let g3 = s.begin_generation().unwrap();
    s.mark_subtree_seen(out.root_id, "", g3).unwrap();
    s.finish_root_scan(out.root_id, g3).unwrap();
    let report = s
        .prune_unseen(out.root_id, g3, RootAvailability::Available)
        .unwrap();
    assert_eq!(report.gc.audio_ids, vec![x]);
}

#[test]
fn finishing_a_generation_that_was_never_started_is_refused() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "Music");
    let g = s.begin_generation().unwrap();
    assert!(matches!(
        s.finish_root_scan(r, Generation(g.0 + 1)),
        Err(StoreError::Invalid(_))
    ));
    assert_eq!(s.get_root(r).unwrap().unwrap().last_scanned_at, None);
    s.finish_root_scan(r, g).unwrap();
    assert!(matches!(
        s.finish_root_scan(RootId(999), g),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn nested_atomic_inner_panic_rolls_back_only_the_inner_unit() {
    let s = store();
    s.atomic(|s| {
        audio(s, 1, 1);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _: Result<()> = s.atomic(|s| {
                audio(s, 2, 2);
                panic!("inner boom");
            });
        }));
        assert!(outcome.is_err());
        // Still inside the outer unit, which stays usable.
        assert!(!s.conn().is_autocommit());
        assert_eq!(s.depth.get(), 1);
        audio(s, 3, 3);
        Ok(())
    })
    .unwrap();
    assert!(s.find_audio(1, 1).unwrap().is_some());
    assert!(s.find_audio(2, 2).unwrap().is_none());
    assert!(s.find_audio(3, 3).unwrap().is_some());
    assert!(s.conn().is_autocommit());
    assert_eq!(s.depth.get(), 0);
}

#[test]
fn atomic_depth_returns_to_zero_after_errors() {
    let s = store();
    let result: Result<()> = s.atomic(|s| {
        s.atomic(|_| Err::<(), _>(StoreError::Invalid("inner".into())))?;
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(s.depth.get(), 0);
    assert!(s.conn().is_autocommit());
}

// ---- VC-07: headless songs, deterministic pack/name, volume rebind -----------------------------

fn track(
    s: &Store,
    root: RootId,
    rel: &str,
    crc32: u32,
    gen_: Generation,
) -> (AudioId, LocationId) {
    s.record_track(
        &AudioSpec {
            size: 1000 + i64::from(crc32),
            crc32,
            ..AudioSpec::default()
        },
        root,
        &loose(rel),
        1,
        1,
        gen_,
    )
    .unwrap()
}

#[test]
fn song_losing_its_main_is_demoted_to_takes_and_keeps_its_star() {
    let s = store();
    let v = volume(&s, "g");
    let r = root(&s, v, "Music");
    let g1 = s.begin_generation().unwrap();
    let (main, _) = track(&s, r, "Pack/Song/Song Main.wav", 1, g1);
    let (v1, _) = track(&s, r, "Pack/Song/Song Intensity 1.wav", 2, g1);
    let (v2, _) = track(&s, r, "Pack/Song/Song Cut 30.wav", 3, g1);
    let group = s.upsert_group(&song(main, &[v1, v2])).unwrap();
    embed(&s, main, 0.0);
    s.star_group(group, 7).unwrap();
    s.finish_root_scan(r, g1).unwrap();

    // Next scan: the Main file is gone, the versions are still there.
    let g2 = s.begin_generation().unwrap();
    track(&s, r, "Pack/Song/Song Intensity 1.wav", 2, g2);
    track(&s, r, "Pack/Song/Song Cut 30.wav", 3, g2);
    s.finish_root_scan(r, g2).unwrap();
    let report = s.prune_unseen(r, g2, RootAvailability::Available).unwrap();
    assert_eq!(report.gc.audio_ids, vec![main]);
    assert_eq!(report.gc.demoted_group_ids, vec![group]);
    assert!(report.gc.group_ids.is_empty());

    let g = s.get_group(group).unwrap().unwrap();
    assert_eq!(g.group_type, GroupType::Takes);
    assert_eq!(g.main_audio_id, None);
    assert!(g.members.iter().all(|m| m.embedded));
    assert!(s.is_starred(group).unwrap());
    // The versions are now searchable once embedded.
    assert_eq!(s.audio_missing_embeddings(MODEL).unwrap(), vec![v1, v2]);

    // A Main reappearing (new content) turns the same group back into a song, star kept, and the
    // versions stop being embedded.
    embed(&s, v1, 1.0);
    let g3 = s.begin_generation().unwrap();
    let (main2, _) = track(&s, r, "Pack/Song/Song Main.wav", 9, g3);
    assert_eq!(s.upsert_group(&song(main2, &[v1, v2])).unwrap(), group);
    let g = s.get_group(group).unwrap().unwrap();
    assert_eq!(g.group_type, GroupType::Song);
    assert_eq!(g.main_audio_id, Some(main2));
    assert!(!s.has_embeddings(v1, MODEL).unwrap());
    assert!(s.is_starred(group).unwrap());
}

#[test]
fn song_left_with_one_version_becomes_a_single() {
    let s = store();
    let v = volume(&s, "g");
    let r = root(&s, v, "Music");
    let g1 = s.begin_generation().unwrap();
    let (main, main_loc) = track(&s, r, "Song Main.wav", 1, g1);
    let (v1, _) = track(&s, r, "Song Cut 60.wav", 2, g1);
    let group = s.upsert_group(&song(main, &[v1])).unwrap();
    let report = s.remove_location(main_loc).unwrap();
    assert_eq!(report.demoted_group_ids, vec![group]);
    let g = s.get_group(group).unwrap().unwrap();
    assert_eq!(g.group_type, GroupType::Single);
    assert_eq!(g.members.len(), 1);
    assert!(g.members[0].embedded);
}

#[test]
fn gc_orphans_demotes_headless_songs_too() {
    let s = store();
    let v = volume(&s, "g");
    let r = root(&s, v, "Music");
    let g1 = s.begin_generation().unwrap();
    let main = audio(&s, 1, 1);
    let (v1, _) = track(&s, r, "a.wav", 2, g1);
    let (v2, _) = track(&s, r, "b.wav", 3, g1);
    let group = s.upsert_group(&song(main, &[v1, v2])).unwrap();
    let report = s.gc_orphans().unwrap();
    assert_eq!(report.audio_ids, vec![main]);
    assert_eq!(report.demoted_group_ids, vec![group]);
    assert_eq!(
        s.get_group(group).unwrap().unwrap().group_type,
        GroupType::Takes
    );
}

#[test]
fn migration_v3_demotes_existing_headless_songs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("schema_v1.sql")).unwrap();
        conn.execute_batch(include_str!("schema_v2.sql")).unwrap();
        conn.pragma_update(None, "user_version", 2).unwrap();
        conn.execute_batch(
            "INSERT INTO audio (id, size, crc32) VALUES (1, 1, 1), (2, 2, 2), (3, 3, 3);
             INSERT INTO groups (id, type, pack, name, kind, main_audio_id)
                 VALUES (10, 'song', 'P', 'Two left', 'music', NULL),
                        (11, 'song', 'P', 'One left', 'music', NULL),
                        (12, 'song', 'P', 'None left', 'music', NULL);
             INSERT INTO group_members (group_id, audio_id, label, sort, embedded)
                 VALUES (10, 1, 'Intensity 1', 1, 0), (10, 2, 'Cut 30', 2, 0),
                        (11, 3, 'Cut 60', 1, 0);",
        )
        .unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version().unwrap(), migrations::latest_version());
    let two = s.get_group(GroupId(10)).unwrap().unwrap();
    assert_eq!(two.group_type, GroupType::Takes);
    assert!(two.members.iter().all(|m| m.embedded));
    assert_eq!(two.name_source, None);
    let one = s.get_group(GroupId(11)).unwrap().unwrap();
    assert_eq!(one.group_type, GroupType::Single);
    assert!(one.members[0].embedded);
    // No members left: not turned into an empty takes group (GC deletes it).
    let none = s.get_group(GroupId(12)).unwrap().unwrap();
    assert_eq!(none.group_type, GroupType::Song);
    assert!(none.members.is_empty());
    s.gc_orphans().unwrap();
    assert!(s.get_group(GroupId(12)).unwrap().is_none());
}

#[test]
fn group_pack_and_name_are_kept_while_their_source_location_exists() {
    let s = store();
    let v = volume(&s, "g");
    let r = root(&s, v, "Music");
    let g1 = s.begin_generation().unwrap();
    // Identical audio in two packs.
    let (main, loc_a) = track(&s, r, "Pack A/Song/Song Main.wav", 1, g1);
    let (same, loc_b) = track(&s, r, "Pack B/Song/Song Main.wav", 1, g1);
    assert_eq!(main, same);
    let spec_from = |pack: &str, name: &str, kind: TrackKind, source: LocationId| GroupSpec {
        pack: pack.into(),
        name: name.into(),
        kind,
        source: Some(source),
        ..song(main, &[])
    };

    let group = s
        .upsert_group(&spec_from("Pack A", "Song", TrackKind::Music, loc_a))
        .unwrap();
    // Whatever order the scanner visits the copies in, Pack A's naming stays.
    for _ in 0..2 {
        assert_eq!(
            s.upsert_group(&spec_from("Pack B SFX", "Song", TrackKind::Sfx, loc_b))
                .unwrap(),
            group
        );
        let g = s.get_group(group).unwrap().unwrap();
        assert_eq!((g.pack.as_str(), g.kind), ("Pack A", TrackKind::Music));
        assert_eq!(g.name_source, Some(loc_a));
        s.upsert_group(&spec_from("Pack A", "Song", TrackKind::Music, loc_a))
            .unwrap();
    }
    // The source itself may refresh the name (e.g. renamed file).
    s.upsert_group(&spec_from(
        "Pack A",
        "Song (Remastered)",
        TrackKind::Music,
        loc_a,
    ))
    .unwrap();
    assert_eq!(
        s.get_group(group).unwrap().unwrap().name,
        "Song (Remastered)"
    );
    // A spec without a source does not override a live source.
    s.upsert_group(&song(main, &[])).unwrap();
    assert_eq!(s.get_group(group).unwrap().unwrap().pack, "Pack A");

    // Once Pack A's copy is gone, Pack B takes over.
    s.remove_location(loc_a).unwrap();
    assert_eq!(s.get_group(group).unwrap().unwrap().name_source, None);
    s.upsert_group(&spec_from("Pack B SFX", "Song", TrackKind::Sfx, loc_b))
        .unwrap();
    let g = s.get_group(group).unwrap().unwrap();
    assert_eq!((g.pack.as_str(), g.kind), ("Pack B SFX", TrackKind::Sfx));
    assert_eq!(g.name_source, Some(loc_b));
}

#[test]
fn group_name_source_that_was_repointed_to_other_audio_is_not_live() {
    let s = store();
    let v = volume(&s, "g");
    let r = root(&s, v, "Music");
    let g1 = s.begin_generation().unwrap();
    let (a, loc_a) = track(&s, r, "Pack A/x.wav", 1, g1);
    let (_, loc_b) = track(&s, r, "Pack B/x.wav", 1, g1);
    let with = |pack: &str, source| GroupSpec {
        pack: pack.into(),
        source: Some(source),
        ..single(a, "x")
    };
    let group = s.upsert_group(&with("Pack A", loc_a)).unwrap();
    // Pack A's file now holds different content: the same location row points at other audio.
    track(&s, r, "Pack A/x.wav", 2, g1);
    s.upsert_group(&with("Pack B", loc_b)).unwrap();
    assert_eq!(s.get_group(group).unwrap().unwrap().pack, "Pack B");
}

#[test]
fn group_source_must_hold_a_member() {
    let s = store();
    let v = volume(&s, "g");
    let r = root(&s, v, "Music");
    let g1 = s.begin_generation().unwrap();
    let (a, _) = track(&s, r, "a.wav", 1, g1);
    let (_, other) = track(&s, r, "b.wav", 2, g1);
    let spec = GroupSpec {
        source: Some(other),
        ..single(a, "a")
    };
    assert!(matches!(s.upsert_group(&spec), Err(StoreError::Invalid(_))));
    assert!(s.list_groups().unwrap().is_empty());
    let missing = GroupSpec {
        source: Some(LocationId(999)),
        ..single(a, "a")
    };
    assert!(matches!(
        s.upsert_group(&missing),
        Err(StoreError::Invalid(_))
    ));
}

#[test]
fn rebind_volume_keeps_the_row_and_refuses_a_taken_guid() {
    let s = store();
    let a = volume(&s, "guid-a");
    volume(&s, "guid-b");
    let r = root(&s, a, "Music");
    s.rebind_volume(a, "guid-a2", Some("FFFF-0000"), "New", 9)
        .unwrap();
    let vols = s.list_volumes().unwrap();
    let va = vols.iter().find(|x| x.id == a).unwrap();
    assert_eq!(va.volume_guid, "guid-a2");
    assert_eq!(va.serial.as_deref(), Some("FFFF-0000"));
    assert_eq!((va.label.as_str(), va.last_seen_at), ("New", 9));
    assert_eq!(s.get_root(r).unwrap().unwrap().volume_id, a);
    assert!(matches!(
        s.rebind_volume(a, "guid-b", None, "", 1),
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        s.rebind_volume(VolumeId(99), "guid-z", None, "", 1),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn gc_reports_audio_that_lost_a_location_but_survived() {
    let s = store();
    let v1 = volume(&s, "g1");
    let v2 = volume(&s, "g2");
    let r1 = root(&s, v1, "Music");
    let r2 = root(&s, v2, "Other");
    let g1 = s.begin_generation().unwrap();
    let z = zip(&s, r1, "p.zip", g1);
    let both = audio(&s, 1, 1); // loose in r1 and r2
    let zipped = audio(&s, 2, 2); // in the zip (r1) and loose in r2
    let only = audio(&s, 3, 3); // r1 only
    s.upsert_location(both, r1, &loose("a.wav"), 1, 1, g1)
        .unwrap();
    s.upsert_location(both, r2, &loose("a.wav"), 1, 1, g1)
        .unwrap();
    s.upsert_location(zipped, r1, &entry(z, "b.wav"), 2, 1, g1)
        .unwrap();
    s.upsert_location(zipped, r2, &loose("b.wav"), 2, 1, g1)
        .unwrap();
    let only_loc = s
        .upsert_location(only, r1, &loose("c.wav"), 3, 1, g1)
        .unwrap();
    let facts = s.list_audio_facts().unwrap();
    assert_eq!(facts.len(), 3);
    assert_eq!(facts[0].id, both);
    assert_eq!(facts[0].roots, [r1, r2]);
    assert_eq!(s.audio_facts(&[only, AudioId(999)]).unwrap()[0].roots, [r1]);

    // Prune r1 after a scan that saw nothing: `both` survives in r2.
    let g2 = s.begin_generation().unwrap();
    s.mark_locations_seen(&[only_loc], g2).unwrap();
    s.finish_root_scan(r1, g2).unwrap();
    let report = s.prune_unseen(r1, g2, RootAvailability::Available).unwrap();
    assert!(report.gc.audio_ids.is_empty());
    assert_eq!(report.gc.touched_audio_ids, [both, zipped]);
    assert_eq!(s.audio_facts(&[both]).unwrap()[0].roots, [r2]);

    // Removing the root: `only` goes, nothing else is touched.
    let report = s.remove_root(r1).unwrap();
    assert_eq!(report.audio_ids, [only]);
    assert!(report.touched_audio_ids.is_empty());
}

// ---- VC-05 review probes (adopted as regression tests in VC-09) ----------------------------

#[test]
fn probe_cross_root_stale_copy_plus_cancelled_move() {
    // F1: x lives in R and S. S's scan re-points S/a.wav to y (x moved to S/b.wav, not reached
    // before a cancel). R's completed prune loses R/a.wav: x must survive for S to find it.
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "R");
    let sr = root(&s, v, "S");
    let g1 = s.begin_generation().unwrap();
    let x = audio(&s, 1, 1);
    let y = audio(&s, 2, 2);
    s.upsert_location(x, r, &loose("a.wav"), 1, 1, g1).unwrap();
    s.upsert_location(x, sr, &loose("a.wav"), 1, 1, g1).unwrap();
    embed(&s, x, 1.0);
    let g2 = s.begin_generation().unwrap();
    s.upsert_location(y, sr, &loose("a.wav"), 2, 2, g2).unwrap();
    let g3 = s.begin_generation().unwrap();
    s.finish_root_scan(r, g3).unwrap();
    let rep = s.prune_unseen(r, g3, RootAvailability::Available).unwrap();
    assert!(rep.gc.audio_ids.is_empty(), "{:?}", rep.gc);
    assert_eq!(rep.gc.touched_audio_ids, vec![x]);
    assert!(s.has_embeddings(x, MODEL).unwrap());
    // S's next scan finds the moved copy: nothing was lost.
    let g4 = s.begin_generation().unwrap();
    s.upsert_location(x, sr, &loose("b.wav"), 1, 1, g4).unwrap();
    s.upsert_location(y, sr, &loose("a.wav"), 2, 2, g4).unwrap();
    s.finish_root_scan(sr, g4).unwrap();
    let rep = s.prune_unseen(sr, g4, RootAvailability::Available).unwrap();
    assert!(rep.gc.audio_ids.is_empty());
    assert!(s.has_embeddings(x, MODEL).unwrap());
}

#[test]
fn probe_cross_root_orphan_is_collected_by_its_own_roots_prune() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "R");
    let sr = root(&s, v, "S");
    let g1 = s.begin_generation().unwrap();
    let x = audio(&s, 1, 1);
    let y = audio(&s, 2, 2);
    s.upsert_location(x, r, &loose("a.wav"), 1, 1, g1).unwrap();
    s.upsert_location(x, sr, &loose("a.wav"), 1, 1, g1).unwrap();
    let g2 = s.begin_generation().unwrap();
    s.upsert_location(y, sr, &loose("a.wav"), 2, 2, g2).unwrap();
    s.finish_root_scan(r, g2).unwrap();
    assert!(
        s.prune_unseen(r, g2, RootAvailability::Available)
            .unwrap()
            .gc
            .audio_ids
            .is_empty()
    );
    // S completes without finding x anywhere: now it goes.
    let g3 = s.begin_generation().unwrap();
    s.upsert_location(y, sr, &loose("a.wav"), 2, 2, g3).unwrap();
    s.finish_root_scan(sr, g3).unwrap();
    let rep = s.prune_unseen(sr, g3, RootAvailability::Available).unwrap();
    assert_eq!(rep.gc.audio_ids, vec![x]);
    assert_eq!(s.gc_orphans().unwrap(), GcReport::default());
}

#[test]
fn probe_repoint_back_and_forth() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "R");
    let g1 = s.begin_generation().unwrap();
    let x = audio(&s, 1, 1);
    let y = audio(&s, 2, 2);
    s.upsert_location(x, r, &loose("a.wav"), 1, 1, g1).unwrap();
    embed(&s, x, 1.0);
    let g2 = s.begin_generation().unwrap();
    s.upsert_location(y, r, &loose("a.wav"), 2, 2, g2).unwrap();
    let g3 = s.begin_generation().unwrap();
    s.upsert_location(x, r, &loose("a.wav"), 1, 1, g3).unwrap();
    s.finish_root_scan(r, g3).unwrap();
    let rep = s.prune_unseen(r, g3, RootAvailability::Available).unwrap();
    assert_eq!(rep.gc.audio_ids, vec![y]);
    assert!(s.has_embeddings(x, MODEL).unwrap());
    let marks: (Option<i64>, Option<i64>) = s
        .conn()
        .query_row(
            "SELECT orphaned_root_id, orphaned_gen FROM audio WHERE id = ?1",
            params![x],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(marks, (None, None));
    assert_eq!(s.gc_orphans().unwrap(), GcReport::default());
}

#[test]
fn probe_remove_outer_container_with_inner() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "R");
    let g1 = s.begin_generation().unwrap();
    let outer = zip(&s, r, "o.zip", g1);
    let inner = s
        .ensure_container(
            r,
            &ContainerSource::Inner {
                parent: outer,
                entry_path: "i.zip".into(),
            },
            g1,
        )
        .unwrap()
        .id;
    let a = audio(&s, 1, 1);
    let b = audio(&s, 2, 2);
    let c = audio(&s, 3, 3);
    s.upsert_location(a, r, &entry(outer, "a.wav"), 1, 1, g1)
        .unwrap();
    s.upsert_location(b, r, &entry(inner, "b.wav"), 2, 2, g1)
        .unwrap();
    s.upsert_location(c, r, &entry(inner, "c.wav"), 3, 3, g1)
        .unwrap();
    s.upsert_location(c, r, &loose("c.wav"), 3, 3, g1).unwrap();
    let mut rep = s.remove_container(outer).unwrap();
    rep.audio_ids.sort();
    assert_eq!(rep.audio_ids, vec![a, b]);
    assert!(s.get_audio(c).unwrap().is_some());
    assert_eq!(s.gc_orphans().unwrap(), GcReport::default());
}

#[test]
fn probe_mark_cleared_then_lost_elsewhere() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "R");
    let sr = root(&s, v, "S");
    let g1 = s.begin_generation().unwrap();
    let x = audio(&s, 1, 1);
    let y = audio(&s, 2, 2);
    s.upsert_location(x, r, &loose("a.wav"), 1, 1, g1).unwrap();
    let g2 = s.begin_generation().unwrap();
    s.upsert_location(y, r, &loose("a.wav"), 2, 2, g2).unwrap();
    // x found in S (moved across roots): the mark is cleared.
    s.upsert_location(x, sr, &loose("x.wav"), 1, 1, g2).unwrap();
    // A later S prune loses it.
    let g3 = s.begin_generation().unwrap();
    s.finish_root_scan(sr, g3).unwrap();
    let rep = s.prune_unseen(sr, g3, RootAvailability::Available).unwrap();
    assert_eq!(rep.gc.audio_ids, vec![x]);
    assert_eq!(s.gc_orphans().unwrap(), GcReport::default());
}

#[test]
fn probe_blocked_member_keeps_vectors() {
    let s = store();
    let m1 = audio(&s, 1, 1);
    let m2 = audio(&s, 2, 2);
    let v = audio(&s, 3, 3);
    let g2 = s.upsert_group(&song(m2, &[v])).unwrap();
    embed(&s, m2, 1.0);
    // A song naming m2 as a version: m2 is another song's main, so it is blocked and keeps its
    // vectors.
    let g1 = s.upsert_group(&song(m1, &[m2])).unwrap();
    assert_ne!(g1, g2);
    assert!(s.has_embeddings(m2, MODEL).unwrap());
    // A song with main v naming m2: v moves to a new song, m2 stays the main of g2.
    let g = s.upsert_group(&song(v, &[m2])).unwrap();
    assert_ne!(g, g2);
    assert!(s.has_embeddings(m2, MODEL).unwrap());
    assert_eq!(s.get_group(g2).unwrap().unwrap().main_audio_id, Some(m2));
    assert_eq!(s.audio_missing_embeddings(MODEL).unwrap(), vec![m1, v]);
}

#[test]
fn probe_takes_mixed_blocked_free() {
    let s = store();
    let m = audio(&s, 1, 1);
    let v1 = audio(&s, 2, 2);
    let t = audio(&s, 3, 3);
    let g_song = s.upsert_group(&song(m, &[v1])).unwrap();
    let g = s.atomic(|s| s.upsert_group(&takes(&[v1, t]))).unwrap();
    assert_ne!(g, g_song);
    let grp = s.get_group(g).unwrap().unwrap();
    assert_eq!(grp.group_type, GroupType::Takes);
    assert_eq!(
        grp.members.iter().map(|m| m.audio_id).collect::<Vec<_>>(),
        vec![t]
    );
    assert_eq!(s.group_of_audio(v1).unwrap(), Some(g_song));
    // All members blocked by two different holders: a no-op returning the first member's holder.
    let m2 = audio(&s, 4, 4);
    let v2 = audio(&s, 5, 5);
    let g_song2 = s.upsert_group(&song(m2, &[v2])).unwrap();
    let r = s.upsert_group(&takes(&[v2, v1])).unwrap();
    assert_eq!(r, g_song2);
}

#[test]
fn probe_panic_outer_caught_depth() {
    let s = store();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: Result<()> = s.atomic(|s| {
            s.atomic(|s| {
                s.set_meta("k", "v")?;
                Ok(())
            })?;
            panic!("boom");
        });
    }));
    assert!(s.conn().is_autocommit());
    assert_eq!(s.depth.get(), 0);
    assert_eq!(s.get_meta("k").unwrap(), None);
    s.atomic(|s| s.set_meta("k2", "v")).unwrap();
    assert_eq!(s.get_meta("k2").unwrap().as_deref(), Some("v"));
}

#[test]
fn probe_main_content_changes_in_place() {
    // F3: Main.wav changes content in place; the new song takes every version and must keep the
    // old song's star once the old main is collected.
    let s = store();
    let vol = volume(&s, "g1");
    let r = root(&s, vol, "R");
    let g1 = s.begin_generation().unwrap();
    let z = zip(&s, r, "p.zip", g1);
    let m = audio(&s, 1, 1);
    let v1 = audio(&s, 2, 2);
    for (a, p) in [(m, "Main.wav"), (v1, "I1.wav")] {
        s.upsert_location(a, r, &entry(z, p), 1, 1, g1).unwrap();
    }
    let g = s.upsert_group(&song(m, &[v1])).unwrap();
    s.star_group(g, 9).unwrap();
    let g2 = s.begin_generation().unwrap();
    let m2 = audio(&s, 7, 7);
    s.upsert_location(m2, r, &entry(z, "Main.wav"), 1, 1, g2)
        .unwrap();
    s.upsert_location(v1, r, &entry(z, "I1.wav"), 1, 1, g2)
        .unwrap();
    let gn = s.upsert_group(&song(m2, &[v1])).unwrap();
    assert_ne!(gn, g);
    s.finish_root_scan(r, g2).unwrap();
    s.mark_container_seen(z, g2).unwrap();
    let rep = s.prune_unseen(r, g2, RootAvailability::Available).unwrap();
    assert_eq!(rep.gc.audio_ids, vec![m]);
    assert_eq!(rep.gc.group_ids, vec![g]);
    assert!(s.is_starred(gn).unwrap());
    assert_eq!(s.list_starred().unwrap(), vec![(gn, 9)]);
    assert_eq!(s.list_groups().unwrap().len(), 1);
}

// ---- schema v4 (VC-09) ------------------------------------------------------------------------

#[test]
fn audio_and_group_ids_are_never_reused() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "R");
    let g1 = s.begin_generation().unwrap();
    let (a1, _) = track(&s, r, "a.wav", 1, g1);
    let (a2, l2) = track(&s, r, "b.wav", 2, g1);
    let grp = s.upsert_group(&single(a2, "b")).unwrap();
    let report = s.remove_location(l2).unwrap();
    assert_eq!(report.audio_ids, vec![a2]);
    assert_eq!(report.group_ids, vec![grp]);
    let (a3, _) = track(&s, r, "c.wav", 3, g1);
    assert!(a3 > a2 && a2 > a1, "{a1:?} {a2:?} {a3:?}");
    let grp2 = s.upsert_group(&single(a3, "c")).unwrap();
    assert!(grp2 > grp);
}

#[test]
fn migration_v4_rebuilds_tables_keeping_rows_and_references() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("schema_v1.sql"),
            include_str!("schema_v2.sql"),
            include_str!("schema_v3.sql"),
        ] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 3).unwrap();
        conn.execute_batch(
            "INSERT INTO volumes (id, volume_guid, label, last_seen_at) VALUES (1, 'g', 'L', 1);
             INSERT INTO roots (id, volume_id, rel_path, display_path, added_at)
                 VALUES (1, 1, 'M', 'E:/M', 1);
             INSERT INTO audio (id, size, crc32, title, orphaned_root_id, orphaned_gen)
                 VALUES (5, 10, 1, 'T', NULL, NULL), (9, 20, 2, NULL, 1, 3);
             INSERT INTO locations (id, audio_id, root_id, kind, rel_path, size, mtime)
                 VALUES (1, 5, 1, 'loose', 'a.wav', 10, 1);
             INSERT INTO groups (id, type, pack, name, kind, main_audio_id, name_location_id)
                 VALUES (7, 'single', 'P', 'a', 'sfx', NULL, 1);
             INSERT INTO group_members (group_id, audio_id, label, sort, embedded)
                 VALUES (7, 5, 'a', 0, 1);
             INSERT INTO stars (group_id, starred_at) VALUES (7, 42);
             INSERT INTO embeddings (audio_id, model_id, window_idx, start_sec, vector)
                 VALUES (5, 'm', 0, 0.0, zeroblob(1024));
             INSERT INTO scan_errors (root_id, location, error, at) VALUES (1, 'x', 'bad', 1);",
        )
        .unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version().unwrap(), migrations::latest_version());
    let fk: bool = s
        .conn()
        .pragma_query_value(None, "foreign_keys", |row| row.get(0))
        .unwrap();
    assert!(fk, "foreign keys must be back on after migrating");
    let a = s.get_audio(AudioId(5)).unwrap().unwrap();
    assert_eq!(a.spec.title.as_deref(), Some("T"));
    let orphan: (Option<i64>, Option<i64>) = s
        .conn()
        .query_row(
            "SELECT orphaned_root_id, orphaned_gen FROM audio WHERE id = 9",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(orphan, (Some(1), Some(3)));
    let g = s.get_group(GroupId(7)).unwrap().unwrap();
    assert_eq!(g.name_source, Some(LocationId(1)));
    assert_eq!(g.members.len(), 1);
    assert_eq!(s.list_starred().unwrap(), vec![(GroupId(7), 42)]);
    assert_eq!(s.embedding_windows(AudioId(5), "m").unwrap().len(), 1);
    assert_eq!(s.list_scan_errors(RootId(1)).unwrap()[0].container_id, None);
    // Ids continue after the old maximum, and references still cascade into the rebuilt tables.
    let next = s
        .upsert_audio(&AudioSpec {
            size: 99,
            crc32: 9,
            ..AudioSpec::default()
        })
        .unwrap();
    assert_eq!(next, AudioId(10));
    s.conn()
        .execute("DELETE FROM audio WHERE id = 5", [])
        .unwrap();
    assert!(s.get_group(GroupId(7)).unwrap().unwrap().members.is_empty());
    assert!(s.embedding_windows(AudioId(5), "m").unwrap().is_empty());
}

#[test]
fn replace_embeddings_refuses_non_finite_values_and_starts() {
    let s = store();
    let a = audio(&s, 1, 1);
    embed(&s, a, 1.0);
    let mut bad = vector(2.0);
    bad[7] = f32::INFINITY;
    for windows in [
        vec![WindowEmbedding::from_f32(0.0, &bad)],
        vec![WindowEmbedding::from_f32(f32::NAN, &vector(2.0))],
        vec![WindowEmbedding::from_f32(-1.0, &vector(2.0))],
    ] {
        assert!(matches!(
            s.replace_embeddings(a, MODEL, &windows),
            Err(StoreError::Invalid(_))
        ));
    }
    // Nothing was written: the old windows are intact.
    assert_eq!(s.embedding_windows(a, MODEL).unwrap().len(), 2);
}

#[test]
fn record_track_report_names_the_replaced_audio() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "R");
    let g1 = s.begin_generation().unwrap();
    let spec = |crc32| AudioSpec {
        size: 5,
        crc32,
        ..AudioSpec::default()
    };
    let first = s
        .record_track_report(&spec(1), r, &loose("a.wav"), 5, 1, g1)
        .unwrap();
    assert_eq!(first.replaced_audio, None);
    let same = s
        .record_track_report(&spec(1), r, &loose("a.wav"), 5, 1, g1)
        .unwrap();
    assert_eq!(same.replaced_audio, None);
    let changed = s
        .record_track_report(&spec(2), r, &loose("a.wav"), 5, 2, g1)
        .unwrap();
    assert_eq!(changed.location_id, first.location_id);
    assert_eq!(changed.replaced_audio, Some(first.audio_id));
}

#[test]
fn container_needs_embeddings_looks_at_embedded_members_inside() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "R");
    let g1 = s.begin_generation().unwrap();
    let outer = zip(&s, r, "o.zip", g1);
    let inner = s
        .ensure_container(
            r,
            &ContainerSource::Inner {
                parent: outer,
                entry_path: "i.zip".into(),
            },
            g1,
        )
        .unwrap()
        .id;
    let main = audio(&s, 1, 1);
    let version = audio(&s, 2, 2);
    s.upsert_location(main, r, &entry(inner, "S Main.wav"), 1, 1, g1)
        .unwrap();
    s.upsert_location(version, r, &entry(outer, "S Cut 30.wav"), 2, 1, g1)
        .unwrap();
    assert!(!s.container_needs_embeddings(outer, MODEL).unwrap());
    s.upsert_group(&song(main, &[version])).unwrap();
    assert!(s.container_needs_embeddings(outer, MODEL).unwrap());
    assert!(s.container_needs_embeddings(inner, MODEL).unwrap());
    embed(&s, main, 1.0);
    assert!(!s.container_needs_embeddings(outer, MODEL).unwrap());
    assert!(s.container_needs_embeddings(outer, "other-model").unwrap());
}

#[test]
fn zip_scan_errors_survive_loose_clearing_and_go_with_their_zip() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "R");
    let g1 = s.begin_generation().unwrap();
    let z = zip(&s, r, "p.zip", g1);
    s.add_scan_error(r, "a.wav", "corrupt", 1).unwrap();
    s.add_scan_error_in(r, Some(z), "p.zip > b.wav", "encrypted", 1)
        .unwrap();
    assert_eq!(s.clear_loose_scan_errors(r).unwrap(), 1);
    let left = s.list_scan_errors(r).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].container_id, Some(z));
    s.remove_container(z).unwrap();
    assert!(s.list_scan_errors(r).unwrap().is_empty());
    let z2 = zip(&s, r, "q.zip", g1);
    s.add_scan_error_in(r, Some(z2), "q.zip", "bad", 1).unwrap();
    assert_eq!(s.clear_container_scan_errors(z2).unwrap(), 1);
}

// ---- active / target model and per-root index state (VC-21) --------------------------------

#[test]
fn migration_v5_adds_root_index_to_a_v4_library() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("schema_v1.sql"),
            include_str!("schema_v2.sql"),
            include_str!("schema_v3.sql"),
            include_str!("schema_v4.sql"),
        ] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 4).unwrap();
        conn.execute_batch(
            "INSERT INTO volumes (id, volume_guid, label, last_seen_at) VALUES (1, 'g', 'L', 1);
             INSERT INTO roots (id, volume_id, rel_path, display_path, added_at)
                 VALUES (1, 1, 'M', 'E:/M', 1);
             INSERT INTO meta (key, value) VALUES ('scan_generation', '7');",
        )
        .unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version().unwrap(), migrations::latest_version());
    // An old library: no active model recorded, no root state (its next scan re-plans).
    assert_eq!(s.active_model().unwrap(), None);
    assert_eq!(s.root_index_state(RootId(1)).unwrap(), None);
    assert_eq!(s.get_meta("scan_generation").unwrap().as_deref(), Some("7"));
    s.set_root_indexed(RootId(1), "m", 1, 5).unwrap();
    assert_eq!(s.root_index_states().unwrap().len(), 1);
}

#[test]
fn active_and_target_model_round_trip_and_swap_in_one_commit() {
    let s = store();
    assert_eq!(s.active_model().unwrap(), None);
    assert_eq!(s.target_model().unwrap(), None);
    let old = ModelRef::new("old", "r1");
    let new = ModelRef::new("new", "r2");
    s.set_active_model(&old).unwrap();
    s.set_target_model(Some(&new)).unwrap();
    assert_eq!(s.active_model().unwrap(), Some(old.clone()));
    assert_eq!(s.target_model().unwrap(), Some(new.clone()));

    // A swap that fails inside an outer unit leaves both as they were.
    let failed: Result<()> = s.atomic(|s| {
        s.swap_active_model(&new)?;
        Err(StoreError::Invalid("boom".into()))
    });
    assert!(failed.is_err());
    assert_eq!(s.active_model().unwrap(), Some(old.clone()));
    assert_eq!(s.target_model().unwrap(), Some(new.clone()));

    assert_eq!(s.swap_active_model(&new).unwrap(), Some(old));
    assert_eq!(s.active_model().unwrap(), Some(new));
    assert_eq!(s.target_model().unwrap(), None);
    s.set_target_model(None).unwrap();
}

#[test]
fn root_index_state_tracks_completion_and_goes_with_its_root() {
    let s = store();
    let vol = volume(&s, "g1");
    let (a, b) = (root(&s, vol, "A"), root(&s, vol, "B"));
    s.set_root_indexed(a, "old", 1, 10).unwrap();
    s.set_root_indexed(a, "new", 2, 20).unwrap();
    s.set_root_indexed(b, "old", 1, 30).unwrap();
    let st = s.root_index_state(a).unwrap().unwrap();
    assert_eq!(
        (st.model_id.as_str(), st.rules_version, st.completed_at),
        ("new", 2, 20)
    );
    s.remove_root(b).unwrap();
    let all = s.root_index_states().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].root_id, a);
}

#[test]
fn missing_vectors_are_counted_per_root_and_old_models_deleted() {
    let s = store();
    let vol = volume(&s, "g1");
    let (ra, rb) = (root(&s, vol, "A"), root(&s, vol, "B"));
    let generation = s.begin_generation().unwrap();
    let a1 = s
        .record_track(
            &AudioSpec {
                size: 1,
                crc32: 1,
                ..AudioSpec::default()
            },
            ra,
            &loose("a1.wav"),
            1,
            1,
            generation,
        )
        .unwrap()
        .0;
    let a2 = s
        .record_track(
            &AudioSpec {
                size: 2,
                crc32: 2,
                ..AudioSpec::default()
            },
            ra,
            &loose("a2.wav"),
            2,
            1,
            generation,
        )
        .unwrap()
        .0;
    // The same content in both roots.
    s.record_track(
        &AudioSpec {
            size: 2,
            crc32: 2,
            ..AudioSpec::default()
        },
        rb,
        &loose("b2.wav"),
        2,
        1,
        generation,
    )
    .unwrap();
    let version = s
        .record_track(
            &AudioSpec {
                size: 3,
                crc32: 3,
                ..AudioSpec::default()
            },
            ra,
            &loose("v.wav"),
            3,
            1,
            generation,
        )
        .unwrap()
        .0;
    s.upsert_group(&song(a1, &[version])).unwrap();
    s.upsert_group(&single(a2, "two")).unwrap();
    embed(&s, a1, 1.0);
    embed(&s, a2, 2.0);
    assert_eq!(s.missing_embeddings_by_root(MODEL).unwrap(), vec![]);
    // Song versions are never embedded, so they are never "missing".
    assert_eq!(
        s.missing_embeddings_by_root("new").unwrap(),
        vec![(ra, 2), (rb, 1)]
    );
    s.replace_embeddings(a2, "new", &[WindowEmbedding::from_f32(0.0, &vector(9.0))])
        .unwrap();
    assert_eq!(s.missing_embeddings_by_root("new").unwrap(), vec![(ra, 1)]);
    s.replace_embeddings(
        a2,
        "abandoned",
        &[WindowEmbedding::from_f32(0.0, &vector(8.0))],
    )
    .unwrap();

    assert_eq!(s.embedding_count(MODEL).unwrap(), 4);
    assert_eq!(
        s.embedding_models().unwrap(),
        vec!["abandoned".to_owned(), "new".to_owned(), MODEL.to_owned()]
    );
    assert_eq!(s.delete_embeddings_except(&["new"]).unwrap(), 5);
    assert_eq!(s.embedding_models().unwrap(), vec!["new".to_owned()]);
    assert_eq!(s.embedding_windows(a2, "new").unwrap().len(), 1);
}

// ---- schema v6 (VC-20) ------------------------------------------------------------------------

#[test]
fn root_ids_are_never_reused() {
    let s = store();
    let v = volume(&s, "g1");
    let first = root(&s, v, "A");
    let second = root(&s, v, "B");
    s.remove_root(second).unwrap();
    let third = root(&s, v, "C");
    assert!(
        third > second && second > first,
        "{first:?} {second:?} {third:?}"
    );
}

#[test]
fn migration_v6_keeps_roots_and_never_reuses_their_ids() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("schema_v1.sql"),
            include_str!("schema_v2.sql"),
            include_str!("schema_v3.sql"),
            include_str!("schema_v4.sql"),
            include_str!("schema_v5.sql"),
        ] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 5).unwrap();
        conn.execute_batch(
            "INSERT INTO volumes (id, volume_guid, label, last_seen_at) VALUES (1, 'g', 'L', 1);
             INSERT INTO roots (id, volume_id, rel_path, display_path, added_at, last_scanned_at, completed_gen)
                 VALUES (1, 1, 'A', 'E:/A', 1, 5, 2), (7, 1, 'B', 'E:/B', 1, NULL, NULL);
             INSERT INTO audio (id, size, crc32) VALUES (5, 10, 1);
             INSERT INTO locations (id, audio_id, root_id, kind, rel_path, size, mtime)
                 VALUES (1, 5, 7, 'loose', 'a.wav', 10, 1);
             INSERT INTO scan_errors (root_id, location, error, at) VALUES (7, 'x', 'bad', 1);
             INSERT INTO root_index (root_id, model_id, rules_version, completed_at) VALUES (7, 'm', 1, 3);",
        )
        .unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version().unwrap(), migrations::latest_version());
    let roots = s.list_roots().unwrap();
    assert_eq!(
        roots
            .iter()
            .map(|r| (r.id, r.last_scanned_at))
            .collect::<Vec<_>>(),
        vec![(RootId(1), Some(5)), (RootId(7), None)]
    );
    assert_eq!(s.list_scan_errors(RootId(7)).unwrap().len(), 1);
    assert_eq!(s.root_index_states().unwrap().len(), 1);
    assert_eq!(s.count_locations(RootId(7)).unwrap(), 1);
    // The highest id survives a removal, and references still cascade.
    s.remove_root(RootId(7)).unwrap();
    assert_eq!(s.count_audio().unwrap(), 0);
    let v = s.list_volumes().unwrap()[0].id;
    let next = s.add_root(v, "C", "E:/C", 2).unwrap().root_id;
    assert_eq!(next, RootId(8));
}

#[test]
fn a_decode_failure_is_remembered_until_the_content_is_embedded() {
    let s = store();
    let v = volume(&s, "g1");
    let r = root(&s, v, "R");
    let g = s.begin_generation().unwrap();
    let (a, _) = track(&s, r, "a.wav", 1, g);
    s.upsert_group(&single(a, "a")).unwrap();
    assert_eq!(s.audio_missing_embeddings(MODEL).unwrap(), vec![a]);
    let audio = s.get_audio(a).unwrap().unwrap().spec;
    s.record_decode_failure(audio.size, audio.crc32, "bad", 1)
        .unwrap();
    assert!(s.audio_missing_embeddings(MODEL).unwrap().is_empty());
    embed(&s, a, 1.0);
    let left: i64 = s
        .conn()
        .query_row("SELECT COUNT(*) FROM decode_failures", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn decode_failures_are_forgotten_when_the_decoder_version_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vc.db");
    let count = |s: &Store| -> i64 {
        s.conn()
            .query_row("SELECT COUNT(*) FROM decode_failures", [], |r| r.get(0))
            .unwrap()
    };
    let s = Store::open(&path).unwrap();
    assert_eq!(
        s.get_meta("decoder_version").unwrap(),
        Some(crate::audio::DECODER_VERSION.to_string())
    );
    s.record_decode_failure(10, 1, "bad", 1).unwrap();
    s.record_decode_failure(11, 2, "bad", 1).unwrap();
    // Same version: nothing is cleared, here or when the store is reopened.
    assert!(
        !s.sync_decoder_version(crate::audio::DECODER_VERSION)
            .unwrap()
    );
    drop(s);
    let s = Store::open(&path).unwrap();
    assert_eq!(count(&s), 2);
    // A different version (a decoder was added): the failures are forgotten and the new version is recorded.
    let next = crate::audio::DECODER_VERSION + 1;
    assert!(s.sync_decoder_version(next).unwrap());
    assert_eq!(count(&s), 0);
    assert_eq!(
        s.get_meta("decoder_version").unwrap(),
        Some(next.to_string())
    );
    s.record_decode_failure(10, 1, "bad", 2).unwrap();
    assert!(!s.sync_decoder_version(next).unwrap());
    assert_eq!(count(&s), 1);
    // A database from before the version was recorded counts as a mismatch.
    s.conn()
        .execute("DELETE FROM meta WHERE key = 'decoder_version'", [])
        .unwrap();
    assert!(s.sync_decoder_version(next).unwrap());
    assert_eq!(count(&s), 0);
}

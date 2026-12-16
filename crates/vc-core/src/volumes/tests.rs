//! Volume and root tests with the fake provider.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::store::{AudioSpec, LocationSource, PruneReport, RootAvailability, RootId, Store};

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

/// A USB drive "Ovani" plugged in at `E:\` with `Music/Ovani` and `Music/SFX` folders.
fn usb() -> (FakeVolumes, String) {
    let fake = FakeVolumes::new();
    let key = fake.add_local("{AAAA-1111}", "4790-F920", "Ovani");
    fake.mkdir(&key, "Music/Ovani");
    fake.mkdir(&key, "Music/SFX");
    fake.plug(&key, &["E:\\"]);
    (fake, key)
}

fn add(s: &Store, fake: &FakeVolumes, path: &str) -> Result<RootAdded> {
    add_root(s, fake, Path::new(path), 100)
}

fn added_id(outcome: RootAdded) -> RootId {
    match outcome {
        RootAdded::Added { root_id, .. } => root_id,
        other => panic!("expected Added, got {other:?}"),
    }
}

fn state(s: &Store, fake: &FakeVolumes, root: RootId) -> RootState {
    root_status(s, fake, root).unwrap().unwrap().state
}

fn online(path: &str) -> RootState {
    RootState::Online {
        path: PathBuf::from(path),
    }
}

#[test]
fn keys_and_final_paths() {
    assert_eq!(local_key("{ABCD-EF}"), r"\\?\Volume{abcd-ef}\");
    assert_eq!(local_key(r"\\?\Volume{ABCD-EF}\"), r"\\?\Volume{abcd-ef}\");
    assert_eq!(network_key("NAS", "Media"), r"\\nas\media");
    assert_eq!(key_kind(r"\\?\Volume{x}\"), VolumeKind::Local);
    assert_eq!(key_kind(r"\\nas\media"), VolumeKind::Network);

    assert_eq!(
        split_final_path(r"\\?\Volume{50AC650C-9D09}\Ovani Music\Pack"),
        Some((
            r"\\?\Volume{50ac650c-9d09}\".into(),
            "Ovani Music/Pack".into()
        ))
    );
    assert_eq!(
        split_final_path(r"\\?\Volume{50ac650c}\"),
        Some((r"\\?\Volume{50ac650c}\".into(), String::new()))
    );
    assert_eq!(
        split_final_path(r"\\?\UNC\NAS\Media\Music\a"),
        Some((r"\\nas\media".into(), "Music/a".into()))
    );
    assert_eq!(
        split_final_path(r"\\nas\media"),
        Some((r"\\nas\media".into(), String::new()))
    );
    assert_eq!(split_final_path(r"\\?\C:\Music"), None);
    assert_eq!(split_final_path(r"C:\Music"), None);
    assert_eq!(split_final_path(r"\\?\UNC\server"), None);
    assert_eq!(split_final_path(r"\\.\pipe\x"), None);
    assert_eq!(split_final_path(r"\\?\Volume{x}junk"), None);

    assert_eq!(
        join_rel(Path::new("E:\\"), "Music/Ovani"),
        Path::new("E:\\").join("Music").join("Ovani")
    );
    assert_eq!(join_rel(Path::new("E:\\"), ""), PathBuf::from("E:\\"));
}

#[test]
fn root_is_stored_relative_to_its_volume() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    let stored = s.get_root(root).unwrap().unwrap();
    assert_eq!(stored.rel_path, "Music");
    assert_eq!(stored.display_path, r"E:\Music");
    let volumes = s.list_volumes().unwrap();
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0].volume_guid, key);
    assert_eq!(volumes[0].serial.as_deref(), Some("4790-F920"));
    assert_eq!(volumes[0].label, "Ovani");
}

#[test]
fn drive_letter_change_is_found_automatically() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    assert_eq!(state(&s, &fake, root), online(r"E:\Music"));

    fake.unplug(&key);
    fake.plug(&key, &["F:\\"]);
    assert_eq!(state(&s, &fake, root), online(r"F:\Music"));

    // The same folder through its new letter is the same root.
    assert_eq!(
        add(&s, &fake, r"F:\music\").unwrap(),
        RootAdded::AlreadyAdded {
            root_id: root,
            path: PathBuf::from(r"F:\Music"),
        }
    );
    assert_eq!(s.list_roots().unwrap().len(), 1);
}

#[test]
fn same_path_re_added_is_a_noop() {
    let s = store();
    let (fake, _) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    for again in [r"E:\Music", r"e:\MUSIC", r"E:\Music\", "E:/Music"] {
        assert!(matches!(
            add(&s, &fake, again).unwrap(),
            RootAdded::AlreadyAdded { root_id, .. } if root_id == root
        ));
    }
    assert_eq!(s.list_roots().unwrap().len(), 1);
}

#[test]
fn unplug_and_replug() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    let gen_ = s.begin_generation().unwrap();
    s.record_track(
        &AudioSpec {
            size: 10,
            crc32: 1,
            ..AudioSpec::default()
        },
        root,
        &LocationSource::Loose {
            rel_path: "Ovani/a.wav".into(),
        },
        10,
        1,
        gen_,
    )
    .unwrap();
    s.finish_root_scan(root, gen_).unwrap();

    fake.unplug(&key);
    let status = root_status(&s, &fake, root).unwrap().unwrap();
    assert_eq!(status.state, RootState::Offline);
    assert_eq!(status.volume_label, "Ovani");
    assert_eq!(status.state.availability(), RootAvailability::VolumeOffline);
    // The prune interlock keeps every row of an offline volume.
    assert!(
        s.prune_unseen(root, gen_, status.state.availability())
            .is_err()
    );
    assert_eq!(s.count_locations(root).unwrap(), 1);
    // Re-adding while unplugged is impossible (the path does not exist), and nothing changes.
    assert!(matches!(
        add(&s, &fake, r"E:\Music"),
        Err(VolumeError::NotAFolder(_))
    ));

    fake.plug(&key, &["E:\\"]);
    let status = root_status(&s, &fake, root).unwrap().unwrap();
    assert_eq!(status.state, online(r"E:\Music"));
    assert_eq!(status.state.availability(), RootAvailability::Available);
    assert_eq!(
        s.prune_unseen(root, gen_, status.state.availability())
            .unwrap(),
        PruneReport::default()
    );
    assert_eq!(s.count_locations(root).unwrap(), 1);
}

#[test]
fn vanished_root_on_online_volume_asks_instead_of_deleting() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music\Ovani").unwrap());
    let gen_ = s.begin_generation().unwrap();
    s.finish_root_scan(root, gen_).unwrap();
    fake.remove_dir(&key, "Music/Ovani");
    let st = state(&s, &fake, root);
    assert_eq!(
        st,
        RootState::Missing {
            path: PathBuf::from(r"E:\Music\Ovani")
        }
    );
    assert_eq!(st.availability(), RootAvailability::RootMissing);
    assert!(s.prune_unseen(root, gen_, st.availability()).is_err());
    assert!(s.get_root(root).unwrap().is_some());

    fake.mkdir(&key, "Music/Ovani");
    assert_eq!(state(&s, &fake, root), online(r"E:\Music\Ovani"));
}

#[test]
fn unreadable_root_is_kept_like_offline() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    fake.set_unreadable(&key, true);
    let st = state(&s, &fake, root);
    assert!(matches!(st, RootState::Unreadable { .. }), "{st:?}");
    assert_eq!(st.availability(), RootAvailability::VolumeOffline);
    assert!(matches!(
        add(&s, &fake, r"E:\Other"),
        Err(VolumeError::Unreadable { .. })
    ));
}

#[test]
fn child_of_existing_root_is_rejected_with_its_current_path() {
    let s = store();
    let (fake, key) = usb();
    add(&s, &fake, r"E:\Music").unwrap();
    fake.unplug(&key);
    fake.plug(&key, &["G:\\"]);
    let err = add(&s, &fake, r"G:\Music\Ovani").unwrap_err();
    assert!(
        matches!(&err, VolumeError::Covered { existing } if existing == r"G:\Music"),
        "{err:?}"
    );
    assert_eq!(err.to_string(), r"already covered by G:\Music");
    assert_eq!(s.list_roots().unwrap().len(), 1);
}

#[test]
fn parent_absorbs_existing_roots_and_keeps_their_tracks() {
    let s = store();
    let (fake, _) = usb();
    let ovani = added_id(add(&s, &fake, r"E:\Music\Ovani").unwrap());
    let sfx = added_id(add(&s, &fake, r"E:\Music\SFX").unwrap());
    let gen_ = s.begin_generation().unwrap();
    let (audio, location) = s
        .record_track(
            &AudioSpec {
                size: 5,
                crc32: 5,
                ..AudioSpec::default()
            },
            ovani,
            &LocationSource::Loose {
                rel_path: "Pack/a.wav".into(),
            },
            5,
            1,
            gen_,
        )
        .unwrap();

    let RootAdded::Added {
        root_id,
        absorbed,
        path,
    } = add(&s, &fake, r"E:\Music").unwrap()
    else {
        panic!("expected Added");
    };
    assert_eq!(absorbed, vec![ovani, sfx]);
    assert_eq!(path, PathBuf::from(r"E:\Music"));
    let roots = s.list_roots().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].id, root_id);
    let moved = s.get_location(location).unwrap().unwrap();
    assert_eq!(moved.audio_id, audio);
    assert_eq!(moved.root_id, root_id);
    assert_eq!(moved.rel_path.as_deref(), Some("Ovani/Pack/a.wav"));
}

#[test]
fn whole_volume_root_covers_everything_on_it() {
    let s = store();
    let (fake, _) = usb();
    let top = added_id(add(&s, &fake, "E:\\").unwrap());
    assert_eq!(s.get_root(top).unwrap().unwrap().rel_path, "");
    assert_eq!(state(&s, &fake, top), online("E:\\"));
    assert!(matches!(
        add(&s, &fake, r"E:\Music"),
        Err(VolumeError::Covered { .. })
    ));
}

#[test]
fn same_folder_names_on_different_volumes_are_independent() {
    let s = store();
    let (fake, _) = usb();
    let other = fake.add_local("{BBBB-2222}", "1111-2222", "Backup");
    fake.mkdir(&other, "Music/Ovani");
    fake.plug(&other, &["F:\\"]);
    let a = added_id(add(&s, &fake, r"E:\Music").unwrap());
    let b = added_id(add(&s, &fake, r"F:\Music\Ovani").unwrap());
    assert_ne!(a, b);
    assert_eq!(s.list_volumes().unwrap().len(), 2);
}

#[test]
fn subst_drive_is_the_folder_it_points_to() {
    let s = store();
    let (fake, _) = usb();
    fake.subst("S:", r"E:\Music");
    let root = added_id(add(&s, &fake, r"S:\Ovani").unwrap());
    let stored = s.get_root(root).unwrap().unwrap();
    assert_eq!(stored.rel_path, "Music/Ovani");
    assert_eq!(stored.display_path, r"S:\Ovani");
    // Resolved through the real volume, not the subst letter.
    assert_eq!(state(&s, &fake, root), online(r"E:\Music\Ovani"));
    assert!(matches!(
        add(&s, &fake, r"E:\Music\Ovani").unwrap(),
        RootAdded::AlreadyAdded { root_id, .. } if root_id == root
    ));
    assert!(matches!(
        add(&s, &fake, r"S:\").unwrap(),
        RootAdded::Added { absorbed, .. } if absorbed == vec![root]
    ));
}

#[test]
fn volume_without_mount_point_is_reached_through_its_guid_path() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    fake.plug(&key, &[]);
    assert_eq!(
        state(&s, &fake, root),
        RootState::Online {
            path: join_rel(&key_path(&key), "Music")
        }
    );
}

#[test]
fn unc_share_and_mapped_drive() {
    let s = store();
    let fake = FakeVolumes::new();
    let share = fake.add_share("NAS", "Media");
    fake.mkdir(&share, "Music/Library");
    fake.subst("Z:", r"\\nas\media");

    let root = added_id(add(&s, &fake, r"\\NAS\Media\Music").unwrap());
    let stored = s.get_root(root).unwrap().unwrap();
    assert_eq!(stored.rel_path, "Music");
    let volume = &s.list_volumes().unwrap()[0];
    assert_eq!(volume.volume_guid, r"\\nas\media");
    assert_eq!(key_kind(&volume.volume_guid), VolumeKind::Network);
    assert_eq!(state(&s, &fake, root), online(r"\\nas\media\Music"));

    // The mapped drive reaches the same share.
    assert!(matches!(
        add(&s, &fake, r"Z:\Music").unwrap(),
        RootAdded::AlreadyAdded { root_id, .. } if root_id == root
    ));
    assert!(matches!(
        add(&s, &fake, r"Z:\Music\Library"),
        Err(VolumeError::Covered { .. })
    ));

    fake.unplug(&share);
    let status = root_status(&s, &fake, root).unwrap().unwrap();
    assert_eq!(status.state, RootState::Offline);
    assert_eq!(status.volume_label, "Media");
    fake.plug(&share, &[]);
    assert_eq!(state(&s, &fake, root), online(r"\\nas\media\Music"));
}

#[test]
fn long_paths_round_trip() {
    let s = store();
    let (fake, key) = usb();
    let deep: Vec<String> = (0..20)
        .map(|i| format!("a-long-folder-name-{i:02}"))
        .collect();
    let rel = deep.join("/");
    fake.mkdir(&key, &rel);
    let path = format!(r"E:\{}", deep.join("\\"));
    assert!(path.len() > 400);
    let root = added_id(add(&s, &fake, &path).unwrap());
    assert_eq!(s.get_root(root).unwrap().unwrap().rel_path, rel);
    assert_eq!(state(&s, &fake, root), online(&path));
}

#[test]
fn empty_label_falls_back_to_the_drive() {
    let s = store();
    let fake = FakeVolumes::new();
    let key = fake.add_local("{CCCC}", "4790-F920", "");
    fake.mkdir(&key, "Ovani Music");
    fake.plug(&key, &["E:\\"]);
    let root = added_id(add(&s, &fake, r"E:\Ovani Music").unwrap());
    fake.unplug(&key);
    let status = root_status(&s, &fake, root).unwrap().unwrap();
    assert_eq!(status.volume_label, "E:");
}

#[test]
fn changed_guid_is_recognised_by_serial_and_label_and_rebound() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    fake.unplug(&key);
    let new_key = fake.rekey(&key, "{AAAA-9999}");
    fake.plug(&new_key, &["F:\\"]);

    assert_eq!(state(&s, &fake, root), online(r"F:\Music"));
    let online_ids = refresh_volumes(&s, &fake, 200).unwrap();
    let volumes = s.list_volumes().unwrap();
    assert_eq!(volumes.len(), 1);
    assert_eq!(online_ids, vec![volumes[0].id]);
    assert_eq!(volumes[0].volume_guid, new_key);
    assert_eq!(volumes[0].last_seen_at, 200);
    assert_eq!(state(&s, &fake, root), online(r"F:\Music"));
}

#[test]
fn add_root_rebinds_a_rekeyed_volume_instead_of_duplicating_it() {
    let s = store();
    let (fake, key) = usb();
    let music = added_id(add(&s, &fake, r"E:\Music\Ovani").unwrap());
    fake.unplug(&key);
    let new_key = fake.rekey(&key, "{AAAA-9999}");
    fake.plug(&new_key, &["E:\\"]);
    // A parent added after the GUID changed still absorbs the existing root.
    assert!(matches!(
        add(&s, &fake, r"E:\Music").unwrap(),
        RootAdded::Added { absorbed, .. } if absorbed == vec![music]
    ));
    let volumes = s.list_volumes().unwrap();
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0].volume_guid, new_key);
}

#[test]
fn ambiguous_serial_is_never_guessed() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    fake.unplug(&key);
    // Two unknown volumes with the same serial and label (e.g. cloned disks): no match.
    let a = fake.add_local("{DDDD}", "4790-F920", "Ovani");
    let b = fake.add_local("{EEEE}", "4790-F920", "Ovani");
    for k in [&a, &b] {
        fake.mkdir(k, "Music");
    }
    fake.plug(&a, &["F:\\"]);
    fake.plug(&b, &["G:\\"]);
    assert_eq!(state(&s, &fake, root), RootState::Offline);
    assert!(refresh_volumes(&s, &fake, 5).unwrap().is_empty());

    // Same serial but another label: not the same volume either.
    fake.unplug(&a);
    fake.unplug(&b);
    let c = fake.add_local("{FFFF}", "4790-F920", "Other");
    fake.mkdir(&c, "Music");
    fake.plug(&c, &["H:\\"]);
    assert_eq!(state(&s, &fake, root), RootState::Offline);

    // A zero / missing serial never matches.
    let fake2 = FakeVolumes::new();
    let s2 = store();
    let k = fake2.add_local("{1}", "0000-0000", "X");
    fake2.mkdir(&k, "M");
    fake2.plug(&k, &["E:\\"]);
    let r = added_id(add(&s2, &fake2, r"E:\M").unwrap());
    fake2.unplug(&k);
    let k2 = fake2.rekey(&k, "{2}");
    fake2.plug(&k2, &["E:\\"]);
    assert_eq!(state(&s2, &fake2, r), RootState::Offline);
}

#[test]
fn serial_fallback_never_steals_a_known_volume() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    // A second known volume with the same serial + label is online under its own key.
    let twin = fake.add_local("{TWIN}", "4790-F920", "Ovani");
    fake.mkdir(&twin, "Music");
    fake.plug(&twin, &["F:\\"]);
    let twin_root = added_id(add(&s, &fake, r"F:\Music").unwrap());
    fake.unplug(&key);
    assert_eq!(state(&s, &fake, root), RootState::Offline);
    assert_eq!(state(&s, &fake, twin_root), online(r"F:\Music"));
}

fn snapshot_statuses(s: &Store, fake: &FakeVolumes) -> Vec<RootStatus> {
    root_statuses(s, fake).unwrap()
}

#[test]
fn tracker_emits_online_offline_and_missing() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    let mut tracker = RootTracker::new();
    // Baseline: no events.
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());

    fake.unplug(&key);
    assert_eq!(
        tracker.update(&snapshot_statuses(&s, &fake)),
        vec![RootEvent::RootOffline {
            root_id: root,
            volume_label: "Ovani".into()
        }]
    );
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());

    fake.plug(&key, &["F:\\"]);
    assert_eq!(
        tracker.update(&snapshot_statuses(&s, &fake)),
        vec![RootEvent::RootOnline {
            root_id: root,
            path: PathBuf::from(r"F:\Music")
        }]
    );

    // A letter change while online (no unplug seen in between) is a new RootOnline.
    fake.plug(&key, &["G:\\"]);
    assert_eq!(
        tracker.update(&snapshot_statuses(&s, &fake)),
        vec![RootEvent::RootOnline {
            root_id: root,
            path: PathBuf::from(r"G:\Music")
        }]
    );

    fake.remove_dir(&key, "Music");
    assert_eq!(
        tracker.update(&snapshot_statuses(&s, &fake)),
        vec![RootEvent::RootMissing {
            root_id: root,
            path: PathBuf::from(r"G:\Music")
        }]
    );
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    fake.unplug(&key);
    assert!(matches!(
        tracker.update(&snapshot_statuses(&s, &fake))[..],
        [RootEvent::RootOffline { .. }]
    ));
    // Unreadable while offline-class is not a new event.
    fake.plug(&key, &["G:\\"]);
    fake.mkdir(&key, "Music");
    fake.set_unreadable(&key, true);
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    fake.set_unreadable(&key, false);
    assert!(matches!(
        tracker.update(&snapshot_statuses(&s, &fake))[..],
        [RootEvent::RootOnline { .. }]
    ));
}

#[test]
fn tracker_baselines_new_roots_and_forgets_removed_ones() {
    let s = store();
    let (fake, key) = usb();
    let mut tracker = RootTracker::new();
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    s.remove_root(root).unwrap();
    fake.unplug(&key);
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
}

#[test]
fn watcher_thread_reports_unplug_and_replug() {
    let store = Arc::new(std::sync::Mutex::new(store()));
    let fake = Arc::new(FakeVolumes::new());
    let key = fake.add_local("{AAAA-1111}", "4790-F920", "Ovani");
    fake.mkdir(&key, "Music");
    fake.plug(&key, &["E:\\"]);
    let root = {
        let s = store.lock().unwrap();
        added_id(add_root(&s, fake.as_ref(), Path::new(r"E:\Music"), 1).unwrap())
    };

    let loader = {
        let store = Arc::clone(&store);
        move || Ok(RootsSnapshot::load(&store.lock().unwrap())?)
    };
    let provider: Arc<dyn VolumeProvider> = fake.clone();
    let (watcher, events) =
        RootWatcher::spawn(provider, loader, Duration::from_millis(10)).unwrap();
    // Let the baseline poll run before changing anything.
    std::thread::sleep(Duration::from_millis(50));
    fake.unplug(&key);
    let wait = Duration::from_secs(5);
    assert_eq!(
        events.recv_timeout(wait).unwrap(),
        RootEvent::RootOffline {
            root_id: root,
            volume_label: "Ovani".into()
        }
    );
    fake.plug(&key, &["F:\\"]);
    assert_eq!(
        events.recv_timeout(wait).unwrap(),
        RootEvent::RootOnline {
            root_id: root,
            path: PathBuf::from(r"F:\Music")
        }
    );
    watcher.stop();
    // The sender is gone once the thread has stopped.
    assert!(events.recv_timeout(Duration::from_millis(50)).is_err());
}

#[test]
fn watcher_stops_on_drop() {
    let fake: Arc<dyn VolumeProvider> = Arc::new(FakeVolumes::new());
    let (watcher, events) = RootWatcher::spawn(
        fake,
        || Ok(RootsSnapshot::default()),
        Duration::from_secs(3600),
    )
    .unwrap();
    drop(watcher);
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(5)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
}

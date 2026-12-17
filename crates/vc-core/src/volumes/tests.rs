//! Volume and root tests with the fake provider.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::store::{
    AudioSpec, Generation, LocationSource, PruneReport, RootAvailability, RootId, Store, StoreError,
};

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
    // Displayed through the real volume's letter, not the subst letter.
    assert_eq!(stored.display_path, r"E:\Music\Ovani");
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
fn empty_label_falls_back_to_the_real_drive_not_a_subst_letter() {
    let s = store();
    let fake = FakeVolumes::new();
    let key = fake.add_local("{CCCC}", "4790-F920", "");
    fake.mkdir(&key, "Ovani Music");
    fake.plug(&key, &["E:\\"]);
    fake.subst("S:", r"E:\Ovani Music");
    let root = added_id(add(&s, &fake, r"S:\").unwrap());
    fake.unplug(&key);
    let status = root_status(&s, &fake, root).unwrap().unwrap();
    assert_eq!(status.volume_label, "E:");

    // A mapped network drive falls back to its share.
    let share = fake.add_share("NAS", "Media");
    fake.mkdir(&share, "Music");
    fake.subst("Z:", r"\\nas\media");
    let net = added_id(add(&s, &fake, r"Z:\Music").unwrap());
    assert_eq!(
        s.get_root(net).unwrap().unwrap().display_path,
        r"\\nas\media\Music"
    );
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

/// A scanned root with one track: `(root, generation of the completed scan)`.
fn scanned_root(s: &Store, fake: &FakeVolumes, path: &str) -> (RootId, Generation) {
    let root = added_id(add(s, fake, path).unwrap());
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
    (root, gen_)
}

#[test]
fn changed_guid_is_only_proposed_until_confirmed() {
    let s = store();
    let (fake, key) = usb();
    let (root, gen_) = scanned_root(&s, &fake, r"E:\Music");
    let volume_id = s.list_volumes().unwrap()[0].id;
    fake.unplug(&key);
    let new_key = fake.rekey(&key, "{AAAA-9999}");
    fake.plug(&new_key, &["F:\\"]);

    // Readable, but not trusted: pruning is refused.
    let st = state(&s, &fake, root);
    let RootState::Unconfirmed { path, rebind } = &st else {
        panic!("expected Unconfirmed, got {st:?}");
    };
    assert_eq!(path, &PathBuf::from(r"F:\Music"));
    assert_eq!(rebind.volume_id, volume_id);
    assert_eq!(rebind.key, new_key);
    assert_eq!(rebind.base_path, PathBuf::from("F:\\"));
    assert_eq!(st.availability(), RootAvailability::VolumeUnconfirmed);
    assert!(matches!(
        s.prune_unseen(root, gen_, st.availability()),
        Err(StoreError::PruneRefused(
            RootAvailability::VolumeUnconfirmed
        ))
    ));

    // refresh_volumes proposes, never rebinds.
    let refresh = refresh_volumes(&s, &fake, 200).unwrap();
    assert!(refresh.online.is_empty());
    assert_eq!(refresh.proposed, vec![rebind.clone()]);
    assert_eq!(s.list_volumes().unwrap()[0].volume_guid, key);

    // The user confirms: same row, new key, prunable.
    confirm_rebind(&s, &fake, volume_id, &rebind.key, 300).unwrap();
    let volumes = s.list_volumes().unwrap();
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0].id, volume_id);
    assert_eq!(volumes[0].volume_guid, new_key);
    assert_eq!(volumes[0].last_seen_at, 300);
    let st = state(&s, &fake, root);
    assert_eq!(st, online(r"F:\Music"));
    assert_eq!(
        s.prune_unseen(root, gen_, st.availability()).unwrap(),
        PruneReport::default()
    );
    assert_eq!(s.count_locations(root).unwrap(), 1);
    assert_eq!(
        refresh_volumes(&s, &fake, 400).unwrap(),
        VolumeRefresh {
            online: vec![volume_id],
            proposed: Vec::new(),
        }
    );
}

#[test]
fn clone_while_the_original_is_away_never_prunes_before_confirmation() {
    let s = store();
    let (fake, key) = usb();
    let (root, gen_) = scanned_root(&s, &fake, r"E:\Music");
    let volume_id = s.list_volumes().unwrap()[0].id;
    fake.unplug(&key);
    // A clone: same serial and label, its own GUID, lacking the scanned file's folder.
    let clone = fake.add_local("{C10E}", "4790-F920", "Ovani");
    fake.mkdir(&clone, "Music/SFX");
    fake.plug(&clone, &["E:\\"]);

    let status = root_status(&s, &fake, root).unwrap().unwrap();
    assert!(
        matches!(&status.state, RootState::Unconfirmed { rebind, .. } if rebind.key == clone),
        "{status:?}"
    );
    // The auto-rescan's prune is refused and every row and the stored key survive.
    assert!(
        s.prune_unseen(root, gen_, status.state.availability())
            .is_err()
    );
    assert_eq!(s.count_locations(root).unwrap(), 1);
    assert_eq!(refresh_volumes(&s, &fake, 5).unwrap().proposed.len(), 1);
    assert_eq!(s.list_volumes().unwrap()[0].volume_guid, key);

    // Adding a folder on the clone proposes instead of rebinding.
    let proposed = add(&s, &fake, r"E:\Music\SFX").unwrap();
    assert!(
        matches!(
            &proposed,
            RootAdded::RebindProposed { rebind, path }
                if rebind.volume_id == volume_id && rebind.key == clone
                    && path == &PathBuf::from(r"E:\Music\SFX")
        ),
        "{proposed:?}"
    );
    assert_eq!(s.list_roots().unwrap().len(), 1);
    assert_eq!(s.list_volumes().unwrap().len(), 1);

    // The user says it is another disk: it becomes its own volume and is never proposed again.
    let other = added_id(
        add_root_with(
            &s,
            &fake,
            Path::new(r"E:\Music\SFX"),
            6,
            SerialMatch::NewVolume,
        )
        .unwrap(),
    );
    let volumes = s.list_volumes().unwrap();
    assert_eq!(volumes.len(), 2);
    assert_eq!(volumes[0].volume_guid, key);
    assert_eq!(volumes[1].volume_guid, clone);
    assert_eq!(state(&s, &fake, root), RootState::Offline);
    assert_eq!(state(&s, &fake, other), online(r"E:\Music\SFX"));
    assert!(refresh_volumes(&s, &fake, 7).unwrap().proposed.is_empty());

    // The original comes back elsewhere: everything is still there.
    fake.plug(&key, &["F:\\"]);
    assert_eq!(state(&s, &fake, root), online(r"F:\Music"));
    assert_eq!(s.count_locations(root).unwrap(), 1);
}

#[test]
fn a_look_alike_volume_without_the_folder_is_offline_not_missing() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music\Ovani").unwrap());
    fake.unplug(&key);
    let clone = fake.add_local("{C10E}", "4790-F920", "Ovani");
    fake.plug(&clone, &["E:\\"]);
    assert_eq!(state(&s, &fake, root), RootState::Offline);
}

#[test]
fn confirm_rebind_refusals() {
    let s = store();
    let (fake, key) = usb();
    add(&s, &fake, r"E:\Music").unwrap();
    let volume_id = s.list_volumes().unwrap()[0].id;
    let other = fake.add_local("{BBBB}", "4790-F920", "Ovani");
    fake.plug(&other, &["F:\\"]);
    // The stored volume is connected under its own key.
    assert!(matches!(
        confirm_rebind(&s, &fake, volume_id, &other, 1),
        Err(VolumeError::RebindRefused(_))
    ));
    fake.unplug(&key);
    // Not connected.
    assert!(matches!(
        confirm_rebind(&s, &fake, volume_id, r"\\?\Volume{nope}\", 1),
        Err(VolumeError::RebindRefused(_))
    ));
    // Already another stored volume's key.
    fake.mkdir(&other, "X");
    add_root_with(&s, &fake, Path::new(r"F:\X"), 1, SerialMatch::NewVolume).unwrap();
    assert!(matches!(
        confirm_rebind(&s, &fake, volume_id, &other, 1),
        Err(VolumeError::Store(StoreError::Invalid(_)))
    ));
    assert_eq!(s.list_volumes().unwrap()[0].volume_guid, key);
}

#[test]
fn add_root_proposes_a_rebind_and_absorbs_after_confirmation() {
    let s = store();
    let (fake, key) = usb();
    let music = added_id(add(&s, &fake, r"E:\Music\Ovani").unwrap());
    fake.unplug(&key);
    let new_key = fake.rekey(&key, "{AAAA-9999}");
    fake.plug(&new_key, &["E:\\"]);
    let RootAdded::RebindProposed { rebind, .. } = add(&s, &fake, r"E:\Music").unwrap() else {
        panic!("expected a proposal");
    };
    assert_eq!(s.list_volumes().unwrap()[0].volume_guid, key);
    confirm_rebind(&s, &fake, rebind.volume_id, &rebind.key, 2).unwrap();
    // A parent added after the confirmed rebind still absorbs the existing root.
    assert!(matches!(
        add(&s, &fake, r"E:\Music").unwrap(),
        RootAdded::Added { absorbed, .. } if absorbed == vec![music]
    ));
    let volumes = s.list_volumes().unwrap();
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0].volume_guid, new_key);
}

/// [`FakeVolumes`] that counts `share` calls and can block them until released.
#[derive(Default)]
struct SlowShares {
    inner: FakeVolumes,
    share_calls: AtomicUsize,
    blocked: Mutex<bool>,
    released: Condvar,
}

impl SlowShares {
    fn block(&self, on: bool) {
        *self.blocked.lock().unwrap() = on;
        self.released.notify_all();
    }
}

impl VolumeProvider for SlowShares {
    fn locate(&self, path: &Path) -> Result<LocatedPath> {
        self.inner.locate(path)
    }
    fn mounted(&self) -> Result<Vec<VolumeInfo>> {
        self.inner.mounted()
    }
    fn share(&self, key: &str) -> Option<VolumeInfo> {
        self.share_calls.fetch_add(1, Ordering::SeqCst);
        let guard = self.blocked.lock().unwrap();
        let _unblocked = self
            .released
            .wait_timeout_while(guard, Duration::from_secs(30), |blocked| *blocked)
            .unwrap();
        self.inner.share(key)
    }
    fn dir_state(&self, path: &Path) -> DirState {
        self.inner.dir_state(path)
    }
}

#[test]
fn local_roots_never_wait_for_network_shares() {
    let s = store();
    let slow = SlowShares::default();
    let usb_key = slow.inner.add_local("{AAAA-1111}", "4790-F920", "Ovani");
    slow.inner.mkdir(&usb_key, "Music");
    slow.inner.plug(&usb_key, &["E:\\"]);
    let share = slow.inner.add_share("NAS", "Media");
    slow.inner.mkdir(&share, "Music");
    let net = added_id(add_root(&s, &slow, Path::new(r"\\nas\media\Music"), 1).unwrap());
    let local = added_id(add_root(&s, &slow, Path::new(r"E:\Music"), 1).unwrap());
    assert_eq!(slow.share_calls.load(Ordering::SeqCst), 0);

    // A local root's status does not touch the share; the share root's does, once.
    assert_eq!(
        root_status(&s, &slow, local).unwrap().unwrap().state,
        online(r"E:\Music")
    );
    assert_eq!(slow.share_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        root_status(&s, &slow, net).unwrap().unwrap().state,
        online(r"\\nas\media\Music")
    );
    assert_eq!(slow.share_calls.load(Ordering::SeqCst), 1);

    // Adding a local root on a rekeyed look-alike volume does not ask shares either.
    slow.inner.unplug(&usb_key);
    let new_key = slow.inner.rekey(&usb_key, "{AAAA-9999}");
    slow.inner.mkdir(&new_key, "Other");
    slow.inner.plug(&new_key, &["E:\\"]);
    assert!(matches!(
        add_root(&s, &slow, Path::new(r"E:\Other"), 2).unwrap(),
        RootAdded::RebindProposed { .. }
    ));
    assert_eq!(slow.share_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn watcher_stop_does_not_hang_on_a_blocked_share() {
    let s = store();
    let slow = Arc::new(SlowShares::default());
    let share = slow.inner.add_share("NAS", "Media");
    slow.inner.mkdir(&share, "Music");
    add_root(&s, slow.as_ref(), Path::new(r"\\nas\media\Music"), 1).unwrap();
    let snapshot = RootsSnapshot::load(&s).unwrap();
    slow.block(true);
    let provider: Arc<dyn VolumeProvider> = slow.clone();
    let (watcher, events) =
        RootWatcher::spawn(provider, move || Ok(snapshot.clone()), MIN_POLL_INTERVAL).unwrap();
    let start = Instant::now();
    while slow.share_calls.load(Ordering::SeqCst) == 0 {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "poll never started"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let start = Instant::now();
    assert!(!watcher.stop(), "the blocked thread is detached");
    assert!(start.elapsed() < STOP_TIMEOUT + Duration::from_secs(1));
    // Once the share answers, the detached thread exits without reporting anything.
    slow.block(false);
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(5)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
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
    assert_eq!(
        refresh_volumes(&s, &fake, 5).unwrap(),
        VolumeRefresh::default()
    );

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
    // Offline is reported on the second consecutive offline poll.
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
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
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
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
fn tracker_ignores_a_single_offline_poll() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    let mut tracker = RootTracker::new();
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    // A USB disk spinning up answers "not ready" for one poll: no flap.
    fake.set_unreadable(&key, true);
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    fake.set_unreadable(&key, false);
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    // One offline poll, then back under a new letter: only the new path is reported.
    fake.unplug(&key);
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    fake.plug(&key, &["F:\\"]);
    assert_eq!(
        tracker.update(&snapshot_statuses(&s, &fake)),
        vec![RootEvent::RootOnline {
            root_id: root,
            path: PathBuf::from(r"F:\Music")
        }]
    );
    // The offline count starts again after coming back.
    fake.unplug(&key);
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    assert_eq!(tracker.update(&snapshot_statuses(&s, &fake)).len(), 1);
}

#[test]
fn tracker_reports_an_unconfirmed_look_alike_once() {
    let s = store();
    let (fake, key) = usb();
    let root = added_id(add(&s, &fake, r"E:\Music").unwrap());
    let mut tracker = RootTracker::new();
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    fake.unplug(&key);
    let new_key = fake.rekey(&key, "{AAAA-9999}");
    fake.plug(&new_key, &["F:\\"]);
    let events = tracker.update(&snapshot_statuses(&s, &fake));
    assert!(
        matches!(
            &events[..],
            [RootEvent::RootUnconfirmed { root_id, path, rebind }]
                if *root_id == root && path == &PathBuf::from(r"F:\Music") && rebind.key == new_key
        ),
        "{events:?}"
    );
    assert!(tracker.update(&snapshot_statuses(&s, &fake)).is_empty());
    let volume_id = s.list_volumes().unwrap()[0].id;
    confirm_rebind(&s, &fake, volume_id, &new_key, 3).unwrap();
    assert_eq!(
        tracker.update(&snapshot_statuses(&s, &fake)),
        vec![RootEvent::RootOnline {
            root_id: root,
            path: PathBuf::from(r"F:\Music")
        }]
    );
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

    // The second load starts the second poll, so the baseline poll is complete by then.
    let (polled_tx, polled_rx) = std::sync::mpsc::channel();
    let loader = {
        let store = Arc::clone(&store);
        let mut loads = 0;
        move || {
            loads += 1;
            if loads == 2 {
                let _ = polled_tx.send(());
            }
            Ok(RootsSnapshot::load(&store.lock().unwrap())?)
        }
    };
    let provider: Arc<dyn VolumeProvider> = fake.clone();
    // Below the minimum: raised to MIN_POLL_INTERVAL.
    let (watcher, events) = RootWatcher::spawn(provider, loader, Duration::from_millis(1)).unwrap();
    polled_rx.recv_timeout(Duration::from_secs(5)).unwrap();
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
    assert!(watcher.stop());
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

#[test]
fn roots_absorbed_by_names_what_a_parent_would_merge_before_it_does() {
    let s = store();
    let (fake, key) = usb();
    fake.mkdir(&key, "Other");
    fake.mkdir(&key, "Music/Ovani/Pack");
    let ovani = added_id(add(&s, &fake, r"E:\Music\Ovani").unwrap());
    let sfx = added_id(add(&s, &fake, r"E:\Music\SFX").unwrap());
    let other = added_id(add(&s, &fake, r"E:\Other").unwrap());
    let below = |path: &str| roots_absorbed_by(&s, &fake, std::path::Path::new(path)).unwrap();
    assert_eq!(below(r"E:\Music"), vec![ovani, sfx]);
    assert_eq!(below(r"E:\"), vec![ovani, sfx, other]);
    // A root itself, a folder with no root below it, and a folder on an unknown drive absorb nothing.
    assert!(below(r"E:\Music\Ovani").is_empty());
    assert!(below(r"E:\Music\Ovani\Pack").is_empty());
    assert_eq!(s.list_roots().unwrap().len(), 3);
}

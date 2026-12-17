//! Scan acceptance tests. Every library is built at test time in a temp dir (generated sine WAVs, the CC0 corrupt /
//! empty fixtures, zips written with the `zip` crate) and mounted through `FakeVolumes`; a deterministic fake encoder
//! stands in for the model. Nothing outside the temp dirs is touched.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime};

use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use super::*;
use crate::audio::WindowConfig;
use crate::model::FEATURE_LEN;
use crate::search::{QueryVector, SearchIndex, SearchOptions};
use crate::store::{AudioId, EMBEDDING_DIM, GroupType, LocationKind, RootAvailability, TrackKind};
use crate::volumes::{self, FakeVolumes, RootAdded};

const MODEL: &str = "fake-model";

mod reindex;

// ---- fake encoder ----------------------------------------------------------------------------------------------

/// Deterministic encoder: each output value sums a slice of the features, so different audio gives different
/// vectors. Counts windows; can cancel a scan after a number of runs.
/// Any model other than [`MODEL`] rotates its rows by one dimension, so two models give different vectors (VC-21).
struct FakeEmbedder {
    model: String,
    windows: Arc<AtomicUsize>,
    runs: usize,
    cancel_after: Option<(usize, Arc<AtomicBool>)>,
}

impl AudioEmbedder for FakeEmbedder {
    fn model_id(&self) -> &str {
        &self.model
    }

    fn device(&self) -> String {
        "fake".into()
    }

    fn embed(&mut self, features: &[f32]) -> Result<Vec<Vec<f32>>, ModelError> {
        self.runs += 1;
        if let Some((after, flag)) = &self.cancel_after
            && self.runs >= *after
        {
            flag.store(true, Ordering::SeqCst);
        }
        let rows: Vec<Vec<f32>> = features
            .chunks_exact(FEATURE_LEN)
            .map(|f| {
                let step = FEATURE_LEN / EMBEDDING_DIM;
                let mut v: Vec<f32> = (0..EMBEDDING_DIM)
                    .map(|j| f[j * step..(j + 1) * step].iter().sum::<f32>() + j as f32 * 1e-3)
                    .collect();
                crate::model::l2_normalize(&mut v);
                if self.model != MODEL {
                    v.rotate_right(1);
                }
                v
            })
            .collect();
        self.windows.fetch_add(rows.len(), Ordering::SeqCst);
        Ok(rows)
    }
}

// ---- audio and zip builders ----------------------------------------------------------------------------------

/// A mono 16-bit 22.05 kHz sine WAV; `freq` makes each one distinct content.
fn sine(freq: f32, secs: f32) -> Vec<u8> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 22_050,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cur = Cursor::new(Vec::new());
    {
        let mut w = hound::WavWriter::new(&mut cur, spec).unwrap();
        let n = (secs * 22_050.0) as usize;
        for i in 0..n {
            let t = i as f32 / 22_050.0;
            let s = (t * freq * std::f32::consts::TAU).sin() * 0.3;
            w.write_sample((s * f32::from(i16::MAX)) as i16).unwrap();
        }
        w.finalize().unwrap();
    }
    cur.into_inner()
}

fn clip(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/audio")
        .join(name);
    fs::read(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()))
}

enum Item<'a> {
    File(&'a str, Vec<u8>),
    Encrypted(&'a str, Vec<u8>),
}

fn zip_bytes(items: Vec<Item<'_>>) -> Vec<u8> {
    use zip::unstable::write::FileOptionsExt;
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let base = SimpleFileOptions::default()
        .last_modified_time(zip::DateTime::from_date_and_time(2024, 1, 20, 10, 30, 0).unwrap());
    for item in items {
        match item {
            Item::File(p, data) => {
                w.start_file(p, base.compression_method(CompressionMethod::Deflated))
                    .unwrap();
                w.write_all(&data).unwrap();
            }
            Item::Encrypted(p, data) => {
                let opts = base
                    .compression_method(CompressionMethod::Deflated)
                    .with_deprecated_encryption(b"secret")
                    .unwrap();
                w.start_file(p, opts).unwrap();
                w.write_all(&data).unwrap();
            }
        }
    }
    w.finish().unwrap().into_inner()
}

// ---- library harness -----------------------------------------------------------------------------------------

struct Lib {
    _tmp: tempfile::TempDir,
    /// The library root folder (`<volume>/Music`).
    root_dir: PathBuf,
    fake: Arc<FakeVolumes>,
    key: String,
    root: RootId,
    windows: Arc<AtomicUsize>,
    ctx: ScanContext,
}

fn now() -> i64 {
    plan::unix_now()
}

impl Lib {
    fn new() -> Self {
        Self::with_embedder(None)
    }

    fn with_embedder(cancel_after: Option<(usize, Arc<AtomicBool>)>) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let vol = tmp.path().join("vol");
        let root_dir = vol.join("Music");
        fs::create_dir_all(&root_dir).unwrap();
        let fake = Arc::new(FakeVolumes::new());
        let key = fake.add_local("{11111111-2222-3333-4444-555555555555}", "ABCD-1234", "Lib");
        fake.plug(&key, &[&vol.to_string_lossy()]);
        fake.mkdir(&key, "Music");
        let db_path = tmp.path().join("library.db");
        let store = Store::open(&db_path).unwrap();
        let root = match volumes::add_root(&store, fake.as_ref(), &root_dir, now()).unwrap() {
            RootAdded::Added { root_id, .. } => root_id,
            other => panic!("unexpected {other:?}"),
        };
        let index = SearchIndex::load(&store, MODEL, WindowConfig::default()).unwrap();
        let windows = Arc::new(AtomicUsize::new(0));
        let embedder: Box<dyn AudioEmbedder> = Box::new(FakeEmbedder {
            model: MODEL.to_owned(),
            windows: Arc::clone(&windows),
            runs: 0,
            cancel_after,
        });
        let ctx = ScanContext {
            db_path,
            volumes: fake.clone(),
            embedder: Arc::new(Mutex::new(embedder)),
            index: Some(Arc::new(SharedIndex::new(index))),
            spool: Spool::new(tmp.path().join("spool")).with_headroom(0),
            config: ScanConfig {
                decode_threads: 2,
                batch_windows: 4,
                window_budget: 8,
                byte_budget: 4 << 20,
                ..ScanConfig::default()
            },
        };
        Self {
            _tmp: tmp,
            root_dir,
            fake,
            key,
            root,
            windows,
            ctx,
        }
    }

    fn path(&self, rel: &str) -> PathBuf {
        volumes::join_rel(&self.root_dir, rel)
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        let p = self.path(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
    }

    fn zip(&self, rel: &str, items: Vec<Item<'_>>) {
        self.write(rel, &zip_bytes(items));
    }

    /// Moves a file's mtime forward so a rewrite is always seen as a change.
    fn bump_mtime(&self, rel: &str) {
        let f = fs::File::options()
            .write(true)
            .open(self.path(rel))
            .unwrap();
        f.set_modified(SystemTime::now() + Duration::from_secs(120))
            .unwrap();
    }

    /// Replaces the encoder with a fake of `model` (sharing the window counter), optionally cancelling the next scan
    /// through `cancel_after = (runs, flag)`.
    fn use_model(&self, model: &str, cancel_after: Option<(usize, Arc<AtomicBool>)>) {
        *self.ctx.embedder.lock().unwrap() = Box::new(FakeEmbedder {
            model: model.to_owned(),
            windows: Arc::clone(&self.windows),
            runs: 0,
            cancel_after,
        });
    }

    fn store(&self) -> Store {
        Store::open(&self.ctx.db_path).unwrap()
    }

    fn scan_with(&self, cancel: &AtomicBool) -> ScanReport {
        scan_root(&self.ctx, self.root, cancel, &|_| {})
    }

    fn scan(&self) -> ScanReport {
        self.scan_with(&AtomicBool::new(false))
    }

    fn windows_embedded(&self) -> usize {
        self.windows.load(Ordering::SeqCst)
    }

    fn index(&self) -> &SharedIndex {
        self.ctx.index.as_deref().unwrap()
    }

    /// The live index answers exactly like one freshly loaded from the store.
    fn assert_index_fresh(&self) {
        let store = self.store();
        let fresh = SearchIndex::load(&store, MODEL, WindowConfig::default()).unwrap();
        let live = self.index().read();
        assert_eq!(live.window_count(), fresh.window_count());
        assert_eq!(live.audio_count(), fresh.audio_count());
        let opts = SearchOptions {
            online_roots: [self.root].into_iter().collect(),
            ..SearchOptions::default()
        };
        for seed in 0..3 {
            let q: Vec<f32> = (0..EMBEDDING_DIM)
                .map(|i| ((i * (seed + 1)) as f32 * 0.37).sin())
                .collect();
            let q = QueryVector::new(q).unwrap();
            let key = |r: &crate::search::ResultRow| {
                (
                    r.group_id,
                    r.audio_id,
                    r.name.clone(),
                    r.pack.clone(),
                    r.kind,
                    r.members.len(),
                    r.online,
                )
            };
            let a: Vec<_> = live.search(&q, &opts).rows.iter().map(key).collect();
            let b: Vec<_> = fresh.search(&q, &opts).rows.iter().map(key).collect();
            assert_eq!(a, b);
        }
    }
}

fn completed(r: &ScanReport) -> &PruneOutcome {
    match &r.outcome {
        ScanOutcome::Completed { prune } => prune,
        other => panic!("scan did not complete: {other:?} ({:?})", r.progress),
    }
}

fn pruned(r: &ScanReport) -> (usize, usize, usize) {
    match completed(r) {
        PruneOutcome::Pruned {
            locations_removed,
            containers_removed,
            audio_deleted,
            ..
        } => (*locations_removed, *containers_removed, *audio_deleted),
        other => panic!("not pruned: {other:?}"),
    }
}

fn audio_of(store: &Store, root: RootId, rel: &str) -> AudioId {
    store
        .find_loose_location(root, rel)
        .unwrap()
        .unwrap_or_else(|| panic!("no location for {rel}"))
        .audio_id
}

fn group_named<'g>(groups: &'g [crate::store::Group], name: &str) -> &'g crate::store::Group {
    groups.iter().find(|g| g.name == name).unwrap_or_else(|| {
        panic!(
            "no group {name}: {:?}",
            groups.iter().map(|g| &g.name).collect::<Vec<_>>()
        )
    })
}

/// A small mixed library: a song with versions, takes, a single, a zip and a nested zip, junk.
fn mixed(lib: &Lib) {
    lib.write(
        "Synthwave Pack/Neon Mall/Neon Mall Main.wav",
        &sine(220.0, 31.0),
    );
    lib.write(
        "Synthwave Pack/Neon Mall/Neon Mall Intensity 1.wav",
        &sine(230.0, 1.0),
    );
    lib.write(
        "Synthwave Pack/Neon Mall/Neon Mall Cut 30.wav",
        &sine(240.0, 1.0),
    );
    lib.write("Fight SFX/Sword Combo A.wav", &sine(500.0, 1.0));
    lib.write("Fight SFX/Sword Combo B.wav", &sine(510.0, 1.0));
    lib.write("Fight SFX/Sword Combo C.wav", &sine(520.0, 1.0));
    lib.write("Misc/Lonely Bell.wav", &sine(800.0, 1.5));
    // Junk: never counted, never an error.
    lib.write("Misc/._Lonely Bell.wav", b"apple double");
    lib.write("Misc/.DS_Store", b"x");
    lib.write("Misc/readme.pdf", b"%PDF");
    lib.write("__MACOSX/Misc/x.wav", b"junk");
    let inner = zip_bytes(vec![
        Item::File("Fire SFX/Fire Crackle.wav", sine(900.0, 1.0)),
        Item::File("__MACOSX/Fire SFX/._Fire Crackle.wav", b"junk".to_vec()),
    ]);
    lib.zip(
        "Zips/Ambient Pack-1705714678028.zip",
        vec![
            Item::File("Ambient Pack/Calm/Calm Main.wav", sine(300.0, 2.0)),
            Item::File("Ambient Pack/Calm/Calm Intensity 1.wav", sine(310.0, 1.0)),
            Item::File("Ambient Pack/Wind.wav", sine(320.0, 1.0)),
            Item::File("Ambient Pack/manual.pdf", b"%PDF".to_vec()),
            Item::File("Ambient Pack/Fire SFX.zip", inner),
        ],
    );
}

// ---- acceptance ----------------------------------------------------------------------------------------------

#[test]
fn first_scan_groups_songs_takes_singles_and_reads_zips() {
    let lib = Lib::new();
    mixed(&lib);
    let r = lib.scan();
    assert_eq!(pruned(&r), (0, 0, 0));
    let p = &r.progress;
    // 7 loose audio files + 4 entries (3 in the outer zip, 1 nested); junk and the PDF are not counted.
    assert_eq!((p.files_found, p.files_done), (11, 11), "{p:?}");
    assert_eq!((p.errors, p.skipped, p.duplicates), (0, 0, 0), "{p:?}");
    assert_eq!((p.zips_found, p.zips_opened, p.zips_done), (1, 1, 1));
    // Embedded: Neon Mall Main, 3 takes, the bell, Calm Main, Wind, Fire Crackle.
    assert_eq!(p.embedded, 8);
    assert_eq!(p.windows, 3 + 7, "Neon Mall Main is 31 s: three windows");
    assert_eq!(lib.windows_embedded(), 10);
    assert_eq!(p.device.as_deref(), Some("fake"));

    let s = lib.store();
    let groups = s.list_groups().unwrap();
    assert_eq!(groups.len(), 6, "{groups:?}");
    let neon = group_named(&groups, "Neon Mall");
    assert_eq!(neon.group_type, GroupType::Song);
    assert_eq!(neon.pack, "Synthwave Pack");
    assert_eq!(neon.kind, TrackKind::Music);
    let main = audio_of(&s, lib.root, "Synthwave Pack/Neon Mall/Neon Mall Main.wav");
    assert_eq!(neon.main_audio_id, Some(main));
    let labels: Vec<(&str, bool)> = neon
        .members
        .iter()
        .map(|m| (m.label.as_str(), m.embedded))
        .collect();
    assert_eq!(
        labels,
        [("Main", true), ("Intensity 1", false), ("Cut 30", false)]
    );
    for m in &neon.members {
        assert_eq!(s.has_embeddings(m.audio_id, MODEL).unwrap(), m.embedded);
    }
    assert_eq!(s.embedding_windows(main, MODEL).unwrap().len(), 3);

    let sword = group_named(&groups, "Sword Combo");
    assert_eq!(sword.group_type, GroupType::Takes);
    assert_eq!(sword.kind, TrackKind::Sfx);
    assert_eq!(sword.pack, "Fight SFX");
    assert!(sword.members.iter().all(|m| m.embedded) && sword.members.len() == 3);

    let bell = group_named(&groups, "Lonely Bell");
    assert_eq!(
        (bell.group_type, bell.kind),
        (GroupType::Single, TrackKind::Sfx)
    );

    let calm = group_named(&groups, "Calm");
    assert_eq!(calm.group_type, GroupType::Song);
    assert_eq!(calm.pack, "Ambient Pack", "zip vendor timestamp stripped");
    let fire = group_named(&groups, "Fire Crackle");
    assert_eq!(
        fire.pack, "Fire SFX",
        "nested entries take the inner zip's pack"
    );
    assert_eq!(fire.kind, TrackKind::Sfx);
    let fire_loc = s.locations_for_audio(fire.members[0].audio_id).unwrap();
    assert_eq!(fire_loc[0].kind, LocationKind::Nested);
    assert!(s.list_scan_errors(lib.root).unwrap().is_empty());
    lib.assert_index_fresh();
    assert_eq!(lib.index().read().audio_count(), 8);
}

#[test]
fn noop_rescan_reads_no_audio_and_opens_no_zips() {
    let lib = Lib::new();
    mixed(&lib);
    completed(&lib.scan());
    let before = lib.windows_embedded();
    let r = lib.scan();
    assert_eq!(pruned(&r), (0, 0, 0));
    let p = &r.progress;
    assert_eq!((p.embedded, p.errors, p.zips_opened), (0, 0, 0), "{p:?}");
    assert_eq!(
        (p.zips_skipped, p.skipped, p.files_done),
        (1, 7, 7),
        "{p:?}"
    );
    assert_eq!(lib.windows_embedded(), before);

    // Proof that the zip is not opened: replace its bytes with garbage of the same size and mtime.
    let zip = lib.path("Zips/Ambient Pack-1705714678028.zip");
    let meta = fs::metadata(&zip).unwrap();
    fs::write(&zip, vec![0u8; meta.len() as usize]).unwrap();
    fs::File::options()
        .write(true)
        .open(&zip)
        .unwrap()
        .set_modified(meta.modified().unwrap())
        .unwrap();
    let r = lib.scan();
    assert_eq!(pruned(&r), (0, 0, 0));
    assert_eq!((r.progress.errors, r.progress.zips_opened), (0, 0));
    lib.assert_index_fresh();
}

#[test]
fn modified_loose_file_is_re_embedded_and_old_content_collected() {
    let lib = Lib::new();
    mixed(&lib);
    completed(&lib.scan());
    let s = lib.store();
    let old = audio_of(&s, lib.root, "Misc/Lonely Bell.wav");
    lib.write("Misc/Lonely Bell.wav", &sine(810.0, 1.5));
    lib.bump_mtime("Misc/Lonely Bell.wav");
    let r = lib.scan();
    assert_eq!(r.progress.embedded, 1);
    assert_eq!(pruned(&r), (0, 0, 1), "the old content is collected");
    let new = audio_of(&s, lib.root, "Misc/Lonely Bell.wav");
    assert_ne!(new, old);
    assert!(s.get_audio(old).unwrap().is_none());
    assert!(s.has_embeddings(new, MODEL).unwrap());
    lib.assert_index_fresh();
}

#[test]
fn replaced_zip_keeps_unchanged_entries_and_re_embeds_changed_ones() {
    let lib = Lib::new();
    lib.zip(
        "Pack.zip",
        vec![
            Item::File("Pack/Keep.wav", sine(400.0, 1.0)),
            Item::File("Pack/Change.wav", sine(410.0, 1.0)),
            Item::File("Pack/Gone.wav", sine(420.0, 1.0)),
        ],
    );
    completed(&lib.scan());
    let s = lib.store();
    let keep = sine(400.0, 1.0);
    let keep_before = s
        .find_audio(keep.len() as i64, crate::audio::crc32_of(&keep))
        .unwrap()
        .unwrap()
        .id;
    s.star_group(s.group_of_audio(keep_before).unwrap().unwrap(), 7)
        .unwrap();
    lib.zip(
        "Pack.zip",
        vec![
            Item::File("Pack/Keep.wav", sine(400.0, 1.0)),
            Item::File("Pack/Change.wav", sine(415.0, 1.0)),
            Item::File("Pack/New.wav", sine(430.0, 1.0)),
        ],
    );
    lib.bump_mtime("Pack.zip");
    let r = lib.scan();
    assert_eq!(r.progress.zips_opened, 1);
    assert_eq!(r.progress.embedded, 2, "only the changed and the new entry");
    let (locations, _, audio) = pruned(&r);
    assert_eq!(
        (locations, audio),
        (1, 2),
        "Gone.wav's location; old Change + Gone content"
    );
    assert!(s.has_embeddings(keep_before, MODEL).unwrap());
    assert_eq!(
        s.group_of_audio(keep_before)
            .unwrap()
            .map(|g| s.is_starred(g).unwrap()),
        Some(true)
    );
    lib.assert_index_fresh();
}

#[test]
fn moved_file_and_renamed_zip_keep_embeddings_groups_and_stars() {
    let lib = Lib::new();
    lib.write("A/Rain.wav", &sine(600.0, 1.0));
    lib.zip(
        "Old Name.zip",
        vec![Item::File("Pack/Thunder.wav", sine(610.0, 1.0))],
    );
    completed(&lib.scan());
    let s = lib.store();
    let rain = audio_of(&s, lib.root, "A/Rain.wav");
    let rain_group = s.group_of_audio(rain).unwrap().unwrap();
    s.star_group(rain_group, 5).unwrap();
    let windows = lib.windows_embedded();

    fs::create_dir_all(lib.path("B")).unwrap();
    fs::rename(lib.path("A/Rain.wav"), lib.path("B/Rain.wav")).unwrap();
    fs::rename(lib.path("Old Name.zip"), lib.path("New Name.zip")).unwrap();
    let r = lib.scan();
    assert_eq!(r.progress.embedded, 0);
    assert_eq!(r.progress.duplicates, 2);
    assert_eq!(lib.windows_embedded(), windows, "nothing re-embedded");
    let (locations, containers, audio) = pruned(&r);
    // A/Rain.wav, and the entry of the old zip (removed with it).
    assert_eq!((locations, containers, audio), (2, 1, 0));
    assert_eq!(audio_of(&s, lib.root, "B/Rain.wav"), rain);
    assert_eq!(s.group_of_audio(rain).unwrap(), Some(rain_group));
    assert!(s.is_starred(rain_group).unwrap());
    assert_eq!(s.count_audio().unwrap(), 2);
    lib.assert_index_fresh();
}

#[test]
fn same_audio_loose_in_zip_and_nested_is_embedded_once_with_three_locations() {
    let lib = Lib::new();
    let bytes = sine(700.0, 2.0);
    lib.write("Loose/Hit.wav", &bytes);
    let inner = zip_bytes(vec![Item::File("Inner/Hit.wav", bytes.clone())]);
    lib.zip(
        "Outer.zip",
        vec![
            Item::File("Outer/Hit.wav", bytes.clone()),
            Item::File("Inner.zip", inner),
        ],
    );
    let r = lib.scan();
    completed(&r);
    assert_eq!(r.progress.embedded, 1);
    assert_eq!(r.progress.duplicates, 2);
    assert_eq!(lib.windows_embedded(), 1);
    let s = lib.store();
    assert_eq!(s.count_audio().unwrap(), 1);
    let a = audio_of(&s, lib.root, "Loose/Hit.wav");
    let kinds: BTreeSet<LocationKind> = s
        .locations_for_audio(a)
        .unwrap()
        .iter()
        .map(|l| l.kind)
        .collect();
    assert_eq!(
        kinds,
        [LocationKind::Loose, LocationKind::Zip, LocationKind::Nested].into()
    );
    assert_eq!(s.list_groups().unwrap().len(), 1);
    lib.assert_index_fresh();
    let opts = SearchOptions::default();
    let q = QueryVector::new(vec![1.0; EMBEDDING_DIM]).unwrap();
    assert_eq!(
        lib.index().read().search(&q, &opts).rows.len(),
        1,
        "shown once"
    );
}

#[test]
fn deleted_file_is_pruned_and_leaves_the_index() {
    let lib = Lib::new();
    mixed(&lib);
    completed(&lib.scan());
    let s = lib.store();
    let bell = audio_of(&s, lib.root, "Misc/Lonely Bell.wav");
    fs::remove_file(lib.path("Misc/Lonely Bell.wav")).unwrap();
    let r = lib.scan();
    assert_eq!(pruned(&r), (1, 0, 1));
    assert!(s.get_audio(bell).unwrap().is_none());
    assert!(
        lib.index()
            .read()
            .more_like_this_query(crate::store::GroupId(i64::MAX), None)
            .is_err()
    );
    lib.assert_index_fresh();
    assert_eq!(lib.index().read().audio_count(), 7);
}

#[test]
fn offline_or_unconfirmed_volume_is_never_pruned() {
    let lib = Lib::new();
    mixed(&lib);
    completed(&lib.scan());
    let s = lib.store();
    let locations = s.count_locations(lib.root).unwrap();
    fs::remove_file(lib.path("Misc/Lonely Bell.wav")).unwrap();

    lib.fake.unplug(&lib.key);
    let r = lib.scan();
    assert_eq!(r.outcome, ScanOutcome::Offline);
    assert_eq!(s.count_locations(lib.root).unwrap(), locations);

    // The disk comes back with another volume GUID (same serial and label): readable, but not trusted for pruning.
    let vol = lib
        .root_dir
        .parent()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let new_key = lib
        .fake
        .rekey(&lib.key, "{99999999-2222-3333-4444-555555555555}");
    lib.fake.plug(&new_key, &[&vol]);
    let r = lib.scan();
    assert_eq!(
        completed(&r),
        &PruneOutcome::Skipped(RootAvailability::VolumeUnconfirmed)
    );
    assert_eq!(s.count_locations(lib.root).unwrap(), locations);
}

#[test]
fn vanished_root_asks_and_deletes_nothing_until_confirmed() {
    let lib = Lib::new();
    mixed(&lib);
    completed(&lib.scan());
    let s = lib.store();
    let audio = s.count_audio().unwrap();
    fs::remove_dir_all(&lib.root_dir).unwrap();
    lib.fake.remove_dir(&lib.key, "Music");
    let r = lib.scan();
    assert!(
        matches!(r.outcome, ScanOutcome::RootMissing { .. }),
        "{:?}",
        r.outcome
    );
    assert_eq!(r.missing_path.as_deref(), Some(lib.root_dir.as_path()));
    assert_eq!(s.count_audio().unwrap(), audio);
    assert_eq!(s.get_root(lib.root).unwrap().map(|r| r.id), Some(lib.root));
}

#[test]
fn cancel_mid_scan_then_resume_embeds_only_what_is_missing() {
    let cancel = Arc::new(AtomicBool::new(false));
    let lib = Lib::with_embedder(Some((2, Arc::clone(&cancel))));
    for i in 0..12 {
        lib.write(
            &format!("Hits/Hit {i:02} Solo.wav"),
            &sine(1000.0 + 37.0 * i as f32, 1.0),
        );
    }
    lib.zip(
        "Pack.zip",
        (0..6)
            .map(|i| {
                Item::File(
                    Box::leak(format!("P/Z{i}.wav").into_boxed_str()),
                    sine(2000.0 + 41.0 * i as f32, 1.0),
                )
            })
            .collect(),
    );
    lib.write("Hits/Gone.wav", &sine(3000.0, 1.0));
    completed_or_cancelled(&lib.scan_with(&cancel), true);
    let s = lib.store();
    let committed_first = s
        .list_groups()
        .unwrap()
        .iter()
        .filter(|g| s.has_embeddings(g.members[0].audio_id, MODEL).unwrap())
        .count();
    assert!(
        committed_first < 19,
        "the cancel must stop the scan early ({committed_first} committed)"
    );
    // Cancelled: nothing is pruned even though a file vanished meanwhile.
    fs::remove_file(lib.path("Hits/Gone.wav")).unwrap();
    let gone_still_there = s
        .find_loose_location(lib.root, "Hits/Gone.wav")
        .unwrap()
        .is_some();

    cancel.store(false, Ordering::SeqCst);
    // From now on the embedder no longer cancels (its counter is past the threshold, but the flag is ours).
    let lib_resume = &lib;
    let flag = AtomicBool::new(false);
    let r = scan_root(&lib_resume.ctx, lib_resume.root, &flag, &|_| {});
    let prune = completed(&r).clone();
    let s = lib.store();
    let embedded_total: usize = s
        .list_groups()
        .unwrap()
        .iter()
        .filter(|g| s.has_embeddings(g.members[0].audio_id, MODEL).unwrap())
        .count();
    assert_eq!(embedded_total, 18, "12 loose + 6 zip entries");
    assert_eq!(
        r.progress.embedded as usize,
        18 - committed_first,
        "committed tracks are not embedded again"
    );
    assert_eq!(
        s.find_loose_location(lib.root, "Hits/Gone.wav").unwrap(),
        None
    );
    if gone_still_there {
        assert!(
            matches!(
                prune,
                PruneOutcome::Pruned {
                    locations_removed: 1,
                    ..
                }
            ),
            "{prune:?}"
        );
    }
    lib.assert_index_fresh();
}

fn completed_or_cancelled(r: &ScanReport, expect_cancel: bool) {
    if expect_cancel {
        assert_eq!(r.outcome, ScanOutcome::Cancelled, "{:?}", r.progress);
    } else {
        completed(r);
    }
}

#[test]
fn corrupt_files_are_counted_and_recorded_without_stopping_the_scan() {
    let lib = Lib::new();
    lib.write("Bad/corrupt.mp3", &clip("corrupt_garbage.mp3"));
    lib.write("Bad/empty.wav", &clip("empty_zero_length.wav"));
    lib.write("Good/fine.wav", &sine(440.0, 1.0));
    lib.zip(
        "Mixed.zip",
        vec![
            // Not the same bytes as the loose corrupt file (identical content would be tried once only).
            Item::File(
                "M/broken.mp3",
                [clip("corrupt_garbage.mp3"), b"!".to_vec()].concat(),
            ),
            Item::File("M/ok.wav", sine(450.0, 1.0)),
            Item::Encrypted("M/secret.wav", sine(460.0, 1.0)),
        ],
    );
    let r = lib.scan();
    completed(&r);
    assert_eq!(
        r.progress.errors,
        4,
        "{:?}",
        lib.store().list_scan_errors(lib.root).unwrap()
    );
    assert_eq!(r.progress.embedded, 2);
    assert_eq!(r.progress.files_done, r.progress.files_found);
    let s = lib.store();
    let errors = s.list_scan_errors(lib.root).unwrap();
    let in_zip = errors.iter().filter(|e| e.container_id.is_some()).count();
    assert_eq!((errors.len(), in_zip), (4, 2));
    assert!(
        errors
            .iter()
            .any(|e| e.location == "Mixed.zip > M/secret.wav" && e.error.contains("encrypted"))
    );

    // A rescan skips the unchanged zip but keeps its errors; loose errors are re-checked, not duplicated.
    let r = lib.scan();
    completed(&r);
    assert_eq!(r.progress.zips_opened, 0);
    assert_eq!(r.progress.errors, 2);
    assert_eq!(s.list_scan_errors(lib.root).unwrap().len(), 4);
}

#[test]
fn junk_and_non_audio_are_ignored_silently_everywhere() {
    let lib = Lib::new();
    lib.write("._Hidden.wav", b"apple double");
    lib.write("__MACOSX/a.wav", b"x");
    lib.write("Notes/readme.txt", b"hello");
    lib.write("Notes/cover.png", b"png");
    lib.zip(
        "J.zip",
        vec![
            Item::File("__MACOSX/J/._a.wav", b"x".to_vec()),
            Item::File("J/.DS_Store", b"x".to_vec()),
            Item::File("J/a.wav", sine(450.0, 1.0)),
        ],
    );
    let r = lib.scan();
    completed(&r);
    assert_eq!(
        (r.progress.files_found, r.progress.errors),
        (1, 0),
        "{:?}",
        r.progress
    );
}

#[test]
fn too_deep_and_spool_cleanup() {
    let lib = Lib::new();
    let deepest = zip_bytes(vec![Item::File("d.wav", sine(470.0, 1.0))]);
    let inner = zip_bytes(vec![
        Item::File("i.wav", sine(480.0, 1.0)),
        Item::File("deep.zip", deepest),
    ]);
    lib.zip("Outer.zip", vec![Item::File("inner.zip", inner)]);
    let r = lib.scan();
    completed(&r);
    assert_eq!(r.progress.embedded, 1);
    assert_eq!(r.progress.errors, 1);
    let errors = lib.store().list_scan_errors(lib.root).unwrap();
    assert!(
        errors[0].location.ends_with("inner.zip > deep.zip"),
        "{errors:?}"
    );
    let spool = lib.ctx.spool.dir();
    let left = fs::read_dir(spool).map(|d| d.count()).unwrap_or(0);
    assert_eq!(left, 0, "spooled inner zips are deleted after use");
}

#[test]
fn queue_runs_one_scan_at_a_time_without_duplicates() {
    let lib = Lib::new();
    mixed(&lib);
    // A second root on the same volume.
    let other_dir = lib.root_dir.parent().unwrap().join("Other");
    fs::create_dir_all(&other_dir).unwrap();
    fs::write(other_dir.join("x.wav"), sine(1500.0, 1.0)).unwrap();
    lib.fake.mkdir(&lib.key, "Other");
    let other = match volumes::add_root(&lib.store(), lib.fake.as_ref(), &other_dir, now()).unwrap()
    {
        RootAdded::Added { root_id, .. } => root_id,
        other => panic!("{other:?}"),
    };

    let Lib {
        ctx, root, _tmp, ..
    } = lib;
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let queue = ScanQueue::start(ctx, move |e| {
        let _ = tx.lock().unwrap().send(e);
    });
    assert_eq!(queue.enqueue(root), Enqueued::Queued);
    let second = queue.enqueue(root);
    assert!(
        matches!(second, Enqueued::AlreadyQueued | Enqueued::Running),
        "{second:?}"
    );
    assert_eq!(queue.enqueue(other), Enqueued::Queued);
    let mut finished = Vec::new();
    let mut running_seen = HashSet::new();
    while finished.len() < 2 {
        match rx.recv_timeout(Duration::from_secs(120)).unwrap() {
            ScanEvent::Finished(r) => finished.push(r),
            ScanEvent::Queue(q) => {
                running_seen.extend(q.running);
                assert!(q.pending.len() <= 2);
            }
            ScanEvent::Progress(_) => {}
        }
    }
    assert_eq!(
        finished.iter().map(|r| r.root_id).collect::<Vec<_>>(),
        [root, other]
    );
    assert!(
        finished
            .iter()
            .all(|r| matches!(r.outcome, ScanOutcome::Completed { .. }))
    );
    assert_eq!(running_seen, [root, other].into());
    let snap = queue.snapshot();
    assert_eq!((snap.running, snap.pending.len()), (None, 0));
    queue.shutdown();
}

/// A scanned library whose root folder then vanished, after a queue scan reported it missing: the root awaits the
/// user's decision.
struct AwaitingMissing {
    _tmp: tempfile::TempDir,
    root_dir: PathBuf,
    fake: Arc<FakeVolumes>,
    key: String,
    root: RootId,
    db: PathBuf,
    index: Arc<SharedIndex>,
    queue: ScanQueue,
    audio: i64,
    indexed: usize,
}

fn awaiting_missing() -> AwaitingMissing {
    let lib = Lib::new();
    mixed(&lib);
    completed(&lib.scan());
    fs::remove_dir_all(&lib.root_dir).unwrap();
    lib.fake.remove_dir(&lib.key, "Music");
    let Lib {
        ctx,
        root,
        _tmp,
        root_dir,
        fake,
        key,
        ..
    } = lib;
    let db = ctx.db_path.clone();
    let index = ctx.index.clone().unwrap();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let queue = ScanQueue::start(ctx, move |e| {
        if let ScanEvent::Finished(r) = e {
            let _ = tx.lock().unwrap().send(r);
        }
    });
    queue.enqueue(root);
    let r = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert!(matches!(r.outcome, ScanOutcome::RootMissing { .. }));
    let snap = queue.snapshot();
    assert_eq!(snap.awaiting_confirmation.len(), 1);
    assert_eq!(snap.awaiting_confirmation[0].root_id, root);
    let audio = Store::open(&db).unwrap().count_audio().unwrap();
    assert!(audio > 0, "nothing deleted before confirmation");
    let indexed = index.read().audio_count();
    AwaitingMissing {
        _tmp,
        root_dir,
        fake,
        key,
        root,
        db,
        index,
        queue,
        audio,
        indexed,
    }
}

impl AwaitingMissing {
    /// Nothing was deleted and the root still awaits a decision.
    fn assert_untouched(&self) {
        let s = Store::open(&self.db).unwrap();
        assert_eq!(s.count_audio().unwrap(), self.audio);
        assert!(s.get_root(self.root).unwrap().is_some());
        assert_eq!(self.index.read().audio_count(), self.indexed);
        let snap = self.queue.snapshot();
        assert_eq!(snap.awaiting_confirmation.len(), 1);
        assert_eq!(snap.awaiting_confirmation[0].root_id, self.root);
    }
}

#[test]
fn queue_holds_a_missing_root_for_confirmation_then_removes_it() {
    let m = awaiting_missing();
    let gc = m.queue.resolve_missing_root(m.root, true).unwrap().unwrap();
    assert_eq!(gc.audio_deleted, 11, "7 loose files and 4 zip entries");
    let s = Store::open(&m.db).unwrap();
    assert_eq!(s.count_audio().unwrap(), 0);
    assert!(s.get_root(m.root).unwrap().is_none());
    assert_eq!(m.index.read().audio_count(), 0);
    assert!(m.queue.snapshot().awaiting_confirmation.is_empty());
}

#[test]
fn resolving_a_missing_root_whose_folder_is_back_deletes_nothing() {
    let m = awaiting_missing();
    fs::create_dir_all(&m.root_dir).unwrap();
    m.fake.mkdir(&m.key, "Music");
    let err = m.queue.resolve_missing_root(m.root, true).unwrap_err();
    assert!(matches!(err, ResolveMissingError::NotMissing), "{err:?}");
    m.assert_untouched();
}

#[test]
fn resolving_a_missing_root_whose_drive_is_unplugged_deletes_nothing() {
    let m = awaiting_missing();
    m.fake.unplug(&m.key);
    let err = m.queue.resolve_missing_root(m.root, true).unwrap_err();
    assert!(matches!(err, ResolveMissingError::NotMissing), "{err:?}");
    m.assert_untouched();
}

#[test]
fn resolving_a_root_that_is_not_awaiting_is_refused() {
    let m = awaiting_missing();
    for remove in [true, false] {
        let err = m
            .queue
            .resolve_missing_root(RootId(m.root.0 + 1000), remove)
            .unwrap_err();
        assert!(matches!(err, ResolveMissingError::NotAwaiting), "{err:?}");
    }
    m.assert_untouched();
    // Keeping it resolves the prompt; a second answer is refused.
    assert!(
        m.queue
            .resolve_missing_root(m.root, false)
            .unwrap()
            .is_none()
    );
    assert!(m.queue.snapshot().awaiting_confirmation.is_empty());
    let err = m.queue.resolve_missing_root(m.root, true).unwrap_err();
    assert!(matches!(err, ResolveMissingError::NotAwaiting), "{err:?}");
    let s = Store::open(&m.db).unwrap();
    assert_eq!(s.count_audio().unwrap(), m.audio);
    assert!(s.get_root(m.root).unwrap().is_some());
}

#[test]
fn inner_zip_that_became_unreadable_keeps_what_was_stored_inside_it() {
    let lib = Lib::new();
    let inner = zip_bytes(vec![Item::File("In/Deep.wav", sine(1230.0, 1.0))]);
    lib.zip(
        "Outer.zip",
        vec![
            Item::File("Inner.zip", inner.clone()),
            Item::File("A.wav", sine(1240.0, 1.0)),
        ],
    );
    completed(&lib.scan());
    let nested = |s: &Store| {
        s.list_groups()
            .unwrap()
            .iter()
            .flat_map(|g| g.members.iter().map(|m| m.audio_id).collect::<Vec<_>>())
            .flat_map(|a| s.locations_for_audio(a).unwrap())
            .filter(|l| l.kind == LocationKind::Nested)
            .count()
    };
    assert_eq!(nested(&lib.store()), 1);
    // The inner zip is now encrypted: it fails its check before anything is read from it.
    lib.zip(
        "Outer.zip",
        vec![
            Item::Encrypted("Inner.zip", inner),
            Item::File("A.wav", sine(1240.0, 1.0)),
        ],
    );
    lib.bump_mtime("Outer.zip");
    let r = lib.scan();
    assert_eq!(pruned(&r), (0, 0, 0));
    let s = lib.store();
    assert_eq!(nested(&s), 1, "the stored entry is kept");
    assert!(
        s.list_scan_errors(lib.root)
            .unwrap()
            .iter()
            .any(|e| e.location == "Outer.zip > Inner.zip" && e.error.contains("encrypted")),
        "the failure is reported"
    );
    lib.assert_index_fresh();
}

#[test]
fn changed_outer_zip_does_not_respool_an_unchanged_inner_zip() {
    let mut lib = Lib::new();
    let inner = zip_bytes(vec![Item::File("In/Deep.wav", sine(1200.0, 1.0))]);
    lib.zip(
        "Outer.zip",
        vec![
            Item::File("Inner.zip", inner.clone()),
            Item::File("A.wav", sine(1210.0, 1.0)),
        ],
    );
    completed(&lib.scan());
    lib.zip(
        "Outer.zip",
        vec![
            Item::File("Inner.zip", inner),
            Item::File("A.wav", sine(1210.0, 1.0)),
            Item::File("B.wav", sine(1220.0, 1.0)),
        ],
    );
    lib.bump_mtime("Outer.zip");
    // Spooling would now fail (the spool "directory" is a file): any attempt shows up as an error.
    let blocker = lib.root_dir.parent().unwrap().join("spool-blocker");
    fs::write(&blocker, b"x").unwrap();
    lib.ctx.spool = Spool::new(&blocker);
    let r = lib.scan();
    assert_eq!(pruned(&r), (0, 0, 0));
    let p = &r.progress;
    assert_eq!((p.errors, p.embedded, p.zips_opened), (0, 1, 1), "{p:?}");
    let s = lib.store();
    let nested = s
        .list_groups()
        .unwrap()
        .iter()
        .flat_map(|g| g.members.iter().map(|m| m.audio_id).collect::<Vec<_>>())
        .flat_map(|a| s.locations_for_audio(a).unwrap())
        .filter(|l| l.kind == LocationKind::Nested)
        .count();
    assert_eq!(nested, 1);
    lib.assert_index_fresh();
}

#[test]
fn a_missing_root_noted_by_the_watcher_goes_through_the_same_decision() {
    let m = awaiting_missing();
    // Already awaiting: noting it again changes nothing.
    assert!(!m.queue.note_missing_root(m.root, PathBuf::from("gone")));
    m.queue.resolve_missing_root(m.root, false).unwrap();
    assert!(m.queue.snapshot().awaiting_confirmation.is_empty());
    // Not awaiting (the watcher saw it, not a scan): noted, then resolved like any other.
    assert!(m.queue.note_missing_root(m.root, PathBuf::from("gone")));
    assert_eq!(m.queue.snapshot().awaiting_confirmation.len(), 1);
    m.queue.resolve_missing_root(m.root, false).unwrap();
}

// ---- cheap rescans (VC-20) -------------------------------------------------------------------------------------

#[test]
fn a_zip_holding_undecodable_content_twice_is_not_reopened_by_every_rescan() {
    let lib = Lib::new();
    let broken = clip("corrupt_garbage.mp3");
    lib.zip(
        "Mixed.zip",
        vec![
            Item::File("A/broken.mp3", broken.clone()),
            Item::File("B/broken.mp3", broken),
            Item::File("C/ok.wav", sine(450.0, 1.0)),
        ],
    );
    let first = lib.scan();
    completed(&first);
    assert_eq!(first.progress.zips_opened, 1);
    assert!(first.progress.errors >= 1);
    let errors = lib.store().list_scan_errors(lib.root).unwrap().len();

    for _ in 0..2 {
        let again = lib.scan();
        completed(&again);
        assert_eq!(
            (again.progress.zips_opened, again.progress.zips_skipped),
            (0, 1),
            "{:?}",
            again.progress
        );
        assert_eq!(
            lib.store().list_scan_errors(lib.root).unwrap().len(),
            errors
        );
    }
}

#[test]
fn a_broken_loose_file_is_not_decoded_again_by_a_rescan() {
    let lib = Lib::new();
    lib.write("Bad/corrupt.mp3", &clip("corrupt_garbage.mp3"));
    lib.write("Good/fine.wav", &sine(440.0, 1.0));
    let first = lib.scan();
    completed(&first);
    assert_eq!((first.progress.embedded, first.progress.errors), (1, 1));
    let s = lib.store();
    let real = s.list_scan_errors(lib.root).unwrap()[0].error.clone();
    // Swap the remembered message for a marker: a rescan that reports it did not decode the file again.
    assert_eq!(
        s.conn()
            .execute("UPDATE decode_failures SET error = 'remembered'", [])
            .unwrap(),
        1
    );
    let again = lib.scan();
    completed(&again);
    assert_eq!((again.progress.embedded, again.progress.errors), (0, 1));
    let errors = s.list_scan_errors(lib.root).unwrap();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].error, "remembered");
    // A new decoder version forgets the failure: the file is decoded (and fails) again with its real error.
    assert!(
        s.sync_decoder_version(crate::audio::DECODER_VERSION + 1)
            .unwrap()
    );
    completed(&lib.scan());
    assert_eq!(s.list_scan_errors(lib.root).unwrap()[0].error, real);
}

#[test]
fn identical_content_twice_in_one_folder_is_skipped_by_a_rescan() {
    let lib = Lib::new();
    let tone = sine(440.0, 1.0);
    lib.write("Fight SFX/Sword Combo A.wav", &tone);
    lib.write("Fight SFX/Sword Combo B.wav", &tone);
    lib.write("Fight SFX/Sword Combo C.wav", &sine(660.0, 1.0));
    completed(&lib.scan());
    let before = lib.windows_embedded();
    let again = lib.scan();
    completed(&again);
    let p = &again.progress;
    assert_eq!((p.embedded, p.skipped, p.errors), (0, 3, 0), "{p:?}");
    assert_eq!(lib.windows_embedded(), before);
}

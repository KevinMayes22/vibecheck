//! Archive tests. Every fixture zip is built here, at test time, from the CC0 clips in `fixtures/audio/` (plus small
//! generated sine WAVs) into a temp dir: see `fixtures/archives/README.md`. Nothing outside the temp dirs is touched.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use zip::CompressionMethod;
use zip::unstable::write::FileOptionsExt;
use zip::write::SimpleFileOptions;

use super::grouping::{self, Role};
use super::*;
use crate::audio::{AudioOptions, crc32_of};
use crate::models::CancelToken;
use crate::store::{GroupType, TrackKind};

// ---------------------------------------------------------------------------------------------------------------
// Fixture builder
// ---------------------------------------------------------------------------------------------------------------

mod fixture {
    use super::*;

    pub fn clip(name: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/audio")
            .join(name);
        fs::read(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()))
    }

    /// A mono 16-bit 22.05 kHz sine WAV of `secs` seconds; `freq` makes each one distinct content.
    pub fn sine_wav(freq: f32, secs: f32) -> Vec<u8> {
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

    pub enum Item<'a> {
        Dir(&'a str),
        File(&'a str, Vec<u8>, CompressionMethod),
        Encrypted(&'a str, Vec<u8>),
        Large(&'a str, Vec<u8>),
    }

    pub fn zip_bytes(items: Vec<Item<'_>>) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let base = SimpleFileOptions::default()
            .last_modified_time(zip::DateTime::from_date_and_time(2024, 1, 20, 10, 30, 0).unwrap());
        for item in items {
            match item {
                Item::Dir(p) => w.add_directory(p, base).unwrap(),
                Item::File(p, data, method) => {
                    w.start_file(p, base.compression_method(method)).unwrap();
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
                Item::Large(p, data) => {
                    w.start_file(
                        p,
                        base.compression_method(CompressionMethod::Deflated)
                            .large_file(true),
                    )
                    .unwrap();
                    w.write_all(&data).unwrap();
                }
            }
        }
        w.finish().unwrap().into_inner()
    }

    pub fn write(dir: &Path, name: &str, items: Vec<Item<'_>>) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, zip_bytes(items)).unwrap();
        path
    }

    pub const D: CompressionMethod = CompressionMethod::Deflated;
    pub const S: CompressionMethod = CompressionMethod::Stored;

    /// Flat zip, one entry per compression method we can write.
    pub fn flat(dir: &Path) -> PathBuf {
        write(
            dir,
            "Flat Pack.zip",
            vec![
                Item::Dir("Flat Pack/"),
                Item::File(
                    "Flat Pack/guitar.wav",
                    clip("guitar_solo_8s_mono_44k1_16bit.wav"),
                    D,
                ),
                Item::File(
                    "Flat Pack/pad.flac",
                    clip("ambient_pad_20s_mono_48k_16bit.flac"),
                    S,
                ),
                Item::File(
                    "Flat Pack/alley.ogg",
                    clip("dark_alley_20s_stereo_44k1.ogg"),
                    CompressionMethod::Bzip2,
                ),
                Item::File(
                    "Flat Pack/hiphop.mp3",
                    clip("synth_hiphop_20s_stereo_48k.mp3"),
                    CompressionMethod::Zstd,
                ),
                Item::File(
                    "Flat Pack/hiphop.aiff",
                    clip("synth_hiphop_6s_mono_44k1_16bit.aiff"),
                    CompressionMethod::Xz,
                ),
            ],
        )
    }

    /// `__MACOSX/`, AppleDouble, `.DS_Store`, PDF, PNG and one real WAV.
    pub fn junk(dir: &Path) -> PathBuf {
        let wav = sine_wav(440.0, 1.0);
        write(
            dir,
            "Junk Pack.zip",
            vec![
                Item::Dir("Pack/"),
                Item::File("Pack/a.wav", wav.clone(), D),
                Item::File("__MACOSX/Pack/._a.wav", vec![0; 120], D),
                Item::File("Pack/._a.wav", vec![0; 120], D),
                Item::File("Pack/.DS_Store", vec![0; 64], D),
                Item::File("Pack/License.pdf", b"%PDF-1.4".to_vec(), D),
                Item::File("Pack/cover.png", vec![0x89, b'P', b'N', b'G'], D),
                Item::File("__MACOSX/x.zip", vec![0; 22], D),
                Item::File("Pack/._x.zip", vec![0; 22], D),
            ],
        )
    }

    /// The Ovani song folder, SFX takes and a loop without a Main, inside `inner` (a nested zip) or flat.
    pub fn ovani_items(prefix: &str) -> Vec<(String, Vec<u8>)> {
        let song = format!("{prefix}80s Music Pack Vol. 2/Neon Mall (RT 4.142)");
        let sfx = format!("{prefix}Combos Crits and Fails Sound FX Pack/Sword");
        vec![
            (
                format!("{song}/80s Vol2 Neon Mall Main.wav"),
                clip("guitar_solo_8s_mono_44k1_16bit.wav"),
            ),
            (
                format!("{song}/80s Vol2 Neon Mall Intensity 1.wav"),
                sine_wav(220.0, 0.5),
            ),
            (
                format!("{song}/80s Vol2 Neon Mall Intensity 2.wav"),
                sine_wav(230.0, 0.5),
            ),
            (
                format!("{song}/80s Vol2 Neon Mall Cut 30.wav"),
                sine_wav(240.0, 0.5),
            ),
            (
                format!("{song}/80s Vol2 Neon Mall Cut 60.wav"),
                sine_wav(250.0, 0.5),
            ),
            (format!("{sfx}/Sword Combo A.wav"), sine_wav(500.0, 0.3)),
            (format!("{sfx}/Sword Combo B.wav"), sine_wav(510.0, 0.3)),
            (format!("{sfx}/Sword Combo C.wav"), sine_wav(520.0, 0.3)),
            (format!("{sfx}/Hooves Grass Loop.wav"), sine_wav(600.0, 0.3)),
        ]
    }

    pub fn ovani(dir: &Path) -> PathBuf {
        let items = ovani_items("");
        let files: Vec<Item<'_>> = items
            .iter()
            .map(|(p, d)| Item::File(p.as_str(), d.clone(), D))
            .collect();
        write(dir, "Ovani Style.zip", files)
    }

    /// Outer zip (with a vendor timestamp) holding a PDF and an inner zip with the Ovani-style content.
    pub fn nested(dir: &Path) -> PathBuf {
        let items = ovani_items("");
        let mut inner_items: Vec<Item<'_>> = items
            .iter()
            .map(|(p, d)| Item::File(p.as_str(), d.clone(), D))
            .collect();
        inner_items.push(Item::File("__MACOSX/._junk.wav", vec![0; 50], D));
        let inner = zip_bytes(inner_items);
        write(
            dir,
            "Ambient Music Pack Vol. 4-1705714678028.zip",
            vec![
                Item::File(
                    "Royalty-Free License & Terms of Service.pdf",
                    b"%PDF".to_vec(),
                    D,
                ),
                Item::File("Ambient Vol 4 Music Pack.zip", inner, D),
            ],
        )
    }

    /// outer.zip > mid.zip > deep.zip > a.wav.
    pub fn three_levels(dir: &Path) -> PathBuf {
        let deep = zip_bytes(vec![Item::File("a.wav", sine_wav(300.0, 0.2), D)]);
        let mid = zip_bytes(vec![
            Item::File("deep.zip", deep, D),
            Item::File("b.wav", sine_wav(310.0, 0.2), D),
        ]);
        write(dir, "Three Levels.zip", vec![Item::File("mid.zip", mid, D)])
    }

    pub fn encrypted(dir: &Path) -> PathBuf {
        let inner = zip_bytes(vec![Item::File("x.wav", sine_wav(330.0, 0.2), D)]);
        write(
            dir,
            "Encrypted.zip",
            vec![
                Item::Encrypted("Pack/secret.wav", sine_wav(320.0, 0.2)),
                Item::Encrypted("Pack/secret.zip", inner),
                Item::File("Pack/open.wav", sine_wav(340.0, 0.2), D),
            ],
        )
    }
}

use fixture::Item;

fn temp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// Snapshot of a "library" folder: every file with its bytes, to prove nothing was written there.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for e in fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let p = e.path();
        if p.is_dir() {
            out.extend(snapshot(&p));
        } else {
            out.insert(p.clone(), fs::read(&p).unwrap());
        }
    }
    out
}

fn no_progress() -> impl FnMut(u64) {
    |_| {}
}

fn ignore(_: Progress) {}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    match fs::read_dir(dir) {
        Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Listing and reading
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn flat_zip_lists_from_central_directory() {
    let lib = temp();
    let zip = fixture::flat(lib.path());
    let reader = ZipReader::open(&zip).unwrap();
    let listing = reader.list().unwrap();
    assert_eq!(listing.dirs, 1);
    assert_eq!(listing.junk, 0);
    assert_eq!(listing.other, 0);
    let paths: Vec<&str> = listing.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "Flat Pack/guitar.wav",
            "Flat Pack/pad.flac",
            "Flat Pack/alley.ogg",
            "Flat Pack/hiphop.mp3",
            "Flat Pack/hiphop.aiff"
        ]
    );
    let methods: Vec<&str> = listing
        .entries
        .iter()
        .map(|e| e.compression.as_str())
        .collect();
    assert_eq!(methods, ["Deflated", "Stored", "Bzip2", "Zstd", "Xz"]);
    let guitar = fixture::clip("guitar_solo_8s_mono_44k1_16bit.wav");
    let e = &listing.entries[0];
    assert_eq!(e.kind, EntryKind::Audio);
    assert_eq!(
        e.identity(),
        EntryIdentity {
            size: guitar.len() as u64,
            crc32: crc32_of(&guitar)
        }
    );
    assert!(!e.encrypted);
    assert!(e.compression_supported);
    assert!(e.compressed_size < e.size);
    assert_eq!(e.mtime, Some(1_705_746_600));
    assert_eq!(e.file_name(), "guitar.wav");
}

#[test]
fn every_compression_method_decodes_with_crc_cross_check() {
    let lib = temp();
    let zip = fixture::flat(lib.path());
    let mut reader = ZipReader::open(&zip).unwrap();
    let listing = reader.list().unwrap();
    let opts = AudioOptions::default();
    for e in &listing.entries {
        let analyzed = reader
            .analyze_entry(e, &opts)
            .unwrap_or_else(|err| panic!("{}: {err}", e.path));
        assert_eq!(analyzed.info.crc32, e.crc32, "{}", e.path);
        assert_eq!(analyzed.info.size, e.size, "{}", e.path);
        assert!(!analyzed.windows.is_empty(), "{}", e.path);
    }
    // The same entry can be read again (the reader is reusable).
    let again = reader.load_entry(&listing.entries[0], u64::MAX).unwrap();
    assert_eq!(again.crc32, listing.entries[0].crc32);
}

#[test]
fn junk_is_ignored_silently() {
    let lib = temp();
    let zip = fixture::junk(lib.path());
    let listing = ZipReader::open(&zip).unwrap().list().unwrap();
    let paths: Vec<&str> = listing.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, ["Pack/a.wav"]);
    assert_eq!(listing.junk, 5, "__MACOSX x2, ._a.wav, .DS_Store, ._x.zip");
    assert_eq!(listing.other, 2, "pdf, png");
    assert_eq!(listing.dirs, 1);
    assert_eq!(listing.inner_zips().count(), 0);
}

#[test]
fn zip64_entries_are_read() {
    let lib = temp();
    let wav = fixture::sine_wav(440.0, 0.5);
    let zip = fixture::write(
        lib.path(),
        "z64.zip",
        vec![Item::Large("big.wav", wav.clone())],
    );
    let mut reader = ZipReader::open(&zip).unwrap();
    let listing = reader.list().unwrap();
    assert_eq!(listing.entries[0].size, wav.len() as u64);
    let loaded = reader.load_entry(&listing.entries[0], u64::MAX).unwrap();
    assert_eq!(loaded.bytes, wav);
}

#[test]
fn crc_mismatch_is_detected() {
    let lib = temp();
    let wav = fixture::sine_wav(440.0, 0.5);
    let mut bytes = fixture::zip_bytes(vec![Item::File("a.wav", wav.clone(), fixture::S)]);
    let needle = &wav[2000..2032];
    let pos = bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap();
    bytes[pos + 5] ^= 0xFF;
    let zip = lib.path().join("bad.zip");
    fs::write(&zip, &bytes).unwrap();
    let mut reader = ZipReader::open(&zip).unwrap();
    let entry = reader.list().unwrap().entries[0].clone();
    let err = reader.load_entry(&entry, u64::MAX).unwrap_err();
    assert!(
        matches!(err, ArchiveError::CrcMismatch { expected, actual, .. } if expected == entry.crc32 && actual != expected),
        "{err:?}"
    );
    let mut out = Vec::new();
    let err = reader
        .copy_entry(&entry, &mut out, &mut no_progress())
        .unwrap_err();
    assert!(matches!(err, ArchiveError::CrcMismatch { .. }), "{err:?}");
    assert!(!err.is_skipped());
}

#[test]
fn oversize_entries_fail_before_reading() {
    let lib = temp();
    let zip = fixture::junk(lib.path());
    let mut reader = ZipReader::open(&zip).unwrap();
    let entry = reader.list().unwrap().entries[0].clone();
    let err = reader.load_entry(&entry, 10).unwrap_err();
    assert!(
        matches!(
            err,
            ArchiveError::Audio(crate::audio::AudioError::TooLarge { limit: 10, .. })
        ),
        "{err:?}"
    );
}

#[test]
fn not_a_zip_is_a_typed_error() {
    let lib = temp();
    let p = lib.path().join("fake.zip");
    fs::write(&p, b"definitely not a zip file").unwrap();
    assert!(matches!(ZipReader::open(&p), Err(ArchiveError::Zip(_))));
    let missing = ZipReader::open(&lib.path().join("missing.zip"));
    assert!(matches!(missing, Err(ArchiveError::Io(_))));
}

#[test]
fn encrypted_entries_are_skipped() {
    let lib = temp();
    let zip = fixture::encrypted(lib.path());
    let spool_dir = temp();
    let spool = Spool::new(spool_dir.path()).with_headroom(0);
    let mut reader = ZipReader::open(&zip).unwrap();
    let listing = reader.list().unwrap();
    let secret = listing
        .entries
        .iter()
        .find(|e| e.path == "Pack/secret.wav")
        .unwrap();
    assert!(secret.encrypted);
    let err = reader
        .analyze_entry(secret, &AudioOptions::default())
        .unwrap_err();
    assert!(
        matches!(err, ArchiveError::Encrypted { .. }) && err.is_skipped(),
        "{err:?}"
    );

    let secret_zip = listing
        .entries
        .iter()
        .find(|e| e.path == "Pack/secret.zip")
        .unwrap();
    assert_eq!(secret_zip.kind, EntryKind::Zip);
    let err = spool
        .spool(&mut reader, secret_zip, &mut no_progress())
        .unwrap_err();
    assert!(matches!(err, ArchiveError::Encrypted { .. }), "{err:?}");
    assert!(files_in(spool_dir.path()).is_empty());

    // The plain entry next to them is fine.
    let open = listing
        .entries
        .iter()
        .find(|e| e.path == "Pack/open.wav")
        .unwrap();
    assert!(reader.analyze_entry(open, &AudioOptions::default()).is_ok());
}

// ---------------------------------------------------------------------------------------------------------------
// Nesting and spool
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn nested_zip_is_spooled_read_and_deleted() {
    let lib = temp();
    let zip = fixture::nested(lib.path());
    let before = snapshot(lib.path());
    let spool_dir = temp();
    let spool = Spool::new(spool_dir.path().join("spool")).with_headroom(0);

    let mut outer = ZipReader::open(&zip).unwrap();
    let listing = outer.list().unwrap();
    assert_eq!(listing.other, 1, "the licence PDF");
    let inner_entries: Vec<&ZipEntry> = listing.inner_zips().collect();
    assert_eq!(inner_entries.len(), 1);
    let inner_entry = inner_entries[0].clone();
    assert_eq!(inner_entry.path, "Ambient Vol 4 Music Pack.zip");

    let mut seen = Vec::new();
    let mut spooled = spool
        .spool(&mut outer, &inner_entry, &mut |n| seen.push(n))
        .unwrap();
    assert_eq!(seen.last().copied(), Some(inner_entry.size));
    let spooled_path = spooled.path().to_path_buf();
    assert!(spooled_path.starts_with(spool_dir.path()));
    assert!(spooled_path.exists());
    assert!(spooled.reader().is_nested());
    assert_eq!(spooled.entry(), &inner_entry);

    let inner_listing = spooled.reader().list().unwrap();
    assert_eq!(inner_listing.audio().count(), 9);
    assert_eq!(inner_listing.junk, 1);
    let main = inner_listing
        .entries
        .iter()
        .find(|e| e.path.ends_with("Neon Mall Main.wav"))
        .unwrap()
        .clone();
    let analyzed = spooled
        .reader()
        .analyze_entry(&main, &AudioOptions::default())
        .unwrap();
    assert_eq!(analyzed.info.crc32, main.crc32);

    drop(spooled);
    assert!(
        !spooled_path.exists(),
        "spooled copy must be deleted on drop"
    );
    assert!(files_in(&spool_dir.path().join("spool")).is_empty());
    assert_eq!(
        snapshot(lib.path()),
        before,
        "nothing written to the library"
    );
}

#[test]
fn third_level_is_too_deep() {
    let lib = temp();
    let zip = fixture::three_levels(lib.path());
    let spool_dir = temp();
    let spool = Spool::new(spool_dir.path()).with_headroom(0);
    let mut outer = ZipReader::open(&zip).unwrap();
    let mid_entry = outer.list().unwrap().entries[0].clone();
    let mut mid = spool
        .spool(&mut outer, &mid_entry, &mut no_progress())
        .unwrap();
    let listing = mid.reader().list().unwrap();
    let deep = listing.inner_zips().next().unwrap().clone();
    assert_eq!(deep.path, "deep.zip");
    let err = spool
        .spool(mid.reader(), &deep, &mut no_progress())
        .unwrap_err();
    assert!(
        matches!(err, ArchiveError::TooDeep { ref entry } if entry == "deep.zip"),
        "{err:?}"
    );
    assert!(err.is_skipped());
    // The audio next to the too-deep zip still reads.
    let b = listing.audio().next().unwrap().clone();
    assert!(
        mid.reader()
            .analyze_entry(&b, &AudioOptions::default())
            .is_ok()
    );
    // And the cache refuses the second level too.
    let cache = ExtractCache::open(spool_dir.path().join("cache"), DEFAULT_CACHE_LIMIT).unwrap();
    let loc = ArchiveLocation::nested(&zip, "mid.zip", "deep.zip");
    let err = cache.get(&loc, &mut ignore).unwrap_err();
    assert!(
        matches!(err, ArchiveError::WrongEntryKind { .. }),
        "{err:?}"
    );
}

#[test]
fn spool_refuses_when_short_of_space() {
    let lib = temp();
    let zip = fixture::nested(lib.path());
    let spool_dir = temp();
    let spool = Spool::new(spool_dir.path()).with_headroom(u64::MAX / 2);
    let mut outer = ZipReader::open(&zip).unwrap();
    let inner = outer.list().unwrap().inner_zips().next().unwrap().clone();
    let err = spool
        .spool(&mut outer, &inner, &mut no_progress())
        .unwrap_err();
    match err {
        ArchiveError::InsufficientSpace {
            needed,
            available,
            ref dir,
        } => {
            assert!(needed > available);
            assert_eq!(dir, spool_dir.path());
            assert!(err.to_string().contains("not enough free space"));
        }
        other => panic!("{other:?}"),
    }
    assert!(files_in(spool_dir.path()).is_empty());
}

#[test]
fn corrupt_inner_zip_leaves_no_spool_file() {
    let lib = temp();
    let inner = fixture::zip_bytes(vec![Item::File(
        "a.wav",
        fixture::sine_wav(440.0, 0.5),
        fixture::S,
    )]);
    let mut outer = fixture::zip_bytes(vec![Item::File("inner.zip", inner.clone(), fixture::S)]);
    let needle = &inner[1000..1032];
    let pos = outer
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap();
    outer[pos] ^= 0x55;
    let zip = lib.path().join("outer.zip");
    fs::write(&zip, &outer).unwrap();
    let spool_dir = temp();
    let spool = Spool::new(spool_dir.path()).with_headroom(0);
    let mut reader = ZipReader::open(&zip).unwrap();
    let entry = reader.list().unwrap().entries[0].clone();
    let err = spool
        .spool(&mut reader, &entry, &mut no_progress())
        .unwrap_err();
    assert!(matches!(err, ArchiveError::CrcMismatch { .. }), "{err:?}");
    assert!(files_in(spool_dir.path()).is_empty());
}

#[test]
fn panic_mid_spool_leaves_no_part_file() {
    let lib = temp();
    let zip = fixture::nested(lib.path());
    let spool_dir = temp();
    let spool = Spool::new(spool_dir.path()).with_headroom(0);
    let mut reader = ZipReader::open(&zip).unwrap();
    let entry = reader.list().unwrap().inner_zips().next().unwrap().clone();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = spool.spool(&mut reader, &entry, &mut |done| {
            if done > 0 {
                panic!("cancelled mid-copy");
            }
        });
    }));
    assert!(result.is_err());
    assert!(
        files_in(spool_dir.path()).is_empty(),
        "guard removed the .part file"
    );
}

#[test]
fn clear_stale_only_removes_spool_files() {
    let dir = temp();
    let spool = Spool::new(dir.path());
    assert_eq!(spool.clear_stale().unwrap(), 0);
    fs::write(dir.path().join("vc-spool-1-2-abc.part"), b"x").unwrap();
    fs::write(dir.path().join("keep.txt"), b"x").unwrap();
    assert_eq!(spool.clear_stale().unwrap(), 1);
    assert!(dir.path().join("keep.txt").exists());
    let missing = Spool::new(dir.path().join("nope"));
    assert_eq!(missing.clear_stale().unwrap(), 0);
}

// ---------------------------------------------------------------------------------------------------------------
// Extract cache
// ---------------------------------------------------------------------------------------------------------------

fn open_cache(dir: &Path, limit: u64) -> ExtractCache {
    ExtractCache::open(dir, limit).unwrap().with_headroom(0)
}

#[test]
fn cache_extracts_flat_entry_with_original_name() {
    let lib = temp();
    let zip = fixture::flat(lib.path());
    let before = snapshot(lib.path());
    let cache_dir = temp();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let guitar = fixture::clip("guitar_solo_8s_mono_44k1_16bit.wav");

    let mut stages = Vec::new();
    let loc = ArchiveLocation::zip(&zip, "Flat Pack/guitar.wav");
    let path = cache.get(&loc, &mut |p| stages.push(p)).unwrap();
    assert_eq!(path.file_name().unwrap(), "guitar.wav");
    assert!(path.starts_with(cache_dir.path()));
    assert_eq!(fs::read(&path).unwrap(), guitar);
    assert!(stages.iter().all(|p| p.stage == ProgressStage::Extracting));
    assert_eq!(stages.first().map(|p| p.done), Some(0));
    assert_eq!(stages.last().map(|p| p.done), Some(guitar.len() as u64));
    assert_eq!(cache.usage().unwrap(), guitar.len() as u64);
    assert_eq!(
        snapshot(lib.path()),
        before,
        "nothing written to the library"
    );

    // With the identity known, a hit never opens the zip (here: the zip is gone).
    let known = loc
        .clone()
        .with_expected(guitar.len() as u64, crc32_of(&guitar));
    assert_eq!(cache.cached(&known), Some(path.clone()));
    let moved = lib.path().join("moved.zip");
    fs::rename(&zip, &moved).unwrap();
    let mut called = false;
    assert_eq!(cache.get(&known, &mut |_| called = true).unwrap(), path);
    assert!(!called);
    assert!(matches!(
        cache.get(&loc, &mut ignore),
        Err(ArchiveError::Io(_))
    ));
}

#[test]
fn cache_detects_changed_zip_and_missing_entries() {
    let lib = temp();
    let zip = fixture::flat(lib.path());
    let cache_dir = temp();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let stale = ArchiveLocation::zip(&zip, "Flat Pack/guitar.wav").with_expected(123, 0xDEAD_BEEF);
    assert!(matches!(
        cache.get(&stale, &mut ignore),
        Err(ArchiveError::Changed { .. })
    ));
    let missing = ArchiveLocation::zip(&zip, "Flat Pack/nope.wav");
    assert!(matches!(
        cache.get(&missing, &mut ignore),
        Err(ArchiveError::EntryNotFound { .. })
    ));
    let not_inner = ArchiveLocation::nested(&zip, "Flat Pack/guitar.wav", "x.wav");
    assert!(matches!(
        cache.get(&not_inner, &mut ignore),
        Err(ArchiveError::WrongEntryKind { .. })
    ));
    assert!(files_in(&cache_dir.path().join("tmp")).is_empty());
}

#[test]
fn cache_keeps_nested_pack_for_instant_later_plays() {
    let lib = temp();
    let zip = fixture::nested(lib.path());
    let before = snapshot(lib.path());
    let cache_dir = temp();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let inner = "Ambient Vol 4 Music Pack.zip";
    let main = "80s Music Pack Vol. 2/Neon Mall (RT 4.142)/80s Vol2 Neon Mall Main.wav";

    let mut stages = Vec::new();
    let path = cache
        .get(&ArchiveLocation::nested(&zip, inner, main), &mut |p| {
            stages.push(p)
        })
        .unwrap();
    assert_eq!(path.file_name().unwrap(), "80s Vol2 Neon Mall Main.wav");
    assert_eq!(
        fs::read(&path).unwrap(),
        fixture::clip("guitar_solo_8s_mono_44k1_16bit.wav")
    );
    assert!(
        stages
            .iter()
            .any(|p| p.stage == ProgressStage::PreparingPack)
    );
    let prep_last = stages
        .iter()
        .rfind(|p| p.stage == ProgressStage::PreparingPack)
        .unwrap();
    assert_eq!(prep_last.done, prep_last.total);
    let packs = files_in(&cache_dir.path().join("packs"));
    assert_eq!(packs.len(), 1, "inner zip kept in the cache");

    // Second entry from the same pack: no pack preparation.
    let mut stages = Vec::new();
    let take = "Combos Crits and Fails Sound FX Pack/Sword/Sword Combo B.wav";
    let p2 = cache
        .get(&ArchiveLocation::nested(&zip, inner, take), &mut |p| {
            stages.push(p)
        })
        .unwrap();
    assert!(stages.iter().all(|p| p.stage == ProgressStage::Extracting));
    assert_eq!(fs::read(&p2).unwrap(), fixture::sine_wav(510.0, 0.3));
    assert_eq!(files_in(&cache_dir.path().join("packs")).len(), 1);
    assert_eq!(
        snapshot(lib.path()),
        before,
        "nothing written to the library"
    );
}

#[test]
fn cache_evicts_least_recently_used() {
    let lib = temp();
    let zip = fixture::ovani(lib.path());
    let cache_dir = temp();
    let take = |l: &str| format!("Combos Crits and Fails Sound FX Pack/Sword/Sword Combo {l}.wav");
    let one = fixture::sine_wav(500.0, 0.3).len() as u64;
    let cache = open_cache(cache_dir.path(), one * 2);
    let a = cache
        .get(&ArchiveLocation::zip(&zip, take("A")), &mut ignore)
        .unwrap();
    let b = cache
        .get(&ArchiveLocation::zip(&zip, take("B")), &mut ignore)
        .unwrap();
    // Make the order unambiguous: A used long ago, B recently.
    let old = SystemTime::now() - Duration::from_secs(3600);
    fs::OpenOptions::new()
        .write(true)
        .open(&a)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let c = cache
        .get(&ArchiveLocation::zip(&zip, take("C")), &mut ignore)
        .unwrap();
    assert!(!a.exists(), "least recently used evicted");
    assert!(!a.parent().unwrap().exists(), "empty content dir removed");
    assert!(b.exists() && c.exists());
    assert!(cache.usage().unwrap() <= cache.limit());

    cache.set_limit(0);
    let report = cache.evict_to_limit().unwrap();
    assert_eq!(report.removed, 2);
    assert_eq!(report.remaining, 0);
    assert_eq!(cache.usage().unwrap(), 0);
}

#[test]
fn pinned_files_survive_eviction_and_clear_until_unpinned() {
    let lib = temp();
    let zip = fixture::ovani(lib.path());
    let cache_dir = temp();
    let take = |l: &str| format!("Combos Crits and Fails Sound FX Pack/Sword/Sword Combo {l}.wav");
    let one = fixture::sine_wav(500.0, 0.3).len() as u64;
    let cache = open_cache(cache_dir.path(), one);
    let a_loc = ArchiveLocation::zip(&zip, take("A"));
    let a = cache.get_pinned(&a_loc, &mut ignore).unwrap();
    assert!(cache.is_pinned(&a));
    // A is the oldest, but pinned: B and C go instead of it when the limit bites.
    let old = SystemTime::now() - Duration::from_secs(3600);
    fs::OpenOptions::new()
        .write(true)
        .open(&a)
        .unwrap()
        .set_modified(old)
        .unwrap();
    for l in ["B", "C"] {
        cache
            .get(&ArchiveLocation::zip(&zip, take(l)), &mut ignore)
            .unwrap();
    }
    assert!(a.exists(), "pinned file kept although least recently used");
    cache.clear().unwrap();
    assert!(a.exists(), "clear keeps a pinned file");
    assert_eq!(files_in(&cache_dir.path().join("audio")).len(), 1);

    // Pins are counted: two holders, two unpins.
    cache.get_pinned(&a_loc, &mut ignore).unwrap();
    cache.unpin(&a);
    assert!(cache.is_pinned(&a));
    cache.unpin(&a);
    assert!(!cache.is_pinned(&a));
    cache.clear().unwrap();
    assert!(!a.exists(), "evictable again after the last unpin");
    cache.unpin(&a);
}

#[test]
fn cache_hit_refreshes_lru_and_clear_empties() {
    let lib = temp();
    let zip = fixture::ovani(lib.path());
    let cache_dir = temp();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let loc = ArchiveLocation::zip(
        &zip,
        "Combos Crits and Fails Sound FX Pack/Sword/Hooves Grass Loop.wav",
    );
    let p = cache.get(&loc, &mut ignore).unwrap();
    let old = SystemTime::now() - Duration::from_secs(3600);
    fs::OpenOptions::new()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(old)
        .unwrap();
    cache.get(&loc, &mut ignore).unwrap();
    let used = fs::metadata(&p).unwrap().modified().unwrap();
    assert!(used > old + Duration::from_secs(1800));
    let report = cache.clear().unwrap();
    assert_eq!(report.removed, 1);
    assert_eq!(cache.limit(), DEFAULT_CACHE_LIMIT);
}

#[test]
fn cancelling_a_pack_copy_stops_it_and_leaves_nothing_behind() {
    let lib = temp();
    let zip = fixture::nested(lib.path());
    let cache_dir = temp();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let inner = "Ambient Vol 4 Music Pack.zip";
    let main = "80s Music Pack Vol. 2/Neon Mall (RT 4.142)/80s Vol2 Neon Mall Main.wav";
    let loc = ArchiveLocation::nested(&zip, inner, main);

    // Cancelled while the inner zip is being copied (the first progress report is the start of the copy).
    let token = CancelToken::new();
    let mut stages = Vec::new();
    let result = cache.get_cancellable(
        &loc,
        &mut |p| {
            stages.push(p.stage);
            token.cancel();
        },
        true,
        &token,
    );
    assert!(matches!(result, Err(ArchiveError::Cancelled)), "{result:?}");
    assert_eq!(stages, vec![ProgressStage::PreparingPack]);
    for sub in ["tmp", "packs", "audio"] {
        assert!(
            files_in(&cache_dir.path().join(sub)).is_empty(),
            "{sub} is empty after a cancel"
        );
    }
    assert_eq!(cache.usage().unwrap(), 0);

    // Already cancelled: refuses before touching anything.
    let result = cache.get_cancellable(&loc, &mut ignore, true, &token);
    assert!(matches!(result, Err(ArchiveError::Cancelled)));

    // A fresh token works, and the cache is not wedged by the cancelled request (its busy marks are released).
    let fresh = CancelToken::new();
    let path = cache
        .get_cancellable(&loc, &mut ignore, true, &fresh)
        .unwrap();
    assert!(cache.is_pinned(&path));
    assert_eq!(files_in(&cache_dir.path().join("packs")).len(), 1);
}

#[test]
fn cancelling_after_the_pack_is_copied_keeps_the_pack_but_not_the_audio() {
    let lib = temp();
    let zip = fixture::nested(lib.path());
    let cache_dir = temp();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let loc = ArchiveLocation::nested(
        &zip,
        "Ambient Vol 4 Music Pack.zip",
        "Combos Crits and Fails Sound FX Pack/Sword/Sword Combo B.wav",
    );
    let token = CancelToken::new();
    let result = cache.get_cancellable(
        &loc,
        &mut |p| {
            if p.stage == ProgressStage::Extracting {
                token.cancel();
            }
        },
        true,
        &token,
    );
    assert!(matches!(result, Err(ArchiveError::Cancelled)), "{result:?}");
    assert_eq!(files_in(&cache_dir.path().join("packs")).len(), 1);
    assert!(files_in(&cache_dir.path().join("audio")).is_empty());
    assert!(files_in(&cache_dir.path().join("tmp")).is_empty());
}

fn wav_info(path: &Path) -> (hound::WavSpec, u32) {
    let reader = hound::WavReader::open(path).unwrap();
    (reader.spec(), reader.duration())
}

#[test]
fn aiff_gets_one_pinned_playback_wav_and_the_original_stays_intact() {
    let lib = temp();
    let zip = fixture::flat(lib.path());
    let cache_dir = temp();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let aiff = fixture::clip("synth_hiphop_6s_mono_44k1_16bit.aiff");
    let loc = ArchiveLocation::zip(&zip, "Flat Pack/hiphop.aiff")
        .with_expected(aiff.len() as u64, crc32_of(&aiff));
    assert!(needs_playback_wav(&loc.entry));
    assert!(needs_playback_wav("a.AIF"));
    assert!(!needs_playback_wav("a.wav"));
    assert!(!needs_playback_wav("aiff"));

    let token = CancelToken::new();
    let wav = cache.playable_wav_for(&loc, &mut ignore, &token).unwrap();
    assert_eq!(wav.file_name().unwrap(), "hiphop.aiff.wav");
    assert!(cache.is_pinned(&wav));
    // Native rate and channels, 16 bit, the whole 6 s.
    let (spec, frames) = wav_info(&wav);
    assert_eq!(
        (spec.sample_rate, spec.channels, spec.bits_per_sample),
        (44_100, 1, 16)
    );
    assert!((f64::from(frames) / 44_100.0 - 6.0).abs() < 0.1, "{frames}");
    // Not silence.
    let peak = hound::WavReader::open(&wav)
        .unwrap()
        .samples::<i16>()
        .map(|s| s.unwrap().unsigned_abs())
        .max()
        .unwrap();
    assert!(peak > 1000, "peak {peak}");
    // The original is cached untouched beside it (this is what drag-out / Extract to... hand over).
    let original = cache.cached(&loc).unwrap();
    assert_eq!(fs::read(&original).unwrap(), aiff);
    assert_eq!(original.parent(), wav.parent());
    // The extracted copy for the user is the AIFF, not the WAV.
    let out = temp();
    let copy = cache.extract_to(&loc, out.path(), &mut ignore).unwrap();
    assert_eq!(fs::read(copy).unwrap(), aiff);

    // Pinned: survives a clear; the original, unpinned, does not. A second request is a hit that never opens the zip.
    cache.unpin(&original);
    cache.clear().unwrap();
    assert!(wav.exists() && !original.exists());
    fs::rename(&zip, lib.path().join("gone.zip")).unwrap();
    let mut called = false;
    let again = cache
        .playable_wav_for(&loc, &mut |_| called = true, &token)
        .unwrap();
    assert_eq!(again, wav);
    assert!(!called);
    cache.unpin(&wav);
    cache.unpin(&wav);
    cache.clear().unwrap();
    assert!(!wav.exists(), "evictable again after the unpins");
}

#[test]
fn loose_aiff_is_transcoded_once_per_content() {
    let lib = temp();
    let aiff = fixture::clip("synth_hiphop_6s_mono_44k1_16bit.aiff");
    let src = lib.path().join("kick.aif");
    fs::write(&src, &aiff).unwrap();
    let before = snapshot(lib.path());
    let cache_dir = temp();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let id = EntryIdentity {
        size: aiff.len() as u64,
        crc32: crc32_of(&aiff),
    };

    let first = cache
        .playable_wav(&src, Some(id), "kick.aif", true)
        .unwrap();
    assert_eq!(first.file_name().unwrap(), "kick.aif.wav");
    assert!(first.starts_with(cache_dir.path()));
    assert_eq!(wav_info(&first).0.sample_rate, 44_100);
    assert_eq!(
        snapshot(lib.path()),
        before,
        "nothing written to the library"
    );
    let stamp = fs::metadata(&first).unwrap().modified().unwrap();
    // Same identity: a hit that does not read the source (it is gone) and keeps the file.
    fs::remove_file(&src).unwrap();
    let second = cache
        .playable_wav(&src, Some(id), "kick.aif", false)
        .unwrap();
    assert_eq!(second, first);
    assert!(fs::metadata(&second).unwrap().modified().unwrap() >= stamp);
    assert_eq!(files_in(&cache_dir.path().join("audio")).len(), 1);

    // The library's recorded identity is stale (file replaced since the scan): keyed by what was actually read.
    fs::write(&src, &aiff).unwrap();
    let stale = EntryIdentity { size: 1, crc32: 1 };
    let third = cache
        .playable_wav(&src, Some(stale), "kick.aif", false)
        .unwrap();
    assert_eq!(third, first);
    assert!(files_in(&cache_dir.path().join("tmp")).is_empty());
}

#[test]
fn undecodable_aiff_is_a_typed_error_and_leaves_nothing() {
    let lib = temp();
    let src = lib.path().join("bad.aiff");
    fs::write(&src, b"FORM\0\0\0\x04AIFFnot audio at all").unwrap();
    let cache_dir = temp();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let result = cache.playable_wav(&src, None, "bad.aiff", true);
    assert!(matches!(result, Err(ArchiveError::Audio(_))), "{result:?}");
    assert!(files_in(&cache_dir.path().join("audio")).is_empty());
    assert!(files_in(&cache_dir.path().join("tmp")).is_empty());
}

/// A zip whose only entry `a.wav` fails its CRC32 check.
fn corrupt_zip(dir: &Path) -> PathBuf {
    let wav = fixture::sine_wav(440.0, 0.5);
    let mut bytes = fixture::zip_bytes(vec![Item::File("a.wav", wav.clone(), fixture::S)]);
    let needle = &wav[2000..2032];
    let pos = bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap();
    bytes[pos + 5] ^= 0xFF;
    let zip = dir.join("bad.zip");
    fs::write(&zip, &bytes).unwrap();
    zip
}

#[test]
fn cache_failed_fill_leaves_nothing() {
    let lib = temp();
    let zip = corrupt_zip(lib.path());
    let cache_dir = temp();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let loc = ArchiveLocation::zip(&zip, "a.wav");
    let err = cache.get(&loc, &mut ignore).unwrap_err();
    assert!(matches!(err, ArchiveError::CrcMismatch { .. }), "{err:?}");
    assert!(
        files_in(&cache_dir.path().join("audio")).is_empty(),
        "no empty content dir"
    );
    assert!(
        files_in(&cache_dir.path().join("tmp")).is_empty(),
        "no partial file"
    );
    // Same for a fill refused for lack of space (nothing to evict).
    let ok = fixture::flat(lib.path());
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT).with_headroom(u64::MAX / 2);
    let err = cache
        .get(
            &ArchiveLocation::zip(&ok, "Flat Pack/guitar.wav"),
            &mut ignore,
        )
        .unwrap_err();
    assert!(
        matches!(err, ArchiveError::InsufficientSpace { .. }),
        "{err:?}"
    );
    assert!(files_in(&cache_dir.path().join("audio")).is_empty());
    assert!(files_in(&cache_dir.path().join("tmp")).is_empty());
}

#[test]
fn cache_eviction_prunes_empty_content_dirs() {
    let cache_dir = temp();
    let audio = cache_dir.path().join("audio");
    fs::create_dir_all(audio.join("1-00000000")).unwrap();
    fs::create_dir_all(audio.join("2-00000001")).unwrap();
    fs::write(audio.join("2-00000001").join("x.wav"), b"xx").unwrap();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let report = cache.evict_to_limit().unwrap();
    assert_eq!(report.removed, 0);
    assert!(!audio.join("1-00000000").exists());
    assert!(audio.join("2-00000001").join("x.wav").exists());
}

/// Simulated drive size for [`cache_evicts_to_make_room`]: free space is this minus what the cache holds.
static DRIVE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn dir_size(dir: &Path) -> u64 {
    files_in(dir)
        .iter()
        .map(|p| {
            if p.is_dir() {
                dir_size(p)
            } else {
                fs::metadata(p).map(|m| m.len()).unwrap_or(0)
            }
        })
        .sum()
}

/// Free space probe: the probed dir is the cache's `tmp/`.
fn simulated_space(dir: &Path) -> std::io::Result<u64> {
    let used = dir_size(dir.parent().unwrap());
    Ok(DRIVE
        .load(std::sync::atomic::Ordering::Relaxed)
        .saturating_sub(used))
}

#[test]
fn cache_evicts_to_make_room() {
    let lib = temp();
    let zip = fixture::ovani(lib.path());
    let cache_dir = temp();
    let take = |l: &str| format!("Combos Crits and Fails Sound FX Pack/Sword/Sword Combo {l}.wav");
    let one = fixture::sine_wav(500.0, 0.3).len() as u64;
    // Room for two and a half files; the size limit alone would never evict.
    DRIVE.store(one * 5 / 2, std::sync::atomic::Ordering::Relaxed);
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT).with_space_probe(simulated_space);
    let a = cache
        .get(&ArchiveLocation::zip(&zip, take("A")), &mut ignore)
        .unwrap();
    let b = cache
        .get(&ArchiveLocation::zip(&zip, take("B")), &mut ignore)
        .unwrap();
    let old = SystemTime::now() - Duration::from_secs(3600);
    fs::OpenOptions::new()
        .write(true)
        .open(&a)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let c = cache
        .get(&ArchiveLocation::zip(&zip, take("C")), &mut ignore)
        .unwrap();
    assert!(!a.exists(), "least recently used evicted to make room");
    assert!(b.exists() && c.exists());

    // When evicting everything still would not make room, nothing is evicted and the fill fails cleanly.
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT)
        .with_headroom(one * 10)
        .with_space_probe(simulated_space);
    let err = cache
        .get(&ArchiveLocation::zip(&zip, take("A")), &mut ignore)
        .unwrap_err();
    assert!(
        matches!(err, ArchiveError::InsufficientSpace { .. }),
        "{err:?}"
    );
    assert!(b.exists() && c.exists());
    assert_eq!(files_in(&cache_dir.path().join("audio")).len(), 2);
    assert!(files_in(&cache_dir.path().join("tmp")).is_empty());
}

#[test]
fn cache_open_clears_partial_files() {
    let dir = temp();
    fs::create_dir_all(dir.path().join("tmp")).unwrap();
    fs::write(
        dir.path().join("tmp").join("vc-spool-1-1-x.part"),
        b"partial",
    )
    .unwrap();
    let cache = open_cache(dir.path(), DEFAULT_CACHE_LIMIT);
    assert!(files_in(&dir.path().join("tmp")).is_empty());
    assert_eq!(cache.usage().unwrap(), 0);
}

#[test]
fn cache_is_safe_under_concurrent_requests() {
    let lib = temp();
    let zip = fixture::nested(lib.path());
    let cache_dir = temp();
    let cache = Arc::new(open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT));
    let inner = "Ambient Vol 4 Music Pack.zip";
    let items = fixture::ovani_items("");
    let mut handles = Vec::new();
    for t in 0..12 {
        let cache = Arc::clone(&cache);
        let zip = zip.clone();
        // Half the threads hit the same entry, the rest spread over the pack.
        let (entry, data) = if t % 2 == 0 {
            items[0].clone()
        } else {
            items[t % items.len()].clone()
        };
        handles.push(std::thread::spawn(move || {
            let p = cache
                .get(&ArchiveLocation::nested(&zip, inner, &entry), &mut ignore)
                .unwrap();
            assert_eq!(fs::read(&p).unwrap(), data, "{entry}");
            p
        }));
    }
    let paths: Vec<PathBuf> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(paths[0], paths[2]);
    assert_eq!(files_in(&cache_dir.path().join("packs")).len(), 1);
    assert!(files_in(&cache_dir.path().join("tmp")).is_empty());
}

#[test]
fn extract_to_never_overwrites() {
    let lib = temp();
    let zip = fixture::nested(lib.path());
    let cache_dir = temp();
    let dest = temp();
    let cache = open_cache(cache_dir.path(), DEFAULT_CACHE_LIMIT);
    let loc = ArchiveLocation::nested(
        &zip,
        "Ambient Vol 4 Music Pack.zip",
        "80s Music Pack Vol. 2/Neon Mall (RT 4.142)/80s Vol2 Neon Mall Cut 30.wav",
    );
    let first = cache.extract_to(&loc, dest.path(), &mut ignore).unwrap();
    let second = cache.extract_to(&loc, dest.path(), &mut ignore).unwrap();
    assert_eq!(first, dest.path().join("80s Vol2 Neon Mall Cut 30.wav"));
    assert_eq!(
        second,
        dest.path().join("80s Vol2 Neon Mall Cut 30 (1).wav")
    );
    let expected = fixture::sine_wav(240.0, 0.5);
    assert_eq!(fs::read(&first).unwrap(), expected);
    assert_eq!(fs::read(&second).unwrap(), expected);
}

// ---------------------------------------------------------------------------------------------------------------
// Grouping over a real listing
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn ovani_style_zip_groups_into_song_takes_and_singles() {
    let lib = temp();
    let zip = fixture::nested(lib.path());
    let spool_dir = temp();
    let spool = Spool::new(spool_dir.path()).with_headroom(0);
    let mut outer = ZipReader::open(&zip).unwrap();
    let inner_entry = outer.list().unwrap().inner_zips().next().unwrap().clone();
    let mut spooled = spool
        .spool(&mut outer, &inner_entry, &mut no_progress())
        .unwrap();
    let listing = spooled.reader().list().unwrap();
    let audio: Vec<ZipEntry> = listing.audio().cloned().collect();
    let paths: Vec<&str> = audio.iter().map(|e| e.path.as_str()).collect();
    let groups = grouping::group_paths(&paths);
    let summary: Vec<(GroupType, &str, usize)> = groups
        .iter()
        .map(|g| (g.group_type, g.name.as_str(), g.members.len()))
        .collect();
    assert_eq!(
        summary,
        [
            (GroupType::Song, "80s Vol2 Neon Mall", 5),
            (GroupType::Takes, "Sword Combo", 3),
            (GroupType::Single, "Hooves Grass Loop", 1),
        ]
    );
    let zip_name = zip.file_name().unwrap().to_str().unwrap();
    let mut kinds = Vec::new();
    for g in &groups {
        let lead = &audio[g.lead().index];
        let ancestors = grouping::ancestors(&[zip_name, &inner_entry.path, &lead.path]);
        let pack = grouping::pack_of(&ancestors, g.group_type == GroupType::Song, "Library");
        let analyzed = spooled
            .reader()
            .analyze_entry(lead, &AudioOptions::default())
            .unwrap();
        kinds.push((
            pack,
            grouping::kind_for(&ancestors, analyzed.info.duration_secs),
        ));
    }
    assert_eq!(kinds[0].0, "80s Music Pack Vol. 2");
    // The fixture Main is an 8 s clip, so the duration rule makes it SFX; real Ovani Mains are minutes long.
    assert_eq!(kinds[0].1, TrackKind::Sfx);
    // Not the `Sword` category folder: the nearest `... Pack` above it.
    let sfx_pack = (
        "Combos Crits and Fails Sound FX Pack".to_owned(),
        TrackKind::Sfx,
    );
    assert_eq!(kinds[1], sfx_pack);
    assert_eq!(kinds[2], sfx_pack);
    let song = &groups[0];
    assert_eq!(song.members[0].role, Role::Main);
    assert!(song.members[1..].iter().all(|m| !m.embedded()));
}

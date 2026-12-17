//! VC-08 sanity on the real fixture clips: scan them into an in-memory store with the real models (CPU), then rank
//! with text queries through the search engine. Skips (prints `SKIP`, passes) when the ONNX models are absent.
//!
//! The fixture set has no true "upbeat acoustic" clip (`fixtures/audio/SOURCES.md`): the plucked/strummed guitar solo
//! stands in for it, against the dark ambient pieces (dark alley, ambient pad).
//!
//! The 1.2M-window benchmark is `#[ignore]`d:
//! ```text
//! cargo test -p vc-core --release --test search_fixtures -- --ignored --nocapture
//! ```

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod golden;

use std::collections::HashSet;
use std::time::Instant;

use golden::*;
use vc_core::audio::{AudioOptions, WindowConfig, analyze_file};
use vc_core::model::{
    AudioEncoder, DEFAULT_QUERY_TEMPLATE, DevicePreference, ModelFiles, TextEncoder,
};
use vc_core::search::{QueryVector, SearchIndex, SearchOptions, encode_text_query};
use vc_core::store::{
    AudioSpec, EMBEDDING_DIM, GroupMemberSpec, GroupSpec, GroupType, LocationSource, Store,
    TrackKind, WindowEmbedding,
};

const MODELS: [&str; 2] = ["clap-htsat-unfused", "larger_clap_general"];

const CLIPS: [&str; 8] = [
    "guitar_solo_8s_mono_44k1_16bit.wav",
    "ambient_pad_6s_mono_48k_24bit.wav",
    "ambient_pad_20s_mono_48k_16bit.flac",
    "dark_alley_20s_stereo_44k1.ogg",
    "synth_hiphop_20s_stereo_48k.mp3",
    "synth_hiphop_6s_mono_44k1_16bit.aiff",
    "orchestra_20s_stereo_44k1.m4a",
    "orchestra_75s_mono_44k1.mp3",
];

/// Scans every fixture clip into a fresh store as singles named after the file stem.
fn scan_fixtures(
    dir: &std::path::Path,
    model_id: &str,
) -> (Store, HashSet<vc_core::store::RootId>) {
    let store = Store::open_in_memory().unwrap();
    let vol = store
        .upsert_volume("{fixtures}", None, "Fixtures", 1)
        .unwrap();
    let root = store
        .add_root(vol, "fixtures/audio", "fixtures", 1)
        .unwrap()
        .root_id;
    let gen_ = store.begin_generation().unwrap();
    let mut audio =
        AudioEncoder::load(&ModelFiles::in_dir(dir).audio, DevicePreference::Cpu).unwrap();
    for clip in CLIPS {
        let analyzed =
            analyze_file(&audio_fixtures_dir().join(clip), &AudioOptions::default()).unwrap();
        let windows: Vec<&[f32]> = analyzed
            .windows
            .iter()
            .map(|w| w.samples.as_slice())
            .collect();
        let emb = audio.embed_windows(&windows).unwrap();
        let (id, _) = store
            .record_track(
                &AudioSpec {
                    size: analyzed.info.size as i64,
                    crc32: analyzed.info.crc32,
                    duration_sec: Some(analyzed.info.duration_secs),
                    ..AudioSpec::default()
                },
                root,
                &LocationSource::Loose {
                    rel_path: clip.into(),
                },
                analyzed.info.size as i64,
                1,
                gen_,
            )
            .unwrap();
        let stored: Vec<WindowEmbedding> = analyzed
            .windows
            .iter()
            .zip(emb.rows())
            .map(|(w, v)| WindowEmbedding::from_f32(w.start_sec as f32, v))
            .collect();
        store.replace_embeddings(id, model_id, &stored).unwrap();
        let name = clip.split('.').next().unwrap().to_owned();
        store
            .upsert_group(&GroupSpec {
                group_type: GroupType::Single,
                pack: "fixtures".into(),
                name: name.clone(),
                kind: TrackKind::Music,
                main_audio_id: None,
                source: None,
                members: vec![GroupMemberSpec {
                    audio_id: id,
                    label: name,
                    sort: 0,
                    embedded: true,
                }],
            })
            .unwrap();
    }
    (store, HashSet::from([root]))
}

fn rank_of(names: &[String], prefix: &str) -> usize {
    names.iter().position(|n| n.starts_with(prefix)).unwrap()
}

/// The ticket's "upbeat acoustic ranks the acoustic fixture above the dark ambient one" does **not** hold for these
/// clips: measured 2026-12-17, `clap-htsat-unfused` ranks the guitar solo last of 8 for "upbeat acoustic" (templated
/// and raw); `larger_clap_general` ranks it 3rd/2nd. The guitar clip is a minor-key solo, not an upbeat acoustic
/// piece. So this asserts the mood contrast the clips do support, in both directions, on every local model and with
/// and without the default template, and only prints the "upbeat acoustic" ranking (for VC-11).
#[test]
fn text_queries_rank_matching_fixtures() {
    let _guard = heavy_lock();
    let g = Golden::load();
    for model in MODELS {
        let Some(dir) = g.model_dir(model) else {
            continue;
        };
        let (store, online) = scan_fixtures(&dir, model);
        let index = SearchIndex::load(&store, model, WindowConfig::default()).unwrap();
        assert_eq!(index.audio_count(), CLIPS.len());
        let files = ModelFiles::in_dir(&dir);
        let mut text =
            TextEncoder::load(&files.text, &files.tokenizer, DevicePreference::Cpu).unwrap();
        let opts = SearchOptions {
            online_roots: online,
            ..SearchOptions::default()
        };
        for template in [Some(DEFAULT_QUERY_TEMPLATE), None] {
            let tag = if template.is_some() {
                "templated"
            } else {
                "raw"
            };
            let mut run = |q: &str| {
                let q = encode_text_query(&mut text, q, template).unwrap();
                let r = index.search(&q, &opts);
                assert_eq!(r.rows.len(), CLIPS.len());
                assert!(r.rows.iter().all(|r| r.online));
                r
            };
            let names = |r: &vc_core::search::SearchResults| -> Vec<String> {
                r.rows.iter().map(|r| r.name.clone()).collect()
            };

            let r = run("upbeat acoustic");
            for row in &r.rows {
                eprintln!(
                    "{model} {tag} 'upbeat acoustic': {:>5.1}% cos {:.4}  {}",
                    row.match_percent, row.cosine, row.name
                );
            }

            let n = names(&run("guitar"));
            assert_eq!(rank_of(&n, "guitar_solo"), 0, "{model} {tag} guitar: {n:?}");

            let r = run("dark ambient");
            let n = names(&r);
            assert!(
                rank_of(&n, "dark_alley") < rank_of(&n, "guitar_solo"),
                "{model} {tag} dark ambient: {n:?}"
            );
            // The splice strip of the 20 s dark alley clip: its two 10 s windows on the result scale.
            let alley = &r.rows[rank_of(&n, "dark_alley")];
            let ws = index
                .window_scores(alley.audio_id, &r.query, r.scale)
                .unwrap();
            assert_eq!(ws.len(), 2);
            assert!(
                ws.iter()
                    .all(|w| (0.0..=1.0).contains(&w.s) && w.len_sec == 10.0)
            );

            let n = names(&run("synth hip hop"));
            assert!(
                n[0].starts_with("synth_hiphop"),
                "{model} {tag} synth: {n:?}"
            );
        }
    }
}

/// 1.2M windows (50k tracks x 24) through `store::load_embedding_matrix`, then ms/query at the default thread cap and
/// on all cores; then the same matrix built incrementally (one `set_vectors` per track) to check growth.
#[test]
#[ignore = "benchmark: writes a ~1.4 GB SQLite file to the temp dir"]
fn bench_1_2m_windows() {
    const TRACKS: usize = 50_000;
    const WINDOWS: usize = 24;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bench.db");
    let model = "bench";
    {
        let store = Store::open(&path).unwrap();
        let vol = store.upsert_volume("{bench}", None, "Bench", 1).unwrap();
        let root = store.add_root(vol, "lib", "E:\\lib", 1).unwrap().root_id;
        let gen_ = store.begin_generation().unwrap();
        let t = Instant::now();
        let mut seed = 0x9E37_79B9_u32;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32) - 0.5
        };
        for chunk in 0..TRACKS / 1000 {
            store
                .atomic(|s| {
                    for k in 0..1000 {
                        let n = chunk * 1000 + k;
                        let (id, _) = s.record_track(
                            &AudioSpec {
                                size: n as i64 + 1,
                                crc32: n as u32,
                                duration_sec: Some(240.0),
                                ..AudioSpec::default()
                            },
                            root,
                            &LocationSource::Loose {
                                rel_path: format!("t{n}.wav"),
                            },
                            1,
                            1,
                            gen_,
                        )?;
                        let windows: Vec<WindowEmbedding> = (0..WINDOWS)
                            .map(|w| {
                                let mut v: Vec<f32> = (0..EMBEDDING_DIM).map(|_| rnd()).collect();
                                vc_core::model::l2_normalize(&mut v);
                                WindowEmbedding::from_f32(w as f32 * 10.0, &v)
                            })
                            .collect();
                        s.replace_embeddings(id, model, &windows)?;
                        s.upsert_group(&GroupSpec {
                            group_type: GroupType::Single,
                            pack: format!("Pack {}", n % 80),
                            name: format!("Track {n}"),
                            kind: if n % 3 == 0 {
                                TrackKind::Sfx
                            } else {
                                TrackKind::Music
                            },
                            main_audio_id: None,
                            source: None,
                            members: vec![GroupMemberSpec {
                                audio_id: id,
                                label: "x".into(),
                                sort: 0,
                                embedded: true,
                            }],
                        })?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        eprintln!("populate: {:.1} s", t.elapsed().as_secs_f64());
    }
    let db_bytes = std::fs::metadata(&path).unwrap().len();
    let store = Store::open(&path).unwrap();
    let mib = |b: usize| b as f64 / 1048576.0;
    let t = Instant::now();
    let mut index = SearchIndex::load(&store, model, WindowConfig::default()).unwrap();
    let load = t.elapsed();
    assert_eq!(index.window_count(), TRACKS * WINDOWS);
    let bytes = index.matrix_bytes();
    eprintln!(
        "load: {:.2} s for {} windows / {} audio; matrix live {:.0} MiB, capacity {:.0} MiB ({:.3}x); db file {:.0} MiB",
        load.as_secs_f64(),
        index.window_count(),
        index.audio_count(),
        mib(bytes.live),
        mib(bytes.capacity),
        bytes.capacity as f64 / bytes.live as f64,
        mib(db_bytes as usize)
    );
    let all_threads = std::thread::available_parallelism().map_or(1, usize::from);
    bench_queries(&index, "loaded, default threads (min(cores, 8))");
    index.set_search_threads(all_threads);
    bench_queries(&index, &format!("loaded, {all_threads} threads"));
    index.set_search_threads(8);
    bench_queries(&index, "loaded, 8 threads");
    drop(index);

    // Built incrementally, as a scan from empty does: catalog first, then one set_vectors per track.
    let t = Instant::now();
    let mut index = SearchIndex::load(&store, "no-vectors", WindowConfig::default()).unwrap();
    let ids: Vec<_> = store
        .list_groups()
        .unwrap()
        .iter()
        .map(|g| g.members[0].audio_id)
        .collect();
    let mut peak_capacity = 0;
    for id in ids {
        let windows = store.embedding_windows(id, model).unwrap();
        index.set_vectors(id, &windows).unwrap();
        peak_capacity = peak_capacity.max(index.matrix_bytes().capacity);
    }
    let bytes = index.matrix_bytes();
    eprintln!(
        "incremental: {:.2} s for {} windows; matrix live {:.0} MiB, capacity {:.0} MiB ({:.3}x), peak capacity {:.0} MiB",
        t.elapsed().as_secs_f64(),
        index.window_count(),
        mib(bytes.live),
        mib(bytes.capacity),
        bytes.capacity as f64 / bytes.live as f64,
        mib(peak_capacity)
    );
    assert_eq!(index.window_count(), TRACKS * WINDOWS);
    bench_queries(&index, "incremental, default threads");
    index.set_search_threads(all_threads);
    bench_queries(&index, &format!("incremental, {all_threads} threads"));
}

fn bench_queries(index: &SearchIndex, label: &str) {
    let opts = SearchOptions {
        top_k: 100,
        ..SearchOptions::default()
    };
    let mut times = Vec::new();
    for i in 0..30 {
        let q = QueryVector::new(
            (0..EMBEDDING_DIM)
                .map(|d| ((d * 31 + i * 7) as f32).sin())
                .collect(),
        )
        .unwrap();
        let t = Instant::now();
        let r = index.search(&q, &opts);
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(r.rows.len(), 100);
    }
    times.sort_by(f64::total_cmp);
    eprintln!(
        "search {label}: top 100 of {} rows: median {:.1} ms, min {:.1} ms, max {:.1} ms",
        index.audio_count(),
        times[times.len() / 2],
        times[0],
        times[times.len() - 1],
    );
}

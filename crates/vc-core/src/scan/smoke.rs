//! Read-only end-to-end smoke scan of a real library with the real model. Ignored by default:
//!
//! ```text
//! set VC_SMOKE_LIBRARY=E:\Ovani Music
//! set VC_MODELS_DIR=D:\src\Vibecheck\models
//! cargo test -p vc-core --release scan::smoke -- --ignored --nocapture
//! ```
//!
//! Scans the library into a temp database on the internal drive (spool there too; the test refuses a temp dir inside
//! the library), prints progress every 10 s, the report, a no-op rescan and a few text searches. The library is only
//! read. `VC_SMOKE_MODEL` picks the model directory (default `xenova-clap-htsat-unfused`); `VC_SMOKE_DB` keeps the
//! database at that path instead of a temp dir (e.g. to inspect it afterwards).

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::audio::WindowConfig;
use crate::model::{DEFAULT_QUERY_TEMPLATE, DevicePreference, ModelFiles, TextEncoder};
use crate::search::{SearchIndex, SearchOptions, encode_text_query};
use crate::volumes::{RootAdded, SystemVolumes, add_root};

#[test]
#[ignore = "reads a real library and the real model; see the module docs"]
fn smoke_scan_real_library() {
    let Ok(library) = std::env::var("VC_SMOKE_LIBRARY") else {
        println!("SKIP: set VC_SMOKE_LIBRARY");
        return;
    };
    let library = PathBuf::from(library);
    let models =
        PathBuf::from(std::env::var("VC_MODELS_DIR").unwrap_or_else(|_| "../../models".into()));
    let model_name =
        std::env::var("VC_SMOKE_MODEL").unwrap_or_else(|_| "xenova-clap-htsat-unfused".into());
    let files = ModelFiles::in_dir(&models.join(&model_name));
    let tmp = tempfile::tempdir().unwrap();
    assert!(
        !tmp.path().starts_with(&library),
        "temp dir inside the library"
    );
    let db_path =
        std::env::var("VC_SMOKE_DB").map_or_else(|_| tmp.path().join("library.db"), PathBuf::from);
    assert!(
        !db_path.starts_with(&library),
        "database inside the library"
    );

    let volumes: Arc<dyn crate::volumes::VolumeProvider> = Arc::new(SystemVolumes);
    let store = Store::open(&db_path).unwrap();
    let root = match add_root(&store, volumes.as_ref(), &library, plan::unix_now()).unwrap() {
        RootAdded::Added { root_id, .. } | RootAdded::AlreadyAdded { root_id, .. } => root_id,
        other => panic!("{other:?}"),
    };
    let encoder = crate::model::AudioEncoder::load(&files.audio, DevicePreference::Auto).unwrap();
    let embedder: Box<dyn AudioEmbedder> =
        Box::new(ClapAudioEmbedder::new(encoder, model_name.clone()));
    let index = Arc::new(SharedIndex::new(
        SearchIndex::load(&store, &model_name, WindowConfig::default()).unwrap(),
    ));
    drop(store);
    let ctx = ScanContext {
        db_path: db_path.clone(),
        volumes,
        embedder: Arc::new(Mutex::new(embedder)),
        index: Some(Arc::clone(&index)),
        spool: Spool::new(tmp.path().join("spool")),
        config: ScanConfig::default(),
    };
    println!("config: {:?}", ctx.config);

    let last = Mutex::new(Instant::now());
    let progress = |p: &ScanProgress| {
        let mut last = last.lock().unwrap();
        if last.elapsed() >= Duration::from_secs(10) {
            *last = Instant::now();
            println!(
                "{:?} files {}/{} zips {}/{} (opened {}, skipped {}) embedded {} ({} windows) dup {} skip {} err {} | {}",
                p.phase,
                p.files_done,
                p.files_found,
                p.zips_done,
                p.zips_found,
                p.zips_opened,
                p.zips_skipped,
                p.embedded,
                p.windows,
                p.duplicates,
                p.skipped,
                p.errors,
                p.current.as_deref().unwrap_or("")
            );
        }
    };
    let cancel = AtomicBool::new(false);
    let first = scan_root(&ctx, root, &cancel, &progress);
    println!(
        "FIRST SCAN: {:?} in {:.1?}\n{:#?}",
        first.outcome, first.elapsed, first.progress
    );
    let second = scan_root(&ctx, root, &cancel, &progress);
    println!(
        "RESCAN: {:?} in {:.1?}\n{:#?}",
        second.outcome, second.elapsed, second.progress
    );

    let store = Store::open(&db_path).unwrap();
    let errors = store.list_scan_errors(root).unwrap();
    println!(
        "audio {} groups {} locations {} errors {}",
        store.count_audio().unwrap(),
        store.list_groups().unwrap().len(),
        store.count_locations(root).unwrap(),
        errors.len()
    );
    for e in errors.iter().take(25) {
        println!("  error: {} :: {}", e.location, e.error);
    }
    let idx = index.read();
    println!(
        "index: {} audio, {} windows, {:?}",
        idx.audio_count(),
        idx.window_count(),
        idx.matrix_bytes()
    );
    let mut text =
        TextEncoder::load(&files.text, &files.tokenizer, DevicePreference::Auto).unwrap();
    let opts = SearchOptions {
        top_k: 5,
        online_roots: [root].into_iter().collect(),
        ..SearchOptions::default()
    };
    for q in [
        "rainy day in a graveyard",
        "epic orchestral boss battle",
        "sword hit",
        "cozy lo-fi coffee shop",
    ] {
        let query = encode_text_query(&mut text, q, Some(DEFAULT_QUERY_TEMPLATE)).unwrap();
        let t = Instant::now();
        let r = idx.search(&query, &opts);
        println!("search {q:?} ({:.1?}):", t.elapsed());
        for row in &r.rows {
            println!(
                "  {:>5.1}% {:.3} {} > {} [{:?}, {} members]",
                row.match_percent,
                row.cosine,
                row.pack,
                row.name,
                row.kind,
                row.members.len()
            );
        }
    }
}

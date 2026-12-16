//! DirectML parity and the windows/sec benchmark. `#[ignore]`: they need a DirectX 12 GPU and the local models.
//!
//! ```text
//! cargo test -p vc-core --release --test model_gpu -- --ignored --nocapture --test-threads=1
//! ```

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod golden;

use std::time::Instant;

use golden::*;
use vc_core::audio::{Resampler, TARGET_SAMPLE_RATE, decode_bytes};
use vc_core::model::{
    AudioEncoder, Device, DevicePreference, FEATURE_LEN, MelExtractor, ModelFiles, TextEncoder,
    cosine, list_devices, onnxruntime_version,
};

/// Cosine floor on DirectML. Its kernels (bicubic `Resize`, attention, reductions in a different order, possibly
/// TF32-free fp32 but fused) differ from the CPU provider at about 1e-6..1e-5 relative per element (FEATURES.md
/// section 6), which bounds `1 - cos` near 1e-9..1e-10; measured values are printed. 0.99999 is the same floor the
/// CPU end-to-end test uses and 100x stricter than the ticket's 0.999.
const COS_DIRECTML: f64 = 0.999_99;

const MODELS: [&str; 2] = ["clap-htsat-unfused", "larger_clap_general"];

#[test]
#[ignore = "needs a DirectX 12 GPU and the local models"]
fn directml_devices_and_auto_selection() {
    eprintln!("onnxruntime: {}", onnxruntime_version());
    for d in list_devices().unwrap() {
        eprintln!("device: {d}");
    }
    let g = Golden::load();
    let Some(dir) = g.model_dir("clap-htsat-unfused") else {
        return;
    };
    let enc = AudioEncoder::load(&ModelFiles::in_dir(&dir).audio, DevicePreference::Auto).unwrap();
    eprintln!("Auto -> {}", enc.device());
    assert_eq!(enc.device().device, Device::DirectMl, "{}", enc.device());
}

#[test]
#[ignore = "needs a DirectX 12 GPU and the local models"]
fn directml_parity() {
    let g = Golden::load();
    for model in MODELS {
        let Some(dir) = g.model_dir(model) else {
            continue;
        };
        let _lock = heavy_lock();
        let files = ModelFiles::in_dir(&dir);
        let mut enc = AudioEncoder::load(&files.audio, DevicePreference::DirectMl).unwrap();
        assert_eq!(enc.device().device, Device::DirectMl);

        let rows = embed_golden_mels(&g, &mut enc);
        let (w, c) = min_with_label(&audio_cosines(&g, model, "audio_embeds", &rows));
        eprintln!(
            "{model} DirectML from golden mels: 1-cos vs PyTorch max {:.2e} ({w})",
            1.0 - c
        );
        assert!(c >= COS_DIRECTML, "{model}: {c}");

        let wins = end_to_end_windows(&g);
        for batch in [1, 8] {
            let rows: Vec<(usize, Vec<f32>)> = embed_windows(&mut enc, &wins, batch)
                .into_iter()
                .enumerate()
                .collect();
            let (w, c) = min_with_label(&audio_cosines(&g, model, "audio_embeds", &rows));
            eprintln!(
                "{model} DirectML end to end, batch {batch}: 1-cos vs PyTorch max {:.2e} ({w})",
                1.0 - c
            );
            assert!(c >= COS_DIRECTML, "{model}: {c}");
        }

        let mut text =
            TextEncoder::load(&files.text, &files.tokenizer, DevicePreference::DirectMl).unwrap();
        assert_eq!(text.device().device, Device::DirectMl);
        let texts: Vec<&str> = g
            .texts()
            .iter()
            .map(|t| t["text"].as_str().unwrap())
            .collect();
        let e = text.embed(&texts).unwrap();
        let want = g.embeds(model, "text_embeds");
        let worst = (0..texts.len())
            .map(|i| cosine(e.row(i), want.row(i)))
            .fold(1.0f64, f64::min);
        eprintln!(
            "{model} DirectML text: 1-cos vs PyTorch max {:.2e}",
            1.0 - worst
        );
        assert!(worst >= COS_DIRECTML, "{model}: {worst}");
    }
}

fn bench_audio(model: &str, files: &ModelFiles, pref: DevicePreference, features: &[f32]) {
    let mut enc = match AudioEncoder::load(&files.audio, pref) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("{model} {pref:?}: cannot load: {e}");
            return;
        }
    };
    for batch in [1usize, 8, 32] {
        let input = &features[..batch * FEATURE_LEN];
        // Warm-up: the first run of a shape allocates (and on DirectML compiles) kernels.
        enc.embed_features(input).unwrap();
        // Three rounds of 64 windows; the machine is shared (other builds), so report the median and the best.
        let runs = 64usize.max(batch * 2) / batch;
        let mut rates: Vec<f64> = (0..3)
            .map(|_| {
                let t = Instant::now();
                for _ in 0..runs {
                    enc.embed_features(input).unwrap();
                }
                (runs * batch) as f64 / t.elapsed().as_secs_f64()
            })
            .collect();
        rates.sort_by(f64::total_cmp);
        eprintln!(
            "BENCH {model:<22} {:<14} batch {batch:>2}: median {:>6.1} windows/s, best {:>6.1} ({:.1} ms/window)",
            enc.device().to_string(),
            rates[1],
            rates[2],
            1e3 / rates[1]
        );
    }
}

fn bench_text(model: &str, files: &ModelFiles, pref: DevicePreference) {
    let Ok(mut enc) = TextEncoder::load(&files.text, &files.tokenizer, pref) else {
        return;
    };
    let q = "This is a piece of music that sounds like: Rainy day in a graveyard";
    enc.embed(&[q]).unwrap();
    let t = Instant::now();
    for _ in 0..20 {
        enc.embed(&[q]).unwrap();
    }
    eprintln!(
        "BENCH {model:<22} {:<14} text query: {:.1} ms",
        enc.device().to_string(),
        t.elapsed().as_secs_f64() * 1e3 / 20.0
    );
}

#[test]
#[ignore = "benchmark; needs a DirectX 12 GPU and the local models"]
fn benchmark_windows_per_sec() {
    let g = Golden::load();
    let _lock = heavy_lock();
    // 32 real feature matrices (the 12 golden mels, repeated).
    let mels: Vec<Vec<f32>> = g
        .windows()
        .iter()
        .filter_map(|w| g.window_mel(w).map(|m| m.data))
        .collect();
    let features: Vec<f32> = mels.iter().cycle().take(32).flatten().copied().collect();

    // CPU-side preprocessing, single thread.
    let mel = MelExtractor::new();
    let w = g.window_samples(&g.windows()[0]).unwrap();
    mel.features(&w).unwrap();
    let t = Instant::now();
    for _ in 0..20 {
        mel.features(&w).unwrap();
    }
    eprintln!(
        "BENCH mel features (1 thread): {:.1} ms/window",
        t.elapsed().as_secs_f64() * 1e3 / 20.0
    );
    let fx = g
        .fixtures()
        .iter()
        .find(|f| f["id"] == "orchestra_75s_mono_44k1")
        .unwrap();
    let path = fixture_path(fx);
    let bytes = std::fs::read(&path).unwrap();
    let t = Instant::now();
    let d = decode_bytes(&bytes, ext_of(&path), 3600.0).unwrap();
    let t_dec = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let r = Resampler::new(d.sample_rate, TARGET_SAMPLE_RATE).unwrap();
    let mut out = Vec::new();
    r.process_range(&d.mono, 0, r.output_len(d.mono.len()), &mut out);
    let t_rs = t.elapsed().as_secs_f64();
    eprintln!(
        "BENCH 75 s MP3 (1 thread): decode {:.0} ms, resample 44.1->48 kHz {:.0} ms ({:.0}x real time)",
        t_dec * 1e3,
        t_rs * 1e3,
        75.0 / t_rs
    );

    for model in MODELS {
        let Some(dir) = g.model_dir(model) else {
            continue;
        };
        let files = ModelFiles::in_dir(&dir);
        for pref in [DevicePreference::DirectMl, DevicePreference::Cpu] {
            bench_audio(model, &files, pref, &features);
            bench_text(model, &files, pref);
        }
    }
}

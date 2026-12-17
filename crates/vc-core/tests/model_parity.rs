//! VC-04 parity against `fixtures/golden/` (built by `tools/golden.py` from ffmpeg + scipy + HF/PyTorch), on CPU.
//!
//! Layering (each stage is tested on its own input, so a failure points at one stage):
//! 1. decode lengths and the resampler against the stored 48 kHz samples;
//! 2. the mel extractor against the stored mels, fed the stored samples (independent of decoding);
//! 3. ONNX audio embeddings for every golden window and both models, from the golden mels, from the stored samples
//!    and end to end from the fixture files (symphonia decode + resample + windowing + fit + mel + ort);
//! 4. token ids for every golden text, and text embeddings;
//! 5. `plan_windows` against `index.json` -> `window_rule.cases`.
//!
//! Tests that need the ONNX files print `SKIP` and pass when the models directory is absent or empty, as in CI (see
//! `golden::models_dir`); `VC_REQUIRE_MODELS=1` turns every such skip into a failure. A models directory with content
//! must be complete: any missing or misnamed file fails every model test with the list of missing files. The token
//! id tests never skip: without models they use the committed `fixtures/tokenizer/tokenizer.json` (under
//! `VC_REQUIRE_MODELS=1` they fail instead). DirectML and the benchmark are in `model_gpu.rs` (`#[ignore]`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod golden;

use golden::*;
use serde_json::Value;
use vc_core::audio::{
    Resampler, TARGET_SAMPLE_RATE, WindowConfig, decode_bytes, plan_windows, resample,
};
use vc_core::model::{
    AudioEncoder, DEFAULT_QUERY_TEMPLATE, DevicePreference, Embeddings, FEATURE_LEN, FitPath,
    MAX_TEXT_CHARS, MAX_TEXT_TOKENS, MelExtractor, ModelError, ModelFiles, TextEncoder,
    TextTokenizer, TextUnit, apply_template, cosine, fit_window,
};

// ---------------------------------------------------------------------------------------------------------------
// Tolerances. Measured values (2026-12-16, this machine) are in the comments and in the ticket Log.
// ---------------------------------------------------------------------------------------------------------------

/// Mel max-abs error in dB, Rust from the stored samples vs the golden mel. Both sides compute in float64 and round
/// to float32 once; the only possible differences are float64 summation order in the FFT (rustfft vs pocketfft) and
/// the mel matmul (~1e-16 relative), which could flip the final float32 rounding by one ulp. One ulp of a value in
/// [-128, 128) dB is at most 7.6e-6 dB, so 1e-4 dB allows a dozen ulps (FEATURES.md calls 1e-3 dB generous).
/// Measured: 0 dB, all 12 x 64064 values bit-identical.
const MEL_MAX_ABS_DB: f64 = 1e-4;

/// Lossy decode (symphonia vs ffmpeg) signal-to-error floor in dB. Measured 123.1-139.9 dB (max abs <= 1.15e-6,
/// float32 rounding level). A one-packet misalignment gives about 0 dB, so 100 dB catches any alignment or decoder
/// configuration regression and leaves 20 dB of headroom for symphonia updates.
const LOSSY_MIN_SNR_DB: f64 = 100.0;

/// Cosine floor when the graph gets exactly the reference's input: the golden mels, the Rust mels (bit-identical
/// to them) or the golden token ids. Only onnxruntime (1.31 here, 1.23.2 in Python) and CPU kernel/thread
/// scheduling differ. Measured max `1 - cos`: audio 1.6e-10 vs PyTorch (Python's own ONNX vs PyTorch is 1.6e-10
/// too) and 3.0e-13 vs onnxruntime-python; text 3.5e-12. 1e-6 leaves four orders of magnitude for other CPUs
/// (AVX2 vs AVX-512 kernels) and onnxruntime updates while still catching any real feature or graph error.
const COS_SAME_INPUT: f64 = 0.999_999;

/// Cosine floor end to end (Rust decode + resample + windows + fit + mel + ort) vs PyTorch on ffmpeg-decoded audio.
/// Measured max `1 - cos` 3.0e-7 (larger_clap_general, `synth_hiphop_20s_stereo_48k#0`, an MP3), i.e. the lossy
/// decoder difference at 123 dB SNR. The ticket's go/no-go target is 0.999; 0.99999 is 33x the measured error.
const COS_END_TO_END: f64 = 0.999_99;

fn golden() -> Golden {
    Golden::load()
}

// ---------------------------------------------------------------------------------------------------------------
// 5. Windowing rule
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn plan_windows_matches_window_rule_cases() {
    let g = golden();
    let rule = &g.index["window_rule"];
    assert_eq!(rule["status"], "settled");
    let cases = rule["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 11);
    for case in cases {
        let n = case["n"].as_u64().unwrap() as usize;
        let want: Vec<(usize, usize)> = case["windows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| {
                (
                    w[0].as_u64().unwrap() as usize,
                    w[1].as_u64().unwrap() as usize,
                )
            })
            .collect();
        let got: Vec<(usize, usize)> = plan_windows(n, &WindowConfig::default())
            .unwrap()
            .iter()
            .map(|s| (s.start_sample, s.len))
            .collect();
        assert_eq!(got, want, "n = {n}");
    }
}

#[test]
fn fit_paths_match_golden_windows() {
    let g = golden();
    for w in g.windows() {
        let len = w["length"].as_u64().unwrap() as usize;
        let path = FitPath::for_len(len).unwrap();
        assert_eq!(path.golden_name(), w["extractor_path"], "{}", w["id"]);
        assert_eq!(w["fed_offset"], 0);
        let fed = w["fed_length"].as_u64().unwrap() as usize;
        assert_eq!(fed, len.min(480_000), "{}", w["id"]);
    }
}

#[test]
fn fit_window_rejects_empty() {
    assert!(matches!(fit_window(&[]), Err(ModelError::EmptyWindow)));
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Decode lengths, decode samples and the resampler
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn decoded_lengths_match_native_frames() {
    let g = golden();
    for fx in g.fixtures() {
        let path = fixture_path(fx);
        let bytes = std::fs::read(&path).unwrap();
        let d = decode_bytes(&bytes, ext_of(&path), 3600.0).unwrap();
        let name = fx["id"].as_str().unwrap();
        assert_eq!(
            u64::from(d.sample_rate),
            fx["native_rate"].as_u64().unwrap(),
            "{name}"
        );
        assert_eq!(
            u64::from(d.channels),
            fx["native_channels"].as_u64().unwrap(),
            "{name}"
        );
        // Exact: a one-packet shift (1105 samples for MP3) would move every window by 23 ms.
        assert_eq!(
            d.mono.len() as u64,
            fx["native_frames"].as_u64().unwrap(),
            "{name}"
        );
        let r = Resampler::new(d.sample_rate, TARGET_SAMPLE_RATE).unwrap();
        assert_eq!(
            r.output_len(d.mono.len()) as u64,
            fx["n_samples_48k"].as_u64().unwrap(),
            "{name}"
        );
    }
}

/// Golden windows of real fixtures that have stored samples, with the fixture they come from.
fn stored_real_windows(g: &Golden) -> Vec<(Value, Value, Vec<f32>)> {
    let mut out = Vec::new();
    for w in g.windows() {
        if w["synthetic"] == true {
            continue;
        }
        let Some(samples) = g.window_samples(w) else {
            continue;
        };
        let fx = g
            .fixtures()
            .iter()
            .find(|f| f["id"] == w["source"])
            .unwrap()
            .clone();
        out.push((w.clone(), fx, samples));
    }
    out
}

#[test]
fn lossless_decode_and_resampler_match_golden_samples() {
    // Integer PCM decodes identically in symphonia and ffmpeg (x / 2^(bits-1)), so for WAV/FLAC/AIFF any difference
    // is the resampler's. The reference rounds a float64 sum to float32 once; Rust sums the same terms in the same
    // order, but sin/I0 rounding in float64 may differ by an ulp, which could flip the final float32 rounding: the
    // bound is 1 ulp per sample (0 at 48 kHz, no resampling). Measured: bit-exact, 0 of 1 920 000 samples differ.
    let g = golden();
    let mut checked = 0;
    for (w, fx, stored) in stored_real_windows(&g) {
        let path = fixture_path(&fx);
        if !matches!(ext_of(&path), Some("wav" | "flac" | "aiff")) {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let d = decode_bytes(&bytes, ext_of(&path), 3600.0).unwrap();
        let rate = d.sample_rate;
        let full = resample(&d.mono, rate, TARGET_SAMPLE_RATE).unwrap();
        let start = w["start"].as_u64().unwrap() as usize;
        let ours = &full[start..start + stored.len()];
        let worst = ours
            .iter()
            .zip(&stored)
            .map(|(a, b)| ulp_distance(*a, *b))
            .max()
            .unwrap();
        let differing = ours.iter().zip(&stored).filter(|(a, b)| a != b).count();
        eprintln!(
            "{} ({} Hz): {differing}/{} samples differ, max {worst} ulp, max abs {:.3e}",
            w["id"],
            rate,
            stored.len(),
            max_abs_diff(ours, &stored)
        );
        if rate == TARGET_SAMPLE_RATE {
            assert_eq!(
                differing, 0,
                "{}: 48 kHz lossless must be bit-exact",
                w["id"]
            );
        } else {
            assert!(worst <= 1, "{}: {worst} ulp", w["id"]);
        }
        checked += 1;
    }
    assert_eq!(checked, 5, "2 FLAC windows, 24-bit WAV, 16-bit WAV, AIFF");
}

#[test]
fn lossy_decode_is_close_to_ffmpeg() {
    let g = golden();
    let mut checked = 0;
    let mut by_source: std::collections::HashMap<String, Vec<f32>> = Default::default();
    for w in g.windows() {
        let Some(stored) = g.window_samples(w) else {
            continue;
        };
        let source = w["source"].as_str().unwrap().to_string();
        let fx = g.fixtures().iter().find(|f| f["id"] == source).unwrap();
        let path = fixture_path(fx);
        if !matches!(ext_of(&path), Some("mp3" | "ogg" | "m4a")) {
            continue;
        }
        let full = by_source.entry(source).or_insert_with(|| {
            let d = decode_bytes(&std::fs::read(&path).unwrap(), ext_of(&path), 3600.0).unwrap();
            resample(&d.mono, d.sample_rate, TARGET_SAMPLE_RATE).unwrap()
        });
        let start = w["start"].as_u64().unwrap() as usize;
        let ours = &full[start..start + stored.len()];
        let snr = snr_db(&stored, ours);
        eprintln!(
            "{}: SNR {snr:.1} dB vs ffmpeg, max abs {:.3e}",
            w["id"],
            max_abs_diff(ours, &stored)
        );
        assert!(snr > LOSSY_MIN_SNR_DB, "{}: SNR {snr:.1} dB", w["id"]);
        checked += 1;
    }
    assert_eq!(
        checked, 5,
        "ogg, m4a, mp3 48 kHz, mp3 44.1 kHz window 0 and its 5 s tail"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Mel from the stored samples
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn mel_matches_golden_from_stored_samples() {
    let g = golden();
    let mel = MelExtractor::new();
    let mut checked = 0;
    let mut worst_all = 0.0f64;
    for w in g.windows() {
        let (Some(samples), Some(want)) = (g.window_samples(w), g.window_mel(w)) else {
            continue;
        };
        assert_eq!(want.shape, vec![1001, 64]);
        assert_eq!(samples.len() as u64, w["length"].as_u64().unwrap());
        let got = mel.features(&samples).unwrap();
        let worst = max_abs_diff(&got, &want.data);
        let differing = got.iter().zip(&want.data).filter(|(a, b)| a != b).count();
        let max_ulp = got
            .iter()
            .zip(&want.data)
            .map(|(a, b)| ulp_distance(*a, *b))
            .max()
            .unwrap();
        eprintln!(
            "{}: max abs {worst:.3e} dB, {differing}/{} values differ, max {max_ulp} ulp",
            w["id"],
            got.len()
        );
        assert!(worst <= MEL_MAX_ABS_DB, "{}: {worst} dB", w["id"]);
        worst_all = worst_all.max(worst);
        checked += 1;
    }
    eprintln!("mel: {checked} windows, max abs {worst_all:.3e} dB");
    assert_eq!(
        checked, 12,
        "11 stored sample files + the head-crop window built from pieces"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 3. Audio embeddings
// ---------------------------------------------------------------------------------------------------------------

/// Prints the stage summary and returns the minimum cosine vs PyTorch and vs onnxruntime-python.
fn report(g: &Golden, model: &str, stage: &str, rows: &[(usize, Vec<f32>)]) -> (f64, f64) {
    let torch = audio_cosines(g, model, "audio_embeds", rows);
    let onnx = audio_cosines(g, model, "audio_embeds_onnx", rows);
    let (wt, ct) = min_with_label(&torch);
    let (wo, co) = min_with_label(&onnx);
    let mean = torch.iter().map(|x| x.1).sum::<f64>() / torch.len() as f64;
    eprintln!(
        "{model} {stage}: {} windows; 1-cos vs PyTorch max {:.2e} ({wt}) mean {:.2e}; \
         vs onnxruntime-python max {:.2e} ({wo})",
        torch.len(),
        1.0 - ct,
        1.0 - mean,
        1.0 - co
    );
    (ct, co)
}

fn audio_parity(model: &str) {
    let g = golden();
    let Some(dir) = g.model_dir(model) else {
        return;
    };
    let _lock = heavy_lock();
    let files = ModelFiles::in_dir(&dir);
    files.check_preprocessor().unwrap();
    let mut enc = AudioEncoder::load(&files.audio, DevicePreference::Cpu).unwrap();
    eprintln!("{model}: audio encoder on {}", enc.device());

    // (a) the golden mels straight into the graph.
    let rows = embed_golden_mels(&g, &mut enc);
    assert_eq!(rows.len(), 12);
    let (ct, co) = report(&g, model, "from golden mels", &rows);
    assert!(ct >= COS_SAME_INPUT && co >= COS_SAME_INPUT, "{ct} {co}");

    // (b) the stored samples through Rust fit + mel + graph (batches of 4).
    let mut idx = Vec::new();
    let mut wins = Vec::new();
    for w in g.windows() {
        if let Some(s) = g.window_samples(w) {
            idx.push(w["index"].as_u64().unwrap() as usize);
            wins.push(s);
        }
    }
    let rows: Vec<(usize, Vec<f32>)> = idx
        .into_iter()
        .zip(embed_windows(&mut enc, &wins, 4))
        .collect();
    assert_eq!(rows.len(), 12);
    let (ct, co) = report(&g, model, "from stored samples", &rows);
    assert!(ct >= COS_SAME_INPUT && co >= COS_SAME_INPUT, "{ct} {co}");

    // (c) end to end from the fixture files, all 22 golden windows, batches of 8.
    let wins = end_to_end_windows(&g);
    let rows: Vec<(usize, Vec<f32>)> = embed_windows(&mut enc, &wins, 8)
        .into_iter()
        .enumerate()
        .collect();
    assert_eq!(rows.len(), g.windows().len());
    for (id, c) in audio_cosines(&g, model, "audio_embeds", &rows) {
        eprintln!("  e2e {id}: 1-cos {:.2e}", 1.0 - c);
    }
    let (ct, co) = report(&g, model, "end to end (decode)", &rows);
    assert!(ct >= COS_END_TO_END && co >= COS_END_TO_END, "{ct} {co}");
}

#[test]
fn audio_embeddings_clap_htsat_unfused() {
    audio_parity("clap-htsat-unfused");
}

#[test]
fn audio_embeddings_larger_clap_general() {
    audio_parity("larger_clap_general");
}

#[test]
fn audio_batch_rows_equal_single_rows() {
    let g = golden();
    let Some(dir) = g.model_dir("clap-htsat-unfused") else {
        return;
    };
    let _lock = heavy_lock();
    let mut enc =
        AudioEncoder::load(&ModelFiles::in_dir(&dir).audio, DevicePreference::Cpu).unwrap();
    let mels: Vec<Vec<f32>> = g
        .windows()
        .iter()
        .filter_map(|w| g.window_mel(w).map(|m| m.data))
        .take(4)
        .collect();
    let flat: Vec<f32> = mels.iter().flatten().copied().collect();
    let batch = enc.embed_features(&flat).unwrap();
    assert_eq!(batch.len(), 4);
    let mut worst = 1.0f64;
    for (i, m) in mels.iter().enumerate() {
        let single = enc.embed_features(m).unwrap();
        let c = cosine(single.row(0), batch.row(i));
        worst = worst.min(c);
        assert!(c >= COS_SAME_INPUT, "row {i}: {c}");
        let n: f64 = batch.row(i).iter().map(|v| f64::from(*v).powi(2)).sum();
        assert!((n.sqrt() - 1.0).abs() < 1e-6, "rows are L2-normalised");
    }
    eprintln!("batch 4 vs batch 1: 1-cos max {:.2e}", 1.0 - worst);
    assert!(matches!(
        enc.embed_features(&flat[..FEATURE_LEN - 1]),
        Err(ModelError::InvalidInput(_))
    ));
}

// ---------------------------------------------------------------------------------------------------------------
// 4. Text
// ---------------------------------------------------------------------------------------------------------------

/// The committed fixture `fixtures/tokenizer/tokenizer.json` (always, so token ids are checked in CI), plus every
/// tokenizer.json of the models dir when it is present: both shipped files and, if downloaded, laion's original
/// (formatting differs only). An incomplete models dir fails ([`check_models_complete`]); no models is not a skip
/// here because the fixture still runs.
fn tokenizer_files(g: &Golden) -> Vec<std::path::PathBuf> {
    let fixture = tokenizer_fixture();
    let base = models_dir();
    if !has_content(&base) {
        assert!(
            !require_models(),
            "{REQUIRE_MODELS_ENV}=1 but no models at {}",
            base.display()
        );
        eprintln!(
            "no models at {}: token ids checked with the fixture only",
            base.display()
        );
        return vec![fixture];
    }
    check_models_complete(g, &base);
    let mut files = vec![fixture.clone()];
    for name in g.model_names() {
        let p = base.join(g.onnx_dir(&name)).join("tokenizer.json");
        // Both shipped models use Xenova's file byte for byte; the fixture is that file.
        assert_eq!(
            std::fs::read(&p).unwrap(),
            std::fs::read(&fixture).unwrap(),
            "{} differs from the fixture",
            p.display()
        );
        files.push(p);
    }
    let laion = base.join(LAION_TOKENIZER_DIR).join("tokenizer.json");
    if laion.is_file() {
        files.push(laion);
    }
    files
}

#[test]
fn token_ids_match_golden_exactly() {
    let g = golden();
    for path in tokenizer_files(&g) {
        let tok = TextTokenizer::from_file(&path).unwrap();
        for t in g.texts() {
            let text = t["text"].as_str().unwrap();
            let want: Vec<i64> = t["input_ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap())
                .collect();
            assert_eq!(
                tok.encode(text).unwrap(),
                want,
                "{} : {text:?}",
                path.display()
            );
            if t["kind"] == "templated" {
                let q = t["query"].as_str().unwrap();
                assert_eq!(apply_template(DEFAULT_QUERY_TEMPLATE, q), text);
            }
        }
        eprintln!("{}: {} texts exact", path.display(), g.texts().len());
    }
}

#[test]
fn over_long_text_is_rejected_not_truncated() {
    for path in tokenizer_files(&golden()) {
        let tok = TextTokenizer::from_file(&path).unwrap();
        // " a" is one token: "a" + 509 x " a" + <s> + </s> = 512 (accepted); one more -> 513 (rejected).
        let ok = "a".to_string() + &" a".repeat(509);
        assert_eq!(tok.encode(&ok).unwrap().len(), MAX_TEXT_TOKENS);
        let too_long = ok.clone() + " a";
        assert!(matches!(
            tok.encode(&too_long),
            Err(ModelError::TextTooLong {
                len: 513,
                limit: 512,
                unit: TextUnit::Tokens
            })
        ));
        // Over 2,000 characters is refused before tokenising: a pasted megabyte is never tokenised.
        assert!(matches!(
            tok.encode(&"calm piano ".repeat(100_000)),
            Err(ModelError::TextTooLong {
                len: 2_001,
                limit: MAX_TEXT_CHARS,
                unit: TextUnit::Chars
            })
        ));
    }
}

#[test]
fn token_ids_are_checked_against_the_vocabulary() {
    for path in tokenizer_files(&golden()) {
        let tok = TextTokenizer::from_file(&path).unwrap();
        assert_eq!(tok.vocab_size(), 50_265, "{}", path.display());
        assert!(tok.check_ids(&[0, 50_264, 2]).is_ok());
        for id in [50_265, -1, i64::MAX] {
            assert!(
                matches!(
                    tok.check_ids(&[0, id, 2]),
                    Err(ModelError::TokenOutOfRange { id: got, vocab_size: 50_265 }) if got == id
                ),
                "{id}"
            );
        }
    }
}

fn text_parity(model: &str) {
    let g = golden();
    let Some(dir) = g.model_dir(model) else {
        return;
    };
    let _lock = heavy_lock();
    let files = ModelFiles::in_dir(&dir);
    let mut enc = TextEncoder::load(&files.text, &files.tokenizer, DevicePreference::Cpu).unwrap();
    let texts: Vec<&str> = g
        .texts()
        .iter()
        .map(|t| t["text"].as_str().unwrap())
        .collect();
    // One call with all 20 texts of mixed lengths: grouped by length, never padded.
    let batched = enc.embed(&texts).unwrap();
    assert_eq!(batched.len(), texts.len());
    let torch = g.embeds(model, "text_embeds");
    let onnx = g.embeds(model, "text_embeds_onnx");
    let mut worst = (String::new(), 1.0f64, 1.0f64);
    for (i, t) in texts.iter().enumerate() {
        let single = enc.embed(&[t]).unwrap();
        let cb = cosine(single.row(0), batched.row(i));
        assert!(cb >= COS_SAME_INPUT, "{t:?}: batch vs single {cb}");
        let ct = cosine(batched.row(i), torch.row(i));
        let co = cosine(batched.row(i), onnx.row(i));
        if ct < worst.1 {
            worst = (t.to_string(), ct, co);
        }
        assert!(
            ct >= COS_SAME_INPUT && co >= COS_SAME_INPUT,
            "{t:?}: {ct} {co}"
        );
    }
    eprintln!(
        "{model} text: {} texts; 1-cos vs PyTorch max {:.2e} (vs onnxruntime-python {:.2e}) for {:?}",
        texts.len(),
        1.0 - worst.1,
        1.0 - worst.2,
        worst.0
    );

    // Why padding is off: the same ids padded by hand with five <pad> give a visibly different vector.
    let a = enc.tokenizer().encode(texts[0]).unwrap();
    let mut padded = a.clone();
    padded.resize(a.len() + 5, 1);
    let c = cosine(
        enc.embed_ids(&[a]).unwrap().row(0),
        enc.embed_ids(&[padded]).unwrap().row(0),
    );
    eprintln!("{model}: cos(unpadded, padded with 5 <pad>) = {c:.6}");
    assert!(
        c < 0.9999,
        "padding should visibly change the embedding: {c}"
    );

    // 512 ids run on the graph; 513 are refused before onnxruntime would fail on the position embeddings.
    let max: Vec<i64> = std::iter::once(0)
        .chain(std::iter::repeat_n(10, MAX_TEXT_TOKENS - 2))
        .chain(std::iter::once(2))
        .collect();
    let e: Embeddings = enc.embed_ids(&[max]).unwrap();
    assert_eq!(e.len(), 1);
    assert!(matches!(
        enc.embed_ids(&[vec![10i64; MAX_TEXT_TOKENS + 1]]),
        Err(ModelError::InvalidInput(_))
    ));
    // An id past the embedding table is refused before the graph runs (on DirectML it would look like a device
    // failure), and the encoder keeps working.
    assert!(matches!(
        enc.embed_ids(&[vec![0, 10, 2], vec![0, 50_265, 2]]),
        Err(ModelError::TokenOutOfRange {
            id: 50_265,
            vocab_size: 50_265
        })
    ));
    assert_eq!(enc.embed_ids(&[vec![0, 10, 2]]).unwrap().len(), 1);
}

#[test]
fn text_embeddings_clap_htsat_unfused() {
    text_parity("clap-htsat-unfused");
}

#[test]
fn text_embeddings_larger_clap_general() {
    text_parity("larger_clap_general");
}

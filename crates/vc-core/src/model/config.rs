//! `preprocessor_config.json` check. The mel extractor implements one fixed configuration (`tools/FEATURES.md`);
//! a model whose config asks for anything else is refused instead of being fed silently wrong features.

use serde_json::Value;

use super::error::ModelError;
use super::fit::MODEL_INPUT_SAMPLES;
use super::mel::{F_MAX, F_MIN, HOP, N_FFT, N_MELS, SAMPLE_RATE};

/// Checks a `preprocessor_config.json` against the implemented feature extractor.
///
/// Required: `sampling_rate 48000`, `feature_size 64`, `fft_window_size 1024`, `hop_length 480`,
/// `frequency_min 50`, `frequency_max 14000`, `top_db null`, `padding "repeatpad"`, `padding_value 0`, and a 10 s
/// input (`nb_max_samples 480000` or `max_length_s 10`). `truncation` must be `rand_trunc` (replaced by the
/// deterministic head crop, `fit.rs`) — `fusion` is a different input format.
pub fn check_preprocessor_config(json: &str) -> Result<(), ModelError> {
    let v: Value = serde_json::from_str(json)
        .map_err(|e| ModelError::Config(format!("not valid JSON: {e}")))?;
    let num = |key: &str, want: f64| -> Result<(), ModelError> {
        match v.get(key).and_then(Value::as_f64) {
            Some(got) if got == want => Ok(()),
            got => Err(ModelError::Config(format!(
                "{key} is {got:?}, the extractor implements {want}"
            ))),
        }
    };
    let text = |key: &str, want: &str| -> Result<(), ModelError> {
        match v.get(key).and_then(Value::as_str) {
            Some(got) if got == want => Ok(()),
            got => Err(ModelError::Config(format!(
                "{key} is {got:?}, the extractor implements {want:?}"
            ))),
        }
    };
    if let Some(fe) = v.get("feature_extractor_type").and_then(Value::as_str)
        && fe != "ClapFeatureExtractor"
    {
        return Err(ModelError::Config(format!(
            "feature_extractor_type is {fe:?}, expected \"ClapFeatureExtractor\""
        )));
    }
    num("sampling_rate", f64::from(SAMPLE_RATE))?;
    num("feature_size", N_MELS as f64)?;
    num("fft_window_size", N_FFT as f64)?;
    num("hop_length", HOP as f64)?;
    num("frequency_min", F_MIN)?;
    num("frequency_max", F_MAX)?;
    num("padding_value", 0.0)?;
    text("padding", "repeatpad")?;
    text("truncation", "rand_trunc")?;
    match v.get("top_db") {
        None | Some(Value::Null) => {}
        Some(other) => {
            return Err(ModelError::Config(format!(
                "top_db is {other}, the extractor implements null"
            )));
        }
    }
    if v.get("nb_max_samples").is_some() {
        num("nb_max_samples", MODEL_INPUT_SAMPLES as f64)?;
    } else {
        num(
            "max_length_s",
            (MODEL_INPUT_SAMPLES / SAMPLE_RATE as usize) as f64,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file shipped by both candidate models (sha256 9739f582..., FEATURES.md).
    const SHIPPED: &str = r#"{
      "chunk_length_s": 10, "feature_extractor_type": "ClapFeatureExtractor", "feature_size": 64,
      "fft_window_size": 1024, "frequency_max": 14000, "frequency_min": 50, "hop_length": 480,
      "max_length_s": 10, "n_fft": 1024, "nb_frequency_bins": 513, "nb_max_frames": 1000,
      "nb_max_samples": 480000, "padding": "repeatpad", "padding_side": "right", "padding_value": 0.0,
      "processor_class": "ClapProcessor", "return_attention_mask": false, "sampling_rate": 48000,
      "top_db": null, "truncation": "rand_trunc"
    }"#;

    #[test]
    fn shipped_config_is_accepted() {
        check_preprocessor_config(SHIPPED).unwrap();
    }

    #[test]
    fn other_configs_are_refused() {
        for (from, to) in [
            (r#""frequency_min": 50"#, r#""frequency_min": 0"#),
            (r#""truncation": "rand_trunc""#, r#""truncation": "fusion""#),
            (r#""top_db": null"#, r#""top_db": 80"#),
            (r#""sampling_rate": 48000"#, r#""sampling_rate": 16000"#),
            (r#""nb_max_samples": 480000"#, r#""nb_max_samples": 160000"#),
            (r#""padding": "repeatpad""#, r#""padding": "repeat""#),
        ] {
            let bad = SHIPPED.replace(from, to);
            assert_ne!(bad, SHIPPED);
            assert!(
                matches!(check_preprocessor_config(&bad), Err(ModelError::Config(_))),
                "{to}"
            );
        }
        assert!(check_preprocessor_config("not json").is_err());
    }
}

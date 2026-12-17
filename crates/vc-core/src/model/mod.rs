//! CLAP model layer (VC-04): fit windows to the 10 s input, compute log-mel features in pure Rust, tokenise text,
//! run the two ONNX encoders with `ort` (DirectML -> CPU) and L2-normalise the embeddings.
//!
//! The spec is `tools/FEATURES.md`; the parity tests in `tests/model_parity.rs` check every stage against
//! `fixtures/golden/` (built by `tools/golden.py` with PyTorch/HF).
//!
//! Typical use:
//! * scan pipeline: [`MelExtractor::features`] on decode threads (it is `Send + Sync`), then batches of features
//!   through [`AudioEncoder::embed_features`] on the inference thread (or [`AudioEncoder::embed_windows`]);
//! * search: [`TextEncoder::embed`] on the query (raw by default, or templated) ([`DEFAULT_QUERY_TEMPLATE`], [`apply_template`]).
//!
//! A model directory holds `onnx/audio_model.onnx`, `onnx/text_model.onnx`, `tokenizer.json` and
//! `preprocessor_config.json` (the Xenova layout; our own exports use the same). See [`ModelFiles`].

mod config;
mod encoder;
mod error;
mod fit;
mod mel;
mod runtime;
mod text;

use std::path::{Path, PathBuf};

pub use config::check_preprocessor_config;
pub use encoder::{AudioEncoder, Embeddings, TextEncoder, cosine, l2_normalize};
pub use error::{ModelError, TextUnit};
pub use fit::{FitPath, MAX_WINDOW_SAMPLES, MODEL_INPUT_SAMPLES, fit_window};
pub use mel::{FEATURE_LEN, MelExtractor, N_FRAMES, N_MELS};
pub use runtime::{ActiveDevice, Device, DevicePreference, list_devices, onnxruntime_version};
pub use text::{MAX_TEXT_CHARS, MAX_TEXT_TOKENS, TextTokenizer};

/// The default caption template, used only when the opt-in "caption template" is on (the query is embedded as typed
/// by default; PLAN section 4, VC-11 decision).
pub const DEFAULT_QUERY_TEMPLATE: &str = "This is a piece of music that sounds like: {query}";

/// `template` with `{query}` replaced by `query`.
pub fn apply_template(template: &str, query: &str) -> String {
    template.replace("{query}", query)
}

/// The files of one model directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFiles {
    /// `onnx/audio_model.onnx`.
    pub audio: PathBuf,
    /// `onnx/text_model.onnx`.
    pub text: PathBuf,
    /// `tokenizer.json`.
    pub tokenizer: PathBuf,
    /// `preprocessor_config.json`.
    pub preprocessor: PathBuf,
}

impl ModelFiles {
    /// The standard layout under `dir`.
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            audio: dir.join("onnx").join("audio_model.onnx"),
            text: dir.join("onnx").join("text_model.onnx"),
            tokenizer: dir.join("tokenizer.json"),
            preprocessor: dir.join("preprocessor_config.json"),
        }
    }

    /// Files that do not exist.
    pub fn missing(&self) -> Vec<&Path> {
        [&self.audio, &self.text, &self.tokenizer, &self.preprocessor]
            .into_iter()
            .filter(|p| !p.is_file())
            .map(PathBuf::as_path)
            .collect()
    }

    /// Reads and checks `preprocessor_config.json` against the implemented extractor.
    pub fn check_preprocessor(&self) -> Result<(), ModelError> {
        if !self.preprocessor.is_file() {
            return Err(ModelError::Missing(self.preprocessor.clone()));
        }
        let json =
            std::fs::read_to_string(&self.preprocessor).map_err(|source| ModelError::Io {
                path: self.preprocessor.clone(),
                source,
            })?;
        check_preprocessor_config(&json)
    }
}

/// Both encoders of one model.
#[derive(Debug)]
pub struct ClapModel {
    /// Audio encoder (with its mel extractor).
    pub audio: AudioEncoder,
    /// Text encoder (with its tokenizer).
    pub text: TextEncoder,
}

impl ClapModel {
    /// Loads a model directory: checks that every file exists and that the preprocessor config is the implemented
    /// one, then opens both graphs on the preferred device.
    pub fn load(dir: &Path, pref: DevicePreference) -> Result<Self, ModelError> {
        let files = ModelFiles::in_dir(dir);
        if let Some(first) = files.missing().first() {
            return Err(ModelError::Missing(first.to_path_buf()));
        }
        files.check_preprocessor()?;
        Ok(Self {
            audio: AudioEncoder::load(&files.audio, pref)?,
            text: TextEncoder::load(&files.text, &files.tokenizer, pref)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_wraps_query() {
        assert_eq!(
            apply_template(DEFAULT_QUERY_TEMPLATE, "calm piano at night"),
            "This is a piece of music that sounds like: calm piano at night"
        );
    }

    #[test]
    fn missing_model_dir_is_a_typed_error() {
        let dir = Path::new("definitely/not/a/model/dir");
        let files = ModelFiles::in_dir(dir);
        assert_eq!(files.missing().len(), 4);
        assert!(matches!(
            ClapModel::load(dir, DevicePreference::Cpu),
            Err(ModelError::Missing(_))
        ));
        assert!(matches!(
            AudioEncoder::load(&files.audio, DevicePreference::Cpu),
            Err(ModelError::Missing(_))
        ));
    }
}

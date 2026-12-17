//! Typed errors for the model layer.

use std::path::PathBuf;

/// Why a model could not be loaded or an input could not be embedded.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    /// A required model file is not there (the Setup screen offers to download it).
    #[error("model file is missing: {}", .0.display())]
    Missing(PathBuf),
    /// Reading a model file failed.
    #[error("cannot read {}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// `preprocessor_config.json` asks for features this extractor does not implement.
    #[error("unsupported preprocessor config: {0}")]
    Config(String),
    /// The tokenizer file could not be loaded or failed on a text.
    #[error("tokenizer: {0}")]
    Tokenizer(String),
    /// A text is longer than the text encoder accepts: more than 2,000 characters (checked before tokenising) or
    /// more than 512 tokens including `<s>` and `</s>`.
    #[error("text is too long: {len} {unit} (the limit is {limit})")]
    TextTooLong {
        /// Length in `unit`s (characters are counted only up to the first one past the limit).
        len: usize,
        /// Largest accepted length in `unit`s.
        limit: usize,
        /// Which limit was hit.
        unit: TextUnit,
    },
    /// A token id is not in the tokenizer's vocabulary (it would index past the graph's embedding table).
    #[error("token id {id} is outside the vocabulary (0..{vocab_size})")]
    TokenOutOfRange {
        /// The offending id.
        id: i64,
        /// Vocabulary size including added tokens.
        vocab_size: usize,
    },
    /// A window has no samples (decode must turn empty audio into a decode error before this point).
    #[error("audio window is empty")]
    EmptyWindow,
    /// A window is longer than the 15 s whole-clip limit; windowing never produces one.
    #[error("audio window is too long: {len} samples (at most {max})")]
    WindowTooLong {
        /// Window length in samples.
        len: usize,
        /// Largest accepted length.
        max: usize,
    },
    /// The caller passed inconsistent input (for example a feature buffer of the wrong size).
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// ONNX Runtime failed (session creation or inference).
    #[error("onnx runtime: {0}")]
    Runtime(String),
    /// The ONNX graph does not have the expected inputs/outputs or returned an unexpected shape.
    #[error("unexpected model graph: {0}")]
    Graph(String),
}

/// The unit of a [`ModelError::TextTooLong`] limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextUnit {
    /// Unicode scalar values ([`super::MAX_TEXT_CHARS`]).
    Chars,
    /// Tokens including the special tokens ([`super::MAX_TEXT_TOKENS`]).
    Tokens,
}

impl std::fmt::Display for TextUnit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Chars => "characters",
            Self::Tokens => "tokens",
        })
    }
}

impl ModelError {
    pub(crate) fn runtime(e: impl std::fmt::Display) -> Self {
        Self::Runtime(e.to_string())
    }
}

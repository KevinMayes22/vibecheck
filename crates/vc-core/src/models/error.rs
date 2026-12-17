//! Typed errors for the model manifest, downloader and importer.

use std::path::PathBuf;

/// Why a model operation failed.
#[derive(Debug, thiserror::Error)]
pub enum ModelsError {
    /// The manifest JSON is malformed or breaks a rule (see `Manifest::parse`).
    #[error("invalid model manifest: {0}")]
    InvalidManifest(String),
    /// No model with this id in the manifest.
    #[error("unknown model {0:?}")]
    UnknownModel(String),
    /// Another download, verification or import of this model is running.
    #[error("another operation on model {model_id:?} is already running")]
    Busy {
        /// The model.
        model_id: String,
    },
    /// The caller cancelled; partial downloads are kept so the next call resumes.
    #[error("cancelled")]
    Cancelled,
    /// Hugging Face answered 401/403 on the first hop: the model needs accepted terms or a token.
    #[error(
        "{model_id} requires accepting its terms on Hugging Face (or a token): {model_page_url}"
    )]
    NeedsTermsOrToken {
        /// The model.
        model_id: String,
        /// Page the user opens to accept the terms.
        model_page_url: String,
        /// Whether a token was sent (and rejected), as opposed to none being configured.
        token_sent: bool,
    },
    /// The server answered with an unexpected status.
    #[error("server answered HTTP {status} for {url}")]
    Http {
        /// Status code.
        status: u16,
        /// URL without query or fragment.
        url: String,
    },
    /// Connecting or reading the body failed (retried). The message never contains a URL query.
    #[error("network error: {0}")]
    Network(String),
    /// The URL or a redirect broke the download policy (non-https, redirect loop, unusable redirect target). Not
    /// retried: asking again would get the same answer.
    #[error("refused: {0}")]
    Refused(String),
    /// The file is not the size the manifest pins.
    #[error("{path}: expected {expected} bytes, got {actual}")]
    SizeMismatch {
        /// Manifest path of the file.
        path: String,
        /// Pinned size.
        expected: u64,
        /// Observed size.
        actual: u64,
    },
    /// The file's SHA-256 is not the pinned one.
    #[error("{path}: SHA-256 mismatch (expected {expected}, got {actual})")]
    HashMismatch {
        /// Manifest path of the file.
        path: String,
        /// Pinned digest.
        expected: String,
        /// Observed digest.
        actual: String,
    },
    /// A local file operation failed.
    #[error("cannot access {}: {source}", path.display())]
    Io {
        /// The file or directory.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The credential store failed or the token is not acceptable.
    #[error("token: {0}")]
    Token(String),
}

impl ModelsError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

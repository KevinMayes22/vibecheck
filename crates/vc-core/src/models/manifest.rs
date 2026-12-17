//! The pinned model manifest: per model a revision and, per file, URL, SHA-256, size and role.
//!
//! The manifest is compiled in (`manifest.json`). The source of a model is just its URLs: a Hugging Face `resolve/<sha>/`
//! URL and a GitHub Releases asset URL are equally valid, so adding a model that VC-11 picks is a config change.
//! The paths of a model's files are fixed by [`crate::model::ModelFiles::in_dir`]; [`Manifest::parse`] rejects any
//! manifest whose files do not produce exactly that layout, so a fully downloaded model always loads.

use std::path::Path;

use reqwest::Url;
use serde::{Deserialize, Serialize};

use super::error::ModelsError;
use crate::model::ModelFiles;

/// The manifest shipped inside the binary.
pub const COMPILED_MANIFEST_JSON: &str = include_str!("manifest.json");

const SCHEMA: u32 = 1;

/// What a file is for. Each model has exactly one file per role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileRole {
    /// `onnx/audio_model.onnx`.
    AudioEncoder,
    /// `onnx/text_model.onnx`.
    TextEncoder,
    /// `tokenizer.json`.
    Tokenizer,
    /// `preprocessor_config.json`.
    PreprocessorConfig,
}

impl FileRole {
    const ALL: [FileRole; 4] = [
        FileRole::AudioEncoder,
        FileRole::TextEncoder,
        FileRole::Tokenizer,
        FileRole::PreprocessorConfig,
    ];

    /// The path (forward slashes, relative to the model directory) this role must have.
    fn layout_path(self) -> String {
        let files = ModelFiles::in_dir(Path::new(""));
        let path = match self {
            FileRole::AudioEncoder => files.audio,
            FileRole::TextEncoder => files.text,
            FileRole::Tokenizer => files.tokenizer,
            FileRole::PreprocessorConfig => files.preprocessor,
        };
        path.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/")
    }
}

/// One downloadable file of a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSpec {
    /// What the file is.
    pub role: FileRole,
    /// Path relative to the model directory, forward slashes (e.g. `onnx/audio_model.onnx`).
    pub path: String,
    /// Where to download it from (pinned revision, https).
    pub url: String,
    /// Lower-case hex SHA-256 of the file.
    pub sha256: String,
    /// Size in bytes.
    pub size: u64,
}

/// One model: a pinned revision and its four files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSpec {
    /// Stable id (also the embeddings' model id and the default directory name): lower-case letters, digits, `.`, `_`, `-`.
    pub id: String,
    /// Name shown in the UI.
    pub display_name: String,
    /// Pinned revision (commit SHA or release tag), informational and part of the update check.
    pub revision: String,
    /// Directory under the models root; defaults to `id`. A new revision of a model gets a new `dir` (VC-21 swaps).
    ///
    /// **Updating a model (VC-21):** a new revision is a *new entry* with a new `id` (the embeddings' model id) and
    /// `dir`, made the `default_model`; keep the previous entry for at least one release, so a library still searched
    /// with it keeps working while it is re-indexed. Changing the revision of an existing id in place cannot be
    /// re-indexed (the vectors would carry the same id) and is only logged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// Page where terms are accepted; required when any file is on huggingface.co.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_page_url: Option<String>,
    /// The four files.
    pub files: Vec<FileSpec>,
}

impl ModelSpec {
    /// Directory name under the models root.
    pub fn dir_name(&self) -> &str {
        self.dir.as_deref().unwrap_or(&self.id)
    }

    /// The file with this role (validation guarantees there is one).
    pub fn file(&self, role: FileRole) -> Option<&FileSpec> {
        self.files.iter().find(|f| f.role == role)
    }

    /// Sum of the file sizes.
    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The id and revision the library records for this model.
    pub fn model_ref(&self) -> crate::store::ModelRef {
        crate::store::ModelRef::new(&self.id, &self.revision)
    }
}

/// The set of models this build knows how to fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Format version (currently 1).
    pub schema: u32,
    /// The model the app uses unless the owner picks another (VC-11 decides).
    pub default_model: String,
    /// All known models.
    pub models: Vec<ModelSpec>,
}

impl Manifest {
    /// The compiled-in manifest.
    pub fn compiled() -> Result<Self, ModelsError> {
        Self::parse(COMPILED_MANIFEST_JSON)
    }

    /// Parses and validates a manifest (https URLs only).
    pub fn parse(json: &str) -> Result<Self, ModelsError> {
        Self::parse_with(json, false)
    }

    /// As [`Manifest::parse`]; `allow_http` also accepts plain-http URLs (tests against a local server).
    pub(crate) fn parse_with(json: &str, allow_http: bool) -> Result<Self, ModelsError> {
        let manifest: Manifest =
            serde_json::from_str(json).map_err(|e| ModelsError::InvalidManifest(e.to_string()))?;
        manifest.validate(allow_http)?;
        Ok(manifest)
    }

    /// The model with this id.
    pub fn model(&self, id: &str) -> Result<&ModelSpec, ModelsError> {
        self.models
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| ModelsError::UnknownModel(id.to_owned()))
    }

    /// The default model.
    pub fn default_spec(&self) -> Result<&ModelSpec, ModelsError> {
        self.model(&self.default_model)
    }

    fn validate(&self, allow_http: bool) -> Result<(), ModelsError> {
        let bad = |msg: String| Err(ModelsError::InvalidManifest(msg));
        if self.schema != SCHEMA {
            return bad(format!("unsupported schema {}", self.schema));
        }
        if self.models.is_empty() {
            return bad("no models".into());
        }
        self.model(&self.default_model)?;
        let mut seen_ids = Vec::new();
        let mut seen_dirs = Vec::new();
        for m in &self.models {
            if !is_simple_name(&m.id) {
                return bad(format!("model id {:?} is not a simple name", m.id));
            }
            if !is_simple_name(m.dir_name()) {
                return bad(format!(
                    "{}: dir {:?} is not a simple name",
                    m.id,
                    m.dir_name()
                ));
            }
            if seen_ids.contains(&m.id.as_str()) || seen_dirs.contains(&m.dir_name()) {
                return bad(format!("{}: duplicate id or dir", m.id));
            }
            seen_ids.push(m.id.as_str());
            seen_dirs.push(m.dir_name());
            if m.revision.trim().is_empty() {
                return bad(format!("{}: empty revision", m.id));
            }
            if m.files.len() != FileRole::ALL.len() {
                return bad(format!(
                    "{}: need exactly {} files",
                    m.id,
                    FileRole::ALL.len()
                ));
            }
            let mut any_hf = false;
            for role in FileRole::ALL {
                let mut of_role = m.files.iter().filter(|f| f.role == role);
                let (Some(f), None) = (of_role.next(), of_role.next()) else {
                    return bad(format!("{}: need exactly one {role:?} file", m.id));
                };
                if f.path != role.layout_path() {
                    return bad(format!(
                        "{}: {role:?} must be at {:?}, not {:?}",
                        m.id,
                        role.layout_path(),
                        f.path
                    ));
                }
                if f.size == 0 {
                    return bad(format!("{}: {} has size 0", m.id, f.path));
                }
                if !is_sha256_hex(&f.sha256) {
                    return bad(format!("{}: {} has a malformed sha256", m.id, f.path));
                }
                let url = Url::parse(&f.url)
                    .map_err(|e| ModelsError::InvalidManifest(format!("{}: {e}", f.path)))?;
                let scheme_ok = url.scheme() == "https" || (allow_http && url.scheme() == "http");
                if !scheme_ok || url.host_str().is_none() || !url.username().is_empty() {
                    return bad(format!("{}: {} needs a plain https URL", m.id, f.path));
                }
                any_hf |= url
                    .host_str()
                    .is_some_and(|h| h == "huggingface.co" || h.ends_with(".huggingface.co"));
            }
            // The page is opened in the user's browser: only the real Hugging Face site, over https.
            if let Some(page) = &m.model_page_url {
                let ok = Url::parse(page).is_ok_and(|u| {
                    u.scheme() == "https"
                        && u.host_str() == Some("huggingface.co")
                        && u.username().is_empty()
                        && u.password().is_none()
                });
                if !ok {
                    return bad(format!(
                        "{}: model_page_url must be an https://huggingface.co URL",
                        m.id
                    ));
                }
            }
            if any_hf && m.model_page_url.is_none() {
                return bad(format!(
                    "{}: huggingface.co files need model_page_url",
                    m.id
                ));
            }
        }
        Ok(())
    }
}

/// Names Windows refuses as a file or directory name, with or without an extension (`con`, `nul.txt`, `com1`...).
fn is_windows_reserved(s: &str) -> bool {
    let stem = s.split('.').next().unwrap_or(s);
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
        })
}

fn is_simple_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !is_windows_reserved(s)
        && s.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

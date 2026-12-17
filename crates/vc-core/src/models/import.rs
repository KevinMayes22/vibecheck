//! Offline fallback: import model files the user already has (a folder in the model layout, a flat folder, or single
//! files). Every file is hashed while it is copied into `<name>.import` (never the downloader's `<name>.part`), compared
//! with the manifest, and only then renamed into place, so a wrong or damaged file never lands in the models directory
//! and an import cannot destroy a resumable download.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::error::ModelsError;
use super::manifest::FileSpec;
use super::state::{CancelToken, Phase, Reporter, copy_hashed, file_path, import_path};

/// A file that was found but not accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRejection {
    /// Manifest path of the file it was supposed to be.
    pub file: String,
    /// Where it was found.
    pub source: PathBuf,
    /// Why it was refused.
    pub reason: String,
}

/// What an import did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    /// Manifest paths that were copied in and verified.
    pub imported: Vec<String>,
    /// Manifest paths that were already `Ready` (left alone).
    pub already_ready: Vec<String>,
    /// Candidates that failed the size or SHA-256 check.
    pub rejected: Vec<ImportRejection>,
    /// Manifest paths for which nothing usable was found (and that are not already ready).
    pub not_found: Vec<String>,
}

/// Candidate source files for `spec` among the user's `sources` (files or folders), in preference order: files by
/// the expected layout or name first, then single files of exactly the pinned size under any name (a browser may have
/// saved `audio_model (1).onnx`); the hash decides.
fn candidates(spec: &FileSpec, sources: &[PathBuf]) -> Vec<PathBuf> {
    let base = spec.path.rsplit('/').next().unwrap_or(&spec.path);
    let mut found = Vec::new();
    let mut by_size = Vec::new();
    for src in sources {
        if src.is_dir() {
            let layout = file_path(src, spec);
            let flat = src.join(base);
            for c in [layout, flat] {
                if c.is_file() && !found.contains(&c) {
                    found.push(c);
                }
            }
        } else if src.is_file()
            && src
                .file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(base))
            && !found.contains(src)
        {
            found.push(src.clone());
        } else if src.is_file()
            && fs::metadata(src).is_ok_and(|m| m.len() == spec.size)
            && !by_size.contains(src)
        {
            by_size.push(src.clone());
        }
    }
    for c in by_size {
        if !found.contains(&c) {
            found.push(c);
        }
    }
    found
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Tries every candidate for `f` until one verifies. `Ok(true)` when a file was imported.
pub(crate) fn import_file(
    f: &FileSpec,
    model_dir: &Path,
    sources: &[PathBuf],
    cancel: &CancelToken,
    report: &mut Reporter<'_>,
    result: &mut ImportReport,
) -> Result<Option<String>, ModelsError> {
    let dest = file_path(model_dir, f);
    let tmp = import_path(&dest);
    for cand in candidates(f, sources) {
        if same_file(&cand, &dest) {
            continue;
        }
        let len = fs::metadata(&cand)
            .map_err(|e| ModelsError::io(&cand, e))?
            .len();
        if len != f.size {
            result.rejected.push(ImportRejection {
                file: f.path.clone(),
                source: cand,
                reason: format!("expected {} bytes, found {len}", f.size),
            });
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| ModelsError::io(parent, e))?;
        }
        report.begin(&f.path, f.size, Phase::Importing, 0, true);
        let copied = copy_hashed(&cand, &tmp, cancel, |n| report.tick(n));
        let (digest, bytes) = match copied {
            Ok(v) => v,
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        };
        if digest != f.sha256 || bytes != f.size {
            let _ = fs::remove_file(&tmp);
            result.rejected.push(ImportRejection {
                file: f.path.clone(),
                source: cand,
                reason: "SHA-256 does not match this model".into(),
            });
            continue;
        }
        fs::rename(&tmp, &dest).map_err(|e| ModelsError::io(&dest, e))?;
        report.end_file();
        return Ok(Some(digest));
    }
    result.not_found.push(f.path.clone());
    Ok(None)
}

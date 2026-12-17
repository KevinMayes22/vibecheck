//! `settings.json` in `%APPDATA%\VibeCheck`: small user settings only (never the Hugging Face token, PLAN section 2).

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use specta::Type;
use vc_core::archive::DEFAULT_CACHE_LIMIT;
use vc_core::model::{DEFAULT_QUERY_TEMPLATE, DevicePreference};

/// Smallest extract-cache limit the settings accept (MiB).
pub const MIN_CACHE_MB: u32 = 256;
/// Largest extract-cache limit the settings accept (MiB, 1 TiB).
pub const MAX_CACHE_MB: u32 = 1 << 20;

/// Which execution provider to run the models on (PLAN section 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum DeviceSetting {
    /// DirectML, falling back to the CPU.
    #[default]
    Auto,
    /// DirectML only.
    DirectMl,
    /// CPU only.
    Cpu,
}

impl From<DeviceSetting> for DevicePreference {
    fn from(d: DeviceSetting) -> Self {
        match d {
            DeviceSetting::Auto => Self::Auto,
            DeviceSetting::DirectMl => Self::DirectMl,
            DeviceSetting::Cpu => Self::Cpu,
        }
    }
}

/// The user's settings. Unknown or missing fields in the file fall back to the defaults, so older and newer files
/// both load (see [`Stored`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Settings {
    /// Device override.
    pub device: DeviceSetting,
    /// Wrap the query in the caption template (PLAN section 4). Off by default: the query is embedded as typed.
    pub caption_template: bool,
    /// The caption template, with `{query}` where the query goes. Used only when `caption_template` is on; empty or
    /// without `{query}` falls back to [`DEFAULT_QUERY_TEMPLATE`] (see [`Settings::sanitized`]).
    pub query_template: String,
    /// Rescan roots on app start and when a root's volume reconnects (read by VC-13b / VC-20).
    pub auto_rescan: bool,
    /// Extract-cache size limit in MiB (default 10 GiB).
    pub extract_cache_limit_mb: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            device: DeviceSetting::Auto,
            caption_template: false,
            query_template: DEFAULT_QUERY_TEMPLATE.to_owned(),
            auto_rescan: true,
            extract_cache_limit_mb: u32::try_from(DEFAULT_CACHE_LIMIT >> 20).unwrap_or(10 * 1024),
        }
    }
}

/// The file's shape: every field optional, so a missing one takes its default. (Kept apart from [`Settings`] so the
/// generated TypeScript type has no separate input and output shape.)
#[derive(Deserialize)]
struct Stored {
    device: Option<DeviceSetting>,
    caption_template: Option<bool>,
    query_template: Option<String>,
    auto_rescan: Option<bool>,
    extract_cache_limit_mb: Option<u32>,
}

impl From<Stored> for Settings {
    fn from(s: Stored) -> Self {
        let d = Self::default();
        Self {
            device: s.device.unwrap_or(d.device),
            // The old `exact_query` field (true or false) is ignored: raw is the default now, and `false` only
            // meant "the default at the time", so no old file turns the template on.
            caption_template: s.caption_template.unwrap_or(d.caption_template),
            query_template: s.query_template.unwrap_or(d.query_template),
            auto_rescan: s.auto_rescan.unwrap_or(d.auto_rescan),
            extract_cache_limit_mb: s.extract_cache_limit_mb.unwrap_or(d.extract_cache_limit_mb),
        }
    }
}

impl Settings {
    /// Pulls out-of-range values back into range.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        if !self.query_template.contains("{query}") {
            self.query_template = DEFAULT_QUERY_TEMPLATE.to_owned();
        }
        self.extract_cache_limit_mb = self
            .extract_cache_limit_mb
            .clamp(MIN_CACHE_MB, MAX_CACHE_MB);
        self
    }

    /// The extract-cache limit in bytes.
    pub fn cache_limit_bytes(&self) -> u64 {
        u64::from(self.extract_cache_limit_mb) << 20
    }

    /// Reads the file. A missing file is the defaults; an unreadable or corrupt one is moved aside to
    /// `settings.json.bad` (so the next save does not destroy it) and the defaults are used.
    pub fn load(path: &Path) -> Self {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "cannot read settings; using defaults");
                return Self::default();
            }
        };
        match serde_json::from_str::<Stored>(&text) {
            Ok(s) => Self::from(s).sanitized(),
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "settings.json is corrupt; moved aside, using defaults");
                let _ = fs::rename(path, path.with_extension("json.bad"));
                Self::default()
            }
        }
    }

    /// Writes the file atomically (temp file, then rename).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_the_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            Settings::load(&tmp.path().join("settings.json")),
            Settings::default()
        );
    }

    #[test]
    fn round_trips_and_tolerates_missing_and_unknown_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("nested").join("settings.json");
        let s = Settings {
            device: DeviceSetting::Cpu,
            caption_template: true,
            query_template: "Music like {query}".to_owned(),
            auto_rescan: false,
            extract_cache_limit_mb: 2048,
        };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);

        fs::write(&path, r#"{"caption_template": true, "future_field": 1}"#).unwrap();
        let loaded = Settings::load(&path);
        assert!(loaded.caption_template);
        assert_eq!(loaded.query_template, DEFAULT_QUERY_TEMPLATE);
        assert_eq!(loaded.device, DeviceSetting::Auto);
        assert!(loaded.auto_rescan);
    }

    #[test]
    fn old_exact_query_files_migrate_to_the_raw_default() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        for old in [
            r#"{"exact_query": true}"#,
            r#"{"exact_query": false}"#,
            r#"{"exact_query": "x"}"#,
        ] {
            fs::write(&path, old).unwrap();
            let loaded = Settings::load(&path);
            assert!(!loaded.caption_template, "{old}");
            assert_eq!(loaded.query_template, DEFAULT_QUERY_TEMPLATE);
        }
    }

    #[test]
    fn a_template_without_the_query_slot_falls_back() {
        let s = Settings {
            query_template: "no slot".to_owned(),
            ..Settings::default()
        };
        assert_eq!(s.sanitized().query_template, DEFAULT_QUERY_TEMPLATE);
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        fs::write(&path, "{not json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        assert!(!path.exists());
        assert!(tmp.path().join("settings.json.bad").exists());
    }

    #[test]
    fn cache_limit_is_clamped() {
        let low = Settings {
            extract_cache_limit_mb: 0,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(low.extract_cache_limit_mb, MIN_CACHE_MB);
        let high = Settings {
            extract_cache_limit_mb: u32::MAX,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(high.extract_cache_limit_mb, MAX_CACHE_MB);
        assert_eq!(Settings::default().cache_limit_bytes(), DEFAULT_CACHE_LIMIT);
    }
}

//! VibeCheck engine library. No Tauri dependency; shared by the app and `vc-cli`.

pub mod archive;
pub mod audio;
pub mod eval;
pub mod model;
pub mod models;
pub mod reindex;
pub mod scan;
pub mod search;
pub mod store;
pub mod volumes;

/// Application display name.
pub const APP_NAME: &str = "VibeCheck";

/// Crate version, taken from Cargo metadata.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_not_empty() {
        assert!(!version().is_empty());
    }

    #[test]
    fn app_name_is_vibecheck() {
        assert_eq!(APP_NAME, "VibeCheck");
    }
}

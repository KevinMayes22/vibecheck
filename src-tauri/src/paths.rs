//! Where the app keeps its files (PLAN section 2, data locations).

#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

/// Every directory and file the shell reads or writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// `%LOCALAPPDATA%\VibeCheck`: database, models, logs, extract cache, spool.
    pub local: PathBuf,
    /// `%APPDATA%\VibeCheck`: `settings.json` only.
    pub roaming: PathBuf,
}

impl AppPaths {
    /// The real locations. `None` when the environment has no `LOCALAPPDATA` / `APPDATA`.
    pub fn from_env() -> Option<Self> {
        let local = std::env::var_os("LOCALAPPDATA")?;
        let roaming = std::env::var_os("APPDATA")?;
        Some(Self {
            local: PathBuf::from(local).join(vc_core::APP_NAME),
            roaming: PathBuf::from(roaming).join(vc_core::APP_NAME),
        })
    }

    /// Everything below `root` (tests).
    #[cfg(test)]
    pub fn under(root: &Path) -> Self {
        Self {
            local: root.join("local"),
            roaming: root.join("roaming"),
        }
    }

    /// `library.db`.
    pub fn database(&self) -> PathBuf {
        self.local.join("library.db")
    }

    /// `models\`.
    pub fn models(&self) -> PathBuf {
        self.local.join("models")
    }

    /// `logs\`.
    pub fn logs(&self) -> PathBuf {
        self.local.join("logs")
    }

    /// `extracted\`, the extract cache. Never a user-chosen folder (the cache wipes its `tmp` and evicts files).
    pub fn extracted(&self) -> PathBuf {
        self.local.join("extracted")
    }

    /// `dragout\`: stable copies of zip entries handed to a DAW by drag-out (the extract cache may evict its own).
    pub fn dragout(&self) -> PathBuf {
        self.local.join("dragout")
    }

    /// `spool\` (VC-13b's scans; created here so the folder exists).
    pub fn spool(&self) -> PathBuf {
        self.local.join("spool")
    }

    /// `settings.json`.
    pub fn settings(&self) -> PathBuf {
        self.roaming.join("settings.json")
    }

    /// Creates the directories the app writes into.
    pub fn create_all(&self) -> std::io::Result<()> {
        for dir in [
            &self.local,
            &self.roaming,
            &self.models(),
            &self.logs(),
            &self.extracted(),
            &self.spool(),
            &self.dragout(),
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_the_plan() {
        let paths = AppPaths {
            local: PathBuf::from("L"),
            roaming: PathBuf::from("R"),
        };
        assert_eq!(paths.database(), Path::new("L").join("library.db"));
        assert_eq!(paths.models(), Path::new("L").join("models"));
        assert_eq!(paths.logs(), Path::new("L").join("logs"));
        assert_eq!(paths.extracted(), Path::new("L").join("extracted"));
        assert_eq!(paths.spool(), Path::new("L").join("spool"));
        assert_eq!(paths.settings(), Path::new("R").join("settings.json"));
    }

    #[test]
    fn create_all_makes_every_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::under(tmp.path());
        paths.create_all().unwrap();
        for dir in [
            paths.models(),
            paths.logs(),
            paths.extracted(),
            paths.spool(),
            paths.roaming.clone(),
        ] {
            assert!(dir.is_dir(), "{}", dir.display());
        }
    }
}

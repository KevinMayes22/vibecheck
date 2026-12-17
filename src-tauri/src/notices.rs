//! Where the installer puts the third-party notices: next to the executable.

use std::path::PathBuf;

/// File name of the notices shipped in the install directory (see `scripts/release.ps1`).
const NOTICES_FILE: &str = "THIRD-PARTY-NOTICES.txt";

/// Path of the installed notices file, or why it is not there (a development build has none).
pub fn notices_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find the app folder: {e}"))?;
    let path = exe
        .parent()
        .map(|dir| dir.join(NOTICES_FILE))
        .ok_or_else(|| "cannot find the app folder".to_owned())?;
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!(
            "{NOTICES_FILE} is only present in installed builds ({} not found)",
            path.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn missing_notices_say_so() {
        // The test executable has no notices next to it.
        let err = super::notices_path().unwrap_err();
        assert!(err.contains("THIRD-PARTY-NOTICES.txt"));
    }
}

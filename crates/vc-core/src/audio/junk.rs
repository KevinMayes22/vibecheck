//! Supported-extension list and the junk filter shared by the scanner and the archive reader (VC-25).
//!
//! Junk is **ignored silently** everywhere (on disk and inside zips); it is never a scan error. Paths are taken as
//! `&str` and split on both `/` and `\` so zip entry names and Windows paths go through the same function.

use std::path::Path;

/// File extensions (lowercase, no dot) the decoder supports: WAV, MP3, FLAC, OGG/Vorbis, AIFF, AAC/ALAC in M4A.
pub const SUPPORTED_EXTENSIONS: &[&str] = &["wav", "mp3", "flac", "ogg", "aif", "aiff", "m4a"];

/// Returns the extension of the last path component (text after the last `.`), if any.
///
/// A leading-dot-only name such as `.DS_Store` has no extension.
pub fn extension_of(path: &str) -> Option<&str> {
    let name = file_name_of(path);
    let dot = name.rfind('.')?;
    if dot == 0 || dot + 1 == name.len() {
        return None;
    }
    Some(&name[dot + 1..])
}

/// Returns `true` if `ext` (with or without a leading dot, any case) is a supported audio extension.
pub fn is_supported_extension(ext: &str) -> bool {
    let ext = ext.trim_start_matches('.');
    SUPPORTED_EXTENSIONS
        .iter()
        .any(|s| s.eq_ignore_ascii_case(ext))
}

/// Returns `true` if the path's extension is a supported audio extension (junk is *not* considered here).
pub fn has_supported_extension(path: &str) -> bool {
    extension_of(path).is_some_and(is_supported_extension)
}

/// Returns `true` for macOS/Windows archive and filesystem litter: anything under a `__MACOSX` directory,
/// AppleDouble `._*` files, and `.DS_Store`.
///
/// This only answers "is it litter"; use [`should_index`] to also reject non-audio files.
pub fn is_junk_path(path: &str) -> bool {
    let mut parts = path.split(['/', '\\']).filter(|p| !p.is_empty()).peekable();
    while let Some(part) = parts.next() {
        let is_last = parts.peek().is_none();
        if part.eq_ignore_ascii_case("__MACOSX") {
            return true;
        }
        if is_last && (part.starts_with("._") || part.eq_ignore_ascii_case(".DS_Store")) {
            return true;
        }
    }
    false
}

/// The single question the scanner and archive reader ask: should this file/entry be decoded and indexed?
///
/// `true` only for a supported audio extension that is not junk. Everything else (PDF, PNG, MP4, `.uasset`,
/// AppleDouble `._x.wav`, ...) is skipped silently.
pub fn should_index(path: &str) -> bool {
    !is_junk_path(path) && has_supported_extension(path)
}

/// [`should_index`] for a filesystem path. Non-UTF-8 paths are compared lossily, which is safe for this filter.
pub fn should_index_path(path: &Path) -> bool {
    should_index(&path.to_string_lossy())
}

fn file_name_of(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|p| !p.is_empty())
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junk_is_detected() {
        for p in [
            "__MACOSX/Pack/._song.wav",
            "Pack/__MACOSX/song.wav",
            "pack\\__macosx\\song.wav",
            "Pack/._song.wav",
            "._song.wav",
            "Pack/.DS_Store",
            ".DS_Store",
            "E:\\Music\\Pack\\._Main.wav",
        ] {
            assert!(is_junk_path(p), "{p} should be junk");
            assert!(!should_index(p), "{p} should not be indexed");
        }
    }

    #[test]
    fn real_audio_is_not_junk() {
        for p in [
            "Pack/Song Main.wav",
            "Song.MP3",
            "a/b/c.flac",
            "x\\y.OGG",
            "t.aiff",
            "t.aif",
            "t.m4a",
            "Pack/Dot._inside.wav",
            "Pack/MACOSX/song.wav",
        ] {
            assert!(!is_junk_path(p), "{p} should not be junk");
            assert!(should_index(p), "{p} should be indexed");
        }
    }

    #[test]
    fn non_audio_is_skipped() {
        for p in [
            "readme.pdf",
            "cover.png",
            "video.mp4",
            "Game/Content/x.uasset",
            "setup.exe",
            "noextension",
            "Pack/",
            "",
            "trailingdot.",
            ".wav",
            "archive.zip",
        ] {
            assert!(!should_index(p), "{p} should not be indexed");
        }
    }

    #[test]
    fn extension_helpers() {
        assert_eq!(extension_of("a/b/c.Wav"), Some("Wav"));
        assert_eq!(extension_of(".DS_Store"), None);
        assert!(is_supported_extension("WAV"));
        assert!(is_supported_extension(".flac"));
        assert!(!is_supported_extension("mp4"));
        assert!(should_index_path(Path::new("C:\\lib\\x.flac")));
        assert!(!should_index_path(Path::new("C:\\lib\\._x.flac")));
    }
}

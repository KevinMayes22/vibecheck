//! Turning a zip entry's name into a safe Windows file name for the extract cache and "Extract to...".
//!
//! Only the last path component is ever used, so entry names with `..`, drive letters or absolute paths can never
//! escape the target directory.

/// Longest file name produced, in characters. NTFS allows 255, but DAWs limited to `MAX_PATH` (260) need room for
/// the cache directory (`%LOCALAPPDATA%\VibeCheck\extracted\audio\<size>-<crc>\`, ~75 characters for a typical
/// user name) and ` (N)` suffixes.
const MAX_NAME_CHARS: usize = 120;

/// A safe file name derived from the last component of `entry_path`: characters Windows forbids become `_`,
/// trailing dots/spaces are dropped, reserved device names (`CON`, `NUL`, `COM1`, ...) get a `_` prefix, and long
/// names are shortened keeping the extension. Never empty.
pub fn safe_file_name(entry_path: &str) -> String {
    let last = entry_path
        .rsplit(['/', '\\'])
        .find(|p| !p.trim().is_empty())
        .unwrap_or("");
    let mut name: String = last
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    name = name.trim_start().trim_end_matches(['.', ' ']).to_owned();
    if name.is_empty() || name == "." || name == ".." {
        return "audio".to_owned();
    }
    let name = shorten(&name);
    let stem = name.split('.').next().unwrap_or("").trim_end();
    if is_reserved(stem) {
        format!("_{name}")
    } else {
        name
    }
}

/// `name` with ` (n)` inserted before the extension (`a.wav` -> `a (2).wav`).
pub fn numbered(name: &str, n: u32) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{} ({n}){}", &name[..dot], &name[dot..]),
        _ => format!("{name} ({n})"),
    }
}

fn shorten(name: &str) -> String {
    if name.chars().count() <= MAX_NAME_CHARS {
        return name.to_owned();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 && name.len() - dot <= 16 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    let keep = MAX_NAME_CHARS.saturating_sub(ext.chars().count());
    let stem: String = stem.chars().take(keep).collect();
    format!("{}{ext}", stem.trim_end())
}

/// Windows device names: `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, and `COM`/`LPT` followed by a digit or a
/// superscript 1-3 (`COM¹`), any case.
fn is_reserved(stem: &str) -> bool {
    const NAMES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    if NAMES.iter().any(|n| n.eq_ignore_ascii_case(stem)) {
        return true;
    }
    let mut chars = stem.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    let device = prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT");
    let digit = chars
        .next()
        .is_some_and(|c| c.is_ascii_digit() || matches!(c, '\u{b9}' | '\u{b2}' | '\u{b3}'));
    device && digit && chars.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_normal_names() {
        assert_eq!(
            safe_file_name(
                "80s Music Pack Vol. 2/Neon Mall (RT 4.142)/80s Vol2 Neon Mall Main.wav"
            ),
            "80s Vol2 Neon Mall Main.wav"
        );
        assert_eq!(safe_file_name("Hit A.wav"), "Hit A.wav");
        assert_eq!(
            safe_file_name("Subtle Combo Indicator .wav"),
            "Subtle Combo Indicator .wav"
        );
    }

    #[test]
    fn neutralises_hostile_names() {
        assert_eq!(safe_file_name("../../evil.wav"), "evil.wav");
        assert_eq!(safe_file_name("C:\\Windows\\x.wav"), "x.wav");
        assert_eq!(safe_file_name("a/b:c?.wav"), "b_c_.wav");
        assert_eq!(safe_file_name("con.wav"), "_con.wav");
        assert_eq!(safe_file_name("COM1.wav"), "_COM1.wav");
        assert_eq!(safe_file_name("COMET.wav"), "COMET.wav");
        assert_eq!(safe_file_name("conin$.wav"), "_conin$.wav");
        assert_eq!(safe_file_name("CONOUT$.wav"), "_CONOUT$.wav");
        assert_eq!(safe_file_name("CONIN.wav"), "CONIN.wav");
        assert_eq!(safe_file_name("COM\u{b9}.wav"), "_COM\u{b9}.wav");
        assert_eq!(safe_file_name("lpt\u{b3}.wav"), "_lpt\u{b3}.wav");
        assert_eq!(safe_file_name("LPT\u{b4}.wav"), "LPT\u{b4}.wav");
        assert_eq!(safe_file_name("COM\u{b2}x.wav"), "COM\u{b2}x.wav");
        assert_eq!(safe_file_name("lpt0.wav"), "_lpt0.wav");
        assert_eq!(safe_file_name("name. . "), "name");
        assert_eq!(safe_file_name(""), "audio");
        assert_eq!(safe_file_name("dir/"), "dir");
        assert_eq!(safe_file_name(".."), "audio");
        assert_eq!(safe_file_name("tab\there.wav"), "tab_here.wav");
        assert_eq!(safe_file_name("aa\u{e9}1.wav"), "aa\u{e9}1.wav");
    }

    #[test]
    fn shortens_long_names_keeping_extension() {
        let long = format!("{}.wav", "x".repeat(400));
        let s = safe_file_name(&long);
        assert!(s.ends_with(".wav"));
        assert_eq!(s.chars().count(), MAX_NAME_CHARS);
    }

    #[test]
    fn numbering() {
        assert_eq!(numbered("a.wav", 2), "a (2).wav");
        assert_eq!(numbered("noext", 1), "noext (1)");
        assert_eq!(numbered(".hidden", 1), ".hidden (1)");
    }
}

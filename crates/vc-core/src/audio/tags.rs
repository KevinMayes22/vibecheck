//! Tag metadata (title, artist, album, BPM) via `lofty`. Reading tags never fails the file: any problem yields
//! empty [`Tags`].

use std::io::Cursor;
use std::panic::catch_unwind;

use lofty::file::{TaggedFile, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag};

/// Tag fields shown in the UI and used for text search.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    /// Track title.
    pub title: Option<String>,
    /// Artist.
    pub artist: Option<String>,
    /// Album.
    pub album: Option<String>,
    /// Tempo in BPM if tagged.
    pub bpm: Option<f32>,
}

impl Tags {
    /// `true` if no field is set.
    pub fn is_empty(&self) -> bool {
        self.title.is_none() && self.artist.is_none() && self.album.is_none() && self.bpm.is_none()
    }
}

/// Reads tags from an in-memory file. Format is detected from content. Never panics, never errors.
pub fn read_tags(bytes: &[u8]) -> Tags {
    catch_unwind(|| read_tags_inner(bytes)).unwrap_or_default()
}

fn read_tags_inner(bytes: &[u8]) -> Tags {
    let probe = match Probe::new(Cursor::new(bytes)).guess_file_type() {
        Ok(p) => p,
        Err(_) => return Tags::default(),
    };
    let file: TaggedFile = match probe.read() {
        Ok(f) => f,
        Err(_) => return Tags::default(),
    };
    // Merge: prefer the primary tag but fill gaps from any other tag in the file.
    let mut out = Tags::default();
    let primary = file.primary_tag();
    if let Some(p) = primary {
        merge(&mut out, p);
    }
    for tag in file.tags() {
        if !primary.is_some_and(|p| std::ptr::eq(p, tag)) {
            merge(&mut out, tag);
        }
    }
    out
}

fn merge(out: &mut Tags, tag: &Tag) {
    fill(&mut out.title, tag.title().map(|s| s.to_string()));
    fill(&mut out.artist, tag.artist().map(|s| s.to_string()));
    fill(&mut out.album, tag.album().map(|s| s.to_string()));
    if out.bpm.is_none() {
        out.bpm = [ItemKey::IntegerBpm, ItemKey::Bpm]
            .into_iter()
            .filter_map(|k| tag.get_string(k))
            .find_map(parse_bpm);
    }
}

fn fill(slot: &mut Option<String>, value: Option<String>) {
    if slot.is_none() {
        *slot = value
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
    }
}

fn parse_bpm(s: &str) -> Option<f32> {
    let v: f32 = s.trim().parse().ok()?;
    (v.is_finite() && v > 0.0 && v < 1000.0).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bpm_parsing() {
        assert_eq!(parse_bpm("120"), Some(120.0));
        assert_eq!(parse_bpm(" 97.5 "), Some(97.5));
        assert_eq!(parse_bpm("abc"), None);
        assert_eq!(parse_bpm("0"), None);
        assert_eq!(parse_bpm("-5"), None);
        assert_eq!(parse_bpm("NaN"), None);
    }

    #[test]
    fn garbage_gives_empty_tags() {
        assert!(read_tags(&[]).is_empty());
        assert!(read_tags(b"not an audio file at all").is_empty());
        assert!(read_tags(&[0xFF; 4096]).is_empty());
    }
}

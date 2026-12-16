//! Pure grouping rules from PLAN section 4: songs and versions, take groups, pack and kind. Used by the scanner
//! (VC-09) for files on disk and entries in zips alike; nothing here touches the filesystem.
//!
//! * **Song**: files in one folder whose names share a stem and differ only by a version suffix (`Main`,
//!   `Intensity N`, `Cut N`, `Version N`, case-insensitive), only when one of them is the `Main`. Only `Main` is
//!   embedded; the others are versions.
//! * **Take group**: of the files not in a song, those in one folder whose names differ only by a trailing take
//!   letter or number (`Sword Combo A`..`E`, `Whoosh 01`..`08`), at least two of them. Every take is embedded.
//! * **Single**: everything else.
//! * **Pack**: the parent of the song folder (or the file's folder if it is not in a song), falling back to the
//!   outer zip name; vendor timestamp suffixes (`-1705714678028`) are stripped.
//! * **Kind**: SFX if the pack name contains `SFX`, `Sound FX` or `VO` (as words, any case), else Music if the
//!   duration is at least 30 s, else SFX.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::store::{GroupType, TrackKind};

/// Minimum duration for the Music kind, seconds.
pub const MUSIC_MIN_SECS: f64 = 30.0;

/// A song version suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Version {
    /// `Main`: the embedded, searched file.
    Main,
    /// `Intensity N`: a less intense build of Main.
    Intensity(u32),
    /// `Cut N`: a loop/cut of Main (e.g. `Cut 30`, `Cut 60`).
    Cut(u32),
    /// `Version N`.
    Version(u32),
}

impl Version {
    /// Display label (`Main`, `Intensity 1`, `Cut 30`, `Version 2`).
    pub fn label(self) -> String {
        match self {
            Self::Main => "Main".to_owned(),
            Self::Intensity(n) => format!("Intensity {n}"),
            Self::Cut(n) => format!("Cut {n}"),
            Self::Version(n) => format!("Version {n}"),
        }
    }

    /// Sort key within a song: Main, then Intensity, Cut, Version, each by number.
    pub fn sort_key(self) -> i64 {
        match self {
            Self::Main => 0,
            Self::Intensity(n) => 1_000_000 + i64::from(n),
            Self::Cut(n) => 2_000_000 + i64::from(n),
            Self::Version(n) => 3_000_000 + i64::from(n),
        }
    }
}

/// The role of a file in its group.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Role {
    /// A song's Main (embedded).
    Main,
    /// A song's non-Main version (not embedded).
    Version(Version),
    /// One take of a take group (embedded).
    Take,
    /// A file on its own (embedded).
    Single,
}

/// One file of a [`FileGroup`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupedFile {
    /// Index into the caller's input slice.
    pub index: usize,
    /// Role in the group.
    pub role: Role,
    /// Display label: `Main`, `Intensity 1`, `Cut 30`, take `A` / `01`, or the file stem for a single.
    pub label: String,
    /// Sort key within the group (0, 1, 2, ... in display order).
    pub sort: i64,
}

impl GroupedFile {
    /// Whether this file is decoded and embedded (everything except non-Main song versions).
    pub fn embedded(&self) -> bool {
        !matches!(self.role, Role::Version(_))
    }
}

/// A song, take group or single, referring to the caller's files by index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileGroup {
    /// Song, takes or single.
    pub group_type: GroupType,
    /// Song stem / take stem / file stem (falls back to the folder name for an empty stem such as `Main.wav`).
    pub name: String,
    /// Members in display order; a song's Main is first.
    pub members: Vec<GroupedFile>,
}

impl FileGroup {
    /// The member whose duration and pack decide the kind: a song's Main, otherwise the first member.
    pub fn lead(&self) -> &GroupedFile {
        // Every group has at least one member by construction.
        &self.members[0]
    }
}

/// Splits a file name (no folders) into stem and extension: `X Main.wav` -> (`X Main`, `wav`).
fn split_ext(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    }
}

/// Last component of a `/`- or `\`-separated path.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|p| !p.is_empty())
        .unwrap_or("")
}

/// Folder part of a path (everything before the last separator), `""` at the top.
fn folder_of(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    match trimmed.rfind(['/', '\\']) {
        Some(i) => &trimmed[..i],
        None => "",
    }
}

fn is_sep(c: char) -> bool {
    c.is_whitespace() || matches!(c, '_' | '-')
}

/// Parses a song version suffix from a file stem (no extension): `80s Vol2 Neon Mall Intensity 1` ->
/// (`80s Vol2 Neon Mall`, `Intensity(1)`). The stem may be empty (`Main`).
pub fn parse_version(stem: &str) -> Option<(&str, Version)> {
    let s = stem.trim_end();
    let words: Vec<(usize, &str)> = word_spans(s);
    let (last_start, last) = *words.last()?;
    if last.eq_ignore_ascii_case("main") {
        return Some((s[..last_start].trim_end_matches(is_sep), Version::Main));
    }
    if words.len() < 2 || !last.bytes().all(|b| b.is_ascii_digit()) || last.len() > 6 {
        return None;
    }
    let n: u32 = last.parse().ok()?;
    let (word_start, word) = words[words.len() - 2];
    let version = if word.eq_ignore_ascii_case("intensity") {
        Version::Intensity(n)
    } else if word.eq_ignore_ascii_case("cut") {
        Version::Cut(n)
    } else if word.eq_ignore_ascii_case("version") {
        Version::Version(n)
    } else {
        return None;
    };
    Some((s[..word_start].trim_end_matches(is_sep), version))
}

/// Words of `s` split on separators, with their byte offsets.
fn word_spans(s: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in s.char_indices() {
        if is_sep(c) {
            if let Some(st) = start.take() {
                out.push((st, &s[st..i]));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(st) = start {
        out.push((st, &s[st..]));
    }
    out
}

/// A trailing take marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Take {
    /// `A`..`Z` (stored upper-case).
    Letter(u8),
    /// `1`, `01`, `002`, ... (value; the label keeps the original digits).
    Number(u32),
}

/// Parses a trailing take letter or number from a file stem (no extension): `Sword Combo A` -> (`Sword Combo`, `A`),
/// `Whoosh 01` -> (`Whoosh`, `01`), `Loop#2` -> (`Loop`, `2`). The marker must follow a space, `_`, `-` or `#` and be a
/// single ASCII letter or 1-4 digits; the remaining stem must not be empty.
pub fn parse_take(stem: &str) -> Option<(&str, Take, &str)> {
    let s = stem.trim_end();
    let sep = s.rfind(|c: char| is_sep(c) || c == '#')?;
    let marker = &s[sep + 1..];
    let base = s[..sep].trim_end_matches(|c: char| is_sep(c) || c == '#');
    if base.is_empty() || marker.is_empty() {
        return None;
    }
    let bytes = marker.as_bytes();
    let take = if bytes.len() == 1 && bytes[0].is_ascii_alphabetic() {
        Take::Letter(bytes[0].to_ascii_uppercase())
    } else if bytes.len() <= 4 && bytes.iter().all(u8::is_ascii_digit) {
        Take::Number(marker.parse().ok()?)
    } else {
        return None;
    };
    Some((base, take, marker))
}

/// Groups the files of **one folder** (names, extensions included; folders are ignored if present) into songs, take
/// groups and singles. Output order is deterministic: by the smallest input index of each group.
pub fn group_folder(names: &[&str]) -> Vec<FileGroup> {
    group_folder_named(names, "")
}

/// Takes of one base: marker -> (first input index, label as written).
type TakeMembers = BTreeMap<Take, (usize, String)>;

fn group_folder_named(names: &[&str], folder_name: &str) -> Vec<FileGroup> {
    let stems: Vec<&str> = names.iter().map(|n| split_ext(file_name(n))).collect();
    let mut used: HashSet<usize> = HashSet::new();
    let mut groups: Vec<(usize, FileGroup)> = Vec::new();
    let fallback = |stem: &str| -> String {
        let stem = stem.trim();
        if stem.is_empty() {
            folder_name.trim().to_owned()
        } else {
            stem.to_owned()
        }
    };

    // Songs: stem -> version -> first index with that version.
    let mut songs: BTreeMap<String, (String, BTreeMap<Version, usize>)> = BTreeMap::new();
    for (i, stem) in stems.iter().enumerate() {
        if let Some((base, version)) = parse_version(stem) {
            let entry = songs
                .entry(base.to_lowercase())
                .or_insert_with(|| (base.to_owned(), BTreeMap::new()));
            entry.1.entry(version).or_insert(i);
        }
    }
    for (base, versions) in songs.into_values() {
        let Some(&main) = versions.get(&Version::Main) else {
            continue;
        };
        let mut members = Vec::with_capacity(versions.len());
        for (sort, (version, index)) in versions.into_iter().enumerate() {
            used.insert(index);
            members.push(GroupedFile {
                index,
                role: if version == Version::Main {
                    Role::Main
                } else {
                    Role::Version(version)
                },
                label: version.label(),
                sort: sort as i64,
            });
        }
        groups.push((
            main,
            FileGroup {
                group_type: GroupType::Song,
                name: fallback(&base),
                members,
            },
        ));
    }

    // Takes among the rest: base -> take -> (first index, label).
    let mut takes: HashMap<String, (String, TakeMembers)> = HashMap::new();
    for (i, stem) in stems.iter().enumerate() {
        if used.contains(&i) {
            continue;
        }
        if let Some((base, take, label)) = parse_take(stem) {
            let entry = takes
                .entry(base.to_lowercase())
                .or_insert_with(|| (base.to_owned(), BTreeMap::new()));
            entry.1.entry(take).or_insert((i, label.to_owned()));
        }
    }
    for (base, members) in takes.into_values() {
        if members.len() < 2 {
            continue;
        }
        let first = members.values().map(|(i, _)| *i).min().unwrap_or(0);
        let members: Vec<GroupedFile> = members
            .into_values()
            .enumerate()
            .map(|(sort, (index, label))| {
                used.insert(index);
                GroupedFile {
                    index,
                    role: Role::Take,
                    label,
                    sort: sort as i64,
                }
            })
            .collect();
        groups.push((
            first,
            FileGroup {
                group_type: GroupType::Takes,
                name: base,
                members,
            },
        ));
    }

    for (i, stem) in stems.iter().enumerate() {
        if used.contains(&i) {
            continue;
        }
        groups.push((
            i,
            FileGroup {
                group_type: GroupType::Single,
                name: fallback(stem),
                members: vec![GroupedFile {
                    index: i,
                    role: Role::Single,
                    label: fallback(stem),
                    sort: 0,
                }],
            },
        ));
    }

    groups.sort_by_key(|(first, _)| *first);
    groups.into_iter().map(|(_, g)| g).collect()
}

/// Groups files from any number of folders: `paths` are `/`- or `\`-separated paths (relative to a root or a zip
/// root); files are grouped only with files of the same folder (exact folder string after unifying separators).
/// Returned member indices refer to `paths`.
pub fn group_paths(paths: &[&str]) -> Vec<FileGroup> {
    let mut folders: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, p) in paths.iter().enumerate() {
        folders
            .entry(folder_of(p).replace('\\', "/"))
            .or_default()
            .push(i);
    }
    let mut out: Vec<(usize, FileGroup)> = Vec::new();
    for (folder, indices) in folders {
        let names: Vec<&str> = indices.iter().map(|&i| file_name(paths[i])).collect();
        for mut g in group_folder_named(&names, file_name(&folder)) {
            for m in &mut g.members {
                m.index = indices[m.index];
            }
            let first = g.members.iter().map(|m| m.index).min().unwrap_or(0);
            out.push((first, g));
        }
    }
    out.sort_by_key(|(first, _)| *first);
    out.into_iter().map(|(_, g)| g).collect()
}

/// Strips a vendor timestamp suffix `-<13 digits>` (e.g. `Ambient Music Pack Vol. 4-1705714678028`), and a `.zip`
/// extension if present (`... -1705714678028.zip`).
pub fn clean_pack_name(name: &str) -> String {
    let name = name.trim();
    let name = match name.len().checked_sub(4) {
        Some(i) if name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(".zip") => &name[..i],
        _ => name,
    };
    let b = name.as_bytes();
    if b.len() > 14 {
        let dash = b.len() - 14;
        if b[dash] == b'-' && b[dash + 1..].iter().all(u8::is_ascii_digit) {
            return name[..dash].trim_end().to_owned();
        }
    }
    name.to_owned()
}

/// Pack of a file (PLAN section 4).
///
/// `folders` are the folder names from the top of the container down to the file's folder: inside a zip, the
/// entry's folders (for an entry of an inner zip, the inner zip's folders); for a loose file, the folders below the
/// scanned root. `in_song` is true when the file belongs to a song (its folder is the song folder). `fallback` is the
/// outer zip's file name for zip entries (or, for loose files, the root folder's name). The result has the vendor
/// timestamp stripped.
pub fn pack_name(folders: &[&str], in_song: bool, fallback: &str) -> String {
    let folders: Vec<&str> = folders
        .iter()
        .map(|f| f.trim())
        .filter(|f| !f.is_empty())
        .collect();
    let pick = if in_song {
        folders.len().checked_sub(2).map(|i| folders[i])
    } else {
        folders.last().copied()
    };
    let cleaned = pick.map(clean_pack_name).filter(|p| !p.is_empty());
    cleaned.unwrap_or_else(|| clean_pack_name(fallback))
}

/// [`pack_name`] for a `/`- or `\`-separated path of a file (its last component is the file name).
pub fn pack_for_path(path: &str, in_song: bool, fallback: &str) -> String {
    let folder = folder_of(path);
    let folders: Vec<&str> = folder.split(['/', '\\']).collect();
    pack_name(&folders, in_song, fallback)
}

/// True if a pack name marks sound effects: contains the word `SFX`, `VO`, `SoundFX` or the words `Sound FX`
/// (any case; words are runs of letters and digits, so `Vol` does not count as `VO`).
pub fn pack_is_sfx(pack: &str) -> bool {
    let words: Vec<String> = pack
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    words
        .iter()
        .any(|w| w == "sfx" || w == "vo" || w == "soundfx")
        || words.windows(2).any(|w| w[0] == "sound" && w[1] == "fx")
}

/// Kind of a group (PLAN section 4): the pack-name rule wins; otherwise Music if `duration_secs` is at least 30 s.
/// For a song pass Main's duration; for a take group the lead take's.
pub fn kind_for(pack: &str, duration_secs: f64) -> TrackKind {
    if pack_is_sfx(pack) {
        TrackKind::Sfx
    } else if duration_secs >= MUSIC_MIN_SECS {
        TrackKind::Music
    } else {
        TrackKind::Sfx
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(g: &FileGroup) -> Vec<&str> {
        g.members.iter().map(|m| m.label.as_str()).collect()
    }

    #[test]
    fn version_parsing() {
        assert_eq!(
            parse_version("80s Vol2 Neon Mall Intensity 1"),
            Some(("80s Vol2 Neon Mall", Version::Intensity(1)))
        );
        assert_eq!(
            parse_version("80s Vol2 Neon Mall Main"),
            Some(("80s Vol2 Neon Mall", Version::Main))
        );
        assert_eq!(parse_version("X cut 30"), Some(("X", Version::Cut(30))));
        assert_eq!(
            parse_version("X VERSION 2"),
            Some(("X", Version::Version(2)))
        );
        assert_eq!(
            parse_version("X_Intensity_2"),
            Some(("X", Version::Intensity(2)))
        );
        assert_eq!(parse_version("Main"), Some(("", Version::Main)));
        assert_eq!(parse_version("Hooves Grass Loop"), None);
        assert_eq!(parse_version("Cut 30"), Some(("", Version::Cut(30))));
        assert_eq!(parse_version("Mainframe"), None);
        assert_eq!(parse_version("X Intensity"), None);
        assert_eq!(parse_version("Sword Combo A"), None);
    }

    #[test]
    fn take_parsing() {
        assert_eq!(
            parse_take("Sword Combo A"),
            Some(("Sword Combo", Take::Letter(b'A'), "A"))
        );
        assert_eq!(
            parse_take("Whoosh 01"),
            Some(("Whoosh", Take::Number(1), "01"))
        );
        assert_eq!(
            parse_take("Big Coin Drop 002"),
            Some(("Big Coin Drop", Take::Number(2), "002"))
        );
        assert_eq!(parse_take("Loop#2"), Some(("Loop", Take::Number(2), "2")));
        assert_eq!(parse_take("hit_b"), Some(("hit", Take::Letter(b'B'), "b")));
        assert_eq!(
            parse_take("Construction Big Loop C"),
            Some(("Construction Big Loop", Take::Letter(b'C'), "C"))
        );
        assert_eq!(parse_take("Snapping"), None);
        assert_eq!(parse_take("Hooves Grass Loop"), None);
        assert_eq!(parse_take("A"), None);
        assert_eq!(parse_take("Track 12345"), None);
        assert_eq!(parse_take("Female A - Bye now"), None);
    }

    #[test]
    fn ovani_song_folder_is_one_song() {
        let names = [
            "80s Vol2 Neon Mall Cut 60.wav",
            "80s Vol2 Neon Mall Intensity 2.wav",
            "80s Vol2 Neon Mall Main.wav",
            "80s Vol2 Neon Mall Intensity 1.wav",
            "80s Vol2 Neon Mall Cut 30.wav",
        ];
        let groups = group_folder(&names);
        assert_eq!(groups.len(), 1);
        let g = &groups[0];
        assert_eq!(g.group_type, GroupType::Song);
        assert_eq!(g.name, "80s Vol2 Neon Mall");
        assert_eq!(
            labels(g),
            ["Main", "Intensity 1", "Intensity 2", "Cut 30", "Cut 60"]
        );
        assert_eq!(g.lead().index, 2);
        assert_eq!(g.lead().role, Role::Main);
        assert!(g.lead().embedded());
        assert!(g.members[1..].iter().all(|m| !m.embedded()));
        let sorts: Vec<i64> = g.members.iter().map(|m| m.sort).collect();
        assert_eq!(sorts, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn versions_without_main_are_not_a_song() {
        let names = ["X Intensity 1.wav", "X Intensity 2.wav", "Y Cut 30.wav"];
        let groups = group_folder(&names);
        // Without a Main the trailing numbers make an ordinary take group; Y is a single.
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].group_type, GroupType::Takes);
        assert_eq!(groups[0].name, "X Intensity");
        assert_eq!(groups[1].group_type, GroupType::Single);
        assert_eq!(groups[1].name, "Y Cut 30");
    }

    #[test]
    fn sfx_takes_and_loops() {
        let names = [
            "Sword Combo C.wav",
            "Sword Combo A.wav",
            "Sword Combo B.wav",
            "Hooves Grass Loop.wav",
            "Hooves Hard Surface Loop.wav",
            "Whoosh 02.wav",
            "Whoosh 01.wav",
            "Vitamin C.wav",
        ];
        let groups = group_folder(&names);
        let summary: Vec<(GroupType, &str, usize)> = groups
            .iter()
            .map(|g| (g.group_type, g.name.as_str(), g.members.len()))
            .collect();
        assert_eq!(
            summary,
            [
                (GroupType::Takes, "Sword Combo", 3),
                (GroupType::Single, "Hooves Grass Loop", 1),
                (GroupType::Single, "Hooves Hard Surface Loop", 1),
                (GroupType::Takes, "Whoosh", 2),
                (GroupType::Single, "Vitamin C", 1),
            ]
        );
        assert_eq!(labels(&groups[0]), ["A", "B", "C"]);
        assert_eq!(groups[0].members[0].index, 1);
        assert!(groups[0].members.iter().all(GroupedFile::embedded));
        assert_eq!(labels(&groups[3]), ["01", "02"]);
    }

    #[test]
    fn case_and_duplicates() {
        let names = [
            "x main.wav",
            "X MAIN.mp3",
            "X Cut 30.wav",
            "hit a.wav",
            "HIT A.ogg",
            "Hit B.wav",
        ];
        let groups = group_folder(&names);
        assert_eq!(groups[0].group_type, GroupType::Song);
        assert_eq!(labels(&groups[0]), ["Main", "Cut 30"]);
        assert_eq!(groups[0].members[0].index, 0);
        // The duplicate Main is left over as a single.
        let single = groups.iter().find(|g| g.members[0].index == 1).unwrap();
        assert_eq!(single.group_type, GroupType::Single);
        let takes = groups
            .iter()
            .find(|g| g.group_type == GroupType::Takes)
            .unwrap();
        assert_eq!(labels(takes), ["a", "B"]);
        let dup = groups.iter().find(|g| g.members[0].index == 4).unwrap();
        assert_eq!(dup.group_type, GroupType::Single);
    }

    #[test]
    fn lone_main_is_a_song_and_empty_stem_uses_folder() {
        let groups = group_paths(&["Pack/Song (RT 1)/Main.wav", "Pack/Song (RT 1)/Cut 30.wav"]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].group_type, GroupType::Song);
        assert_eq!(groups[0].name, "Song (RT 1)");
        let lone = group_folder(&["Fantasy Vol2 Fight Main.wav"]);
        assert_eq!(lone[0].group_type, GroupType::Song);
        assert_eq!(lone[0].name, "Fantasy Vol2 Fight");
        assert_eq!(lone[0].members.len(), 1);
    }

    #[test]
    fn grouping_is_per_folder() {
        let paths = [
            "Pack/Arrow/Arrow Miss A.wav",
            "Pack/Sword/Arrow Miss B.wav",
            "Pack\\Arrow\\Arrow Miss C.wav",
        ];
        let groups = group_paths(&paths);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].group_type, GroupType::Takes);
        let idx: Vec<usize> = groups[0].members.iter().map(|m| m.index).collect();
        assert_eq!(idx, [0, 2]);
        assert_eq!(groups[1].group_type, GroupType::Single);
        assert_eq!(groups[1].members[0].index, 1);
    }

    #[test]
    fn pack_names() {
        assert_eq!(
            pack_for_path(
                "80s Music Pack Vol. 2/Neon Mall (RT 4.142)/80s Vol2 Neon Mall Intensity 1.wav",
                true,
                "80s Music Pack Vol. 2.zip"
            ),
            "80s Music Pack Vol. 2"
        );
        assert_eq!(
            pack_for_path(
                "Animals Sound FX Pack/Loops/Hooves Grass Loop.wav",
                false,
                "x.zip"
            ),
            "Loops"
        );
        assert_eq!(
            pack_for_path(
                "Song Main.wav",
                true,
                "Ambient Music Pack Vol. 4-1705714678028.zip"
            ),
            "Ambient Music Pack Vol. 4"
        );
        assert_eq!(
            pack_for_path(
                "Neon Mall (RT 4.142)/X Main.wav",
                true,
                "Synthpop Music Pack Vol. 1-1705777630720.zip"
            ),
            "Synthpop Music Pack Vol. 1"
        );
        assert_eq!(
            pack_name(
                &["Extracted", "Casual Music Pack Vol. 1-1707366443201"],
                false,
                "Ovani Music"
            ),
            "Casual Music Pack Vol. 1"
        );
        assert_eq!(pack_name(&[], false, "Ovani Music"), "Ovani Music");
        assert_eq!(pack_name(&["", " "], false, "Fallback.zip"), "Fallback");
    }

    #[test]
    fn timestamp_stripping() {
        assert_eq!(
            clean_pack_name("Ambient Music Pack Vol. 4-1705714678028.zip"),
            "Ambient Music Pack Vol. 4"
        );
        assert_eq!(
            clean_pack_name("Ambient Music Pack Vol. 4-1705714678028"),
            "Ambient Music Pack Vol. 4"
        );
        assert_eq!(clean_pack_name("Pack-170571467802"), "Pack-170571467802");
        assert_eq!(
            clean_pack_name("Pack-17057146780281"),
            "Pack-17057146780281"
        );
        assert_eq!(clean_pack_name("Pack 1705714678028"), "Pack 1705714678028");
        assert_eq!(clean_pack_name("Mixtape Vol. 1.zip"), "Mixtape Vol. 1");
        assert_eq!(clean_pack_name("-1705714678028"), "-1705714678028");
        assert_eq!(clean_pack_name("x.ZIP"), "x");
        assert_eq!(clean_pack_name("\u{e9}\u{e9}"), "\u{e9}\u{e9}");
    }

    #[test]
    fn kinds() {
        assert!(pack_is_sfx("Animals Sound FX Pack"));
        assert!(pack_is_sfx("Casual Mobile SFX"));
        assert!(pack_is_sfx("Fantasy VO Pack"));
        assert!(pack_is_sfx("sound-fx"));
        assert!(pack_is_sfx("UI&Menu SFX 2"));
        assert!(!pack_is_sfx("Ambient Music Pack Vol. 4"));
        assert!(!pack_is_sfx("Voices of the Void"));
        assert!(!pack_is_sfx("Loops"));
        assert_eq!(kind_for("Animals Sound FX Pack", 120.0), TrackKind::Sfx);
        assert_eq!(kind_for("80s Music Pack Vol. 2", 150.0), TrackKind::Music);
        assert_eq!(kind_for("80s Music Pack Vol. 2", 30.0), TrackKind::Music);
        assert_eq!(kind_for("80s Music Pack Vol. 2", 29.9), TrackKind::Sfx);
        assert_eq!(kind_for("Loops", 12.0), TrackKind::Sfx);
    }
}

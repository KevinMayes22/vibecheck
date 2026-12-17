//! Pure grouping rules from PLAN section 4: songs and versions, take groups, pack and kind. Used by the scanner
//! (VC-09) for files on disk and entries in zips alike; nothing here touches the filesystem.
//!
//! * **Song**: files in one folder whose names share a stem and differ only by a version suffix (`Main`,
//!   `Intensity N`, `Cut N`, `Version N`, case-insensitive), only when one of them is the `Main`. Only `Main` is
//!   embedded; the others are versions.
//! * **Take group**: of the files not in a song, those in one folder whose names differ only by a trailing take
//!   letter or number (`Sword Combo A`..`E`, `Whoosh 01`..`08`), at least two of them. Every take is embedded.
//! * **Single**: everything else.
//! * **Pack** (vendor pack): the parent of the song folder for songs; otherwise the nearest folder or zip above the
//!   file named like a pack (`... Pack`, `... Pack Vol. N`, or an SFX name), never a category sub-folder; vendor
//!   timestamp suffixes (`-1705714678028`) are stripped. See [`pack_of`].
//! * **Kind**: SFX if any folder or zip above the file says `SFX`, `Sound FX` or `VO` (as words, any case); else Music
//!   if any of them says `Music` (so short stingers and logos inside a music pack stay Music); else Music if the
//!   duration is at least 30 s, else SFX. See [`kind_for`].

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::store::{GroupType, TrackKind};

/// Minimum duration for the Music kind, seconds.
pub const MUSIC_MIN_SECS: f64 = 30.0;

/// Version of the grouping, pack and kind rules in this module. **Bump it whenever a rule changes** how existing
/// files are grouped or labelled: each root records the version of its last completed scan, and a scan of a root
/// recorded with an older version (or none: libraries made before VC-21) re-plans every group, including those in
/// unchanged zips, without re-embedding anything (VC-21).
///
/// History: 1 = VC-11 kind rule (a `Music` folder or zip above the file makes it Music).
pub const RULES_VERSION: u32 = 1;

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
/// `Whoosh 01` -> (`Whoosh`, `01`). The marker must follow whitespace (any Unicode whitespace), `_` or `-` and be a
/// single ASCII letter or 1-4 digits; the remaining stem must not be empty. `#` is not a separator: `Happy Acoustic
/// #1`..`#16` are distinct tracks, not takes.
pub fn parse_take(stem: &str) -> Option<(&str, Take, &str)> {
    let s = stem.trim_end();
    let (sep, sep_char) = s.char_indices().rev().find(|&(_, c)| is_sep(c))?;
    let marker = &s[sep + sep_char.len_utf8()..];
    let base = s[..sep].trim_end_matches(is_sep);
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

/// One step on the way from the scanned root down to a file's folder (see [`ancestors`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ancestor<'a> {
    /// A folder: on disk below the scanned root, or inside a zip.
    Folder(&'a str),
    /// A zip the file is inside (its file name, `.zip` included).
    Zip(&'a str),
}

impl<'a> Ancestor<'a> {
    /// The folder or zip file name.
    pub fn name(self) -> &'a str {
        match self {
            Self::Folder(n) | Self::Zip(n) => n,
        }
    }
}

/// The ancestors of a file, outermost first, down to and including its own folder.
///
/// `parts` are `/`- or `\`-separated paths, one per container level: every part but the last is the path of a zip
/// (the first relative to the scanned root, each next one inside the previous zip), the last is the file's path in
/// the innermost container. A loose file is `[path below the root]`, a zip entry `[zip path below the root, entry
/// path]`, a nested entry `[outer zip, inner zip entry path, entry path]`. Empty components are dropped.
pub fn ancestors<'a>(parts: &[&'a str]) -> Vec<Ancestor<'a>> {
    let mut out = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let comps: Vec<&'a str> = part
            .split(['/', '\\'])
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .collect();
        let Some((last, folders)) = comps.split_last() else {
            continue;
        };
        out.extend(folders.iter().map(|f| Ancestor::Folder(f)));
        if i + 1 < parts.len() {
            out.push(Ancestor::Zip(last));
        }
    }
    out
}

/// Lower-case words of a name (runs of letters and digits).
fn name_words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// True if a folder or zip name looks like a vendor pack: a word is or ends in `pack` / `packs`, any case (`Animals
/// Sound FX Pack`, `Ambient Music Pack Vol. 4-1705714678028.zip`, one-word `cosmosmusicpack`; not `Backpack`).
pub fn looks_like_pack(name: &str) -> bool {
    name_words(name).iter().any(|w| {
        let stem = w.strip_suffix('s').unwrap_or(w);
        stem.ends_with("pack") && !stem.ends_with("backpack") && !stem.ends_with("jetpack")
    })
}

/// Words of folder names that only describe a format or a variant, never a pack (`WAV`, `WAVE (Looped)`,
/// `NEW VERSION`, `24bit 48kHz`, `Loops`, `Non Loops`).
const FORMAT_WORDS: &[&str] = &[
    "wav", "wave", "waves", "mp3", "flac", "ogg", "aif", "aiff", "m4a", "audio", "files", "loop",
    "loops", "looped", "non", "new", "version", "versions", "stem", "stems", "bit", "16bit",
    "24bit", "32bit", "khz", "44khz", "48khz", "96khz", "16", "24", "32", "44", "48", "96", "1",
    "441", "44100", "48000",
];

/// True if a folder name is only a format / variant label (see [`FORMAT_WORDS`]), so it is skipped when looking for
/// the pack of a loose file or song.
pub fn is_format_folder(name: &str) -> bool {
    let words = name_words(name);
    !words.is_empty() && words.iter().all(|w| FORMAT_WORDS.contains(&w.as_str()))
}

/// Pack of a file (PLAN section 4, vendor pack) from its [`ancestors`], vendor timestamp stripped:
///
/// 1. in a song (`in_song`: the file's folder is the song folder), the song folder's parent (format folders such as
///    `WAV` skipped, see [`is_format_folder`]);
/// 2. otherwise the nearest ancestor named like a pack ([`looks_like_pack`]) or saying SFX ([`pack_is_sfx`]), so
///    `Extracted/Animals Sound FX Pack/Animals Sound FX Pack/Non Loops/Birds General` gives `Animals Sound FX Pack`,
///    never the category folder or `Extracted`, and a nested `Fire Sound FX Pack Vol. 1.zip` > `Fire SFX.zip` gives
///    the inner `Fire SFX` (PLAN: the inner zip for nested entries);
/// 3. otherwise the innermost zip's name (a plugin zip, not its `Content` or versioned top folder), else the top
///    folder inside it;
/// 4. otherwise (a loose file) the nearest folder above the file that is not a format folder (`<pack>/WAV/x.wav`
///    gives `<pack>`), else `root_name` (the scanned root folder's name).
pub fn pack_of(ancestors: &[Ancestor<'_>], in_song: bool, root_name: &str) -> String {
    let cleaned = |a: &Ancestor<'_>| Some(clean_pack_name(a.name())).filter(|n| !n.is_empty());
    let not_format =
        |a: &&Ancestor<'_>| !(matches!(a, Ancestor::Folder(_)) && is_format_folder(a.name()));
    if in_song
        && let [above @ .., Ancestor::Folder(_)] = ancestors
        && let Some(pack) = above.iter().rev().find(not_format).and_then(cleaned)
    {
        return pack;
    }
    ancestors
        .iter()
        .rev()
        .filter(|a| looks_like_pack(a.name()) || pack_is_sfx(a.name()))
        .find_map(cleaned)
        .or_else(|| {
            let zip = ancestors
                .iter()
                .rposition(|a| matches!(a, Ancestor::Zip(_)))?;
            cleaned(&ancestors[zip]).or_else(|| ancestors[zip + 1..].first().and_then(cleaned))
        })
        .or_else(|| {
            // A song folder at the top of the root is not its own pack.
            if in_song {
                None
            } else {
                ancestors.iter().rev().find(not_format).and_then(cleaned)
            }
        })
        .unwrap_or_else(|| clean_pack_name(root_name))
}

/// True if a pack, folder or zip name marks sound effects: contains the word `SFX`, `VO`, `SoundFX` or the words
/// `Sound FX` (any case; words are runs of letters and digits, so `Vol` does not count as `VO`).
pub fn pack_is_sfx(pack: &str) -> bool {
    let words = name_words(pack);
    words
        .iter()
        .any(|w| w == "sfx" || w == "vo" || w == "soundfx")
        || words.windows(2).any(|w| w[0] == "sound" && w[1] == "fx")
}

/// True if a pack, folder or zip name contains the word `Music` (any case; `Musical` and `bigactionmusicbundle` do
/// not count).
pub fn name_says_music(name: &str) -> bool {
    name_words(name).iter().any(|w| w == "music")
}

/// The kind the names above a file decide, if they do (PLAN section 4): SFX if any says SFX ([`pack_is_sfx`]; wins),
/// else Music if any says `Music` ([`name_says_music`]), else `None` and the duration decides ([`kind_for`]).
pub fn kind_by_name(ancestors: &[Ancestor<'_>]) -> Option<TrackKind> {
    if ancestors.iter().any(|a| pack_is_sfx(a.name())) {
        Some(TrackKind::Sfx)
    } else if ancestors.iter().any(|a| name_says_music(a.name())) {
        Some(TrackKind::Music)
    } else {
        None
    }
}

/// Kind of a group (PLAN section 4): the name rules ([`kind_by_name`]) win, else Music if `duration_secs` is at
/// least 30 s, else SFX. Pass the lead file's [`ancestors`] and, for a song, Main's duration; for a take group the
/// lead take's.
pub fn kind_for(ancestors: &[Ancestor<'_>], duration_secs: f64) -> TrackKind {
    kind_by_name(ancestors).unwrap_or(if duration_secs >= MUSIC_MIN_SECS {
        TrackKind::Music
    } else {
        TrackKind::Sfx
    })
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
        let pack =
            |parts: &[&str], in_song: bool| pack_of(&ancestors(parts), in_song, "Ovani Music");
        // Songs: the parent of the song folder, in a zip or loose.
        assert_eq!(
            pack(
                &[
                    "80s Music Pack Vol. 2.zip",
                    "80s Music Pack Vol. 2/Neon Mall (RT 4.142)/80s Vol2 Neon Mall Intensity 1.wav"
                ],
                true
            ),
            "80s Music Pack Vol. 2"
        );
        assert_eq!(
            pack(
                &[
                    "Extracted/80s Music Pack Vol. 2/80s Music Pack Vol. 2/Neon Mall (RT 4.142)/X Main.wav"
                ],
                true
            ),
            "80s Music Pack Vol. 2"
        );
        // A song folder at the top of a zip: the zip, timestamp stripped.
        assert_eq!(
            pack(
                &[
                    "Synthpop Music Pack Vol. 1-1705777630720.zip",
                    "Neon Mall (RT 4.142)/X Main.wav"
                ],
                true
            ),
            "Synthpop Music Pack Vol. 1"
        );
        // Songs at the zip root.
        assert_eq!(
            pack(
                &[
                    "Ambient Music Pack Vol. 4-1705714678028.zip",
                    "Song Main.wav"
                ],
                true
            ),
            "Ambient Music Pack Vol. 4"
        );
        // Nested: the inner zip's top folder is the song folder's parent.
        assert_eq!(
            pack(
                &[
                    "Ambient Music Pack Vol. 4-1705714678028.zip",
                    "Ambient Vol 4 Music Pack.zip",
                    "Ambient Vol 4 Music Pack/Further (RT 6.541)/Ambient Vol4 Further Main.wav"
                ],
                true
            ),
            "Ambient Vol 4 Music Pack"
        );
        // SFX: never the category sub-folder, in a zip or in the loose Extracted/<Pack>/<Pack>/... layout.
        assert_eq!(
            pack(
                &[
                    "Animals Sound FX Pack.zip",
                    "Animals Sound FX Pack/Loops/Hooves Grass Loop.wav"
                ],
                false
            ),
            "Animals Sound FX Pack"
        );
        assert_eq!(
            pack(
                &[
                    "Extracted/Animals Sound FX Pack/Animals Sound FX Pack/Non Loops/Birds General/Crow A.wav"
                ],
                false
            ),
            "Animals Sound FX Pack"
        );
        // The nearest SFX-named ancestor counts too: a nested entry gets its inner zip, and the nested copy, the
        // extracted on-disk inner zip and the fully extracted folder of the same pack agree.
        for parts in [
            &[
                "Fire Sound FX Pack Vol. 1-1705727988973.zip",
                "Fire SFX.zip",
                "Fire SFX/Big Fire/Fire Big Loop.wav",
            ][..],
            &[
                "Extracted/Fire Sound FX Pack Vol. 1-1705727988973/Fire SFX.zip",
                "Fire SFX/Big Fire/Fire Big Loop.wav",
            ],
            &[
                "Extracted/Fire Sound FX Pack Vol. 1-1705727988973/Fire SFX/Big Fire/Fire Big Loop.wav",
            ],
        ] {
            assert_eq!(pack(parts, false), "Fire SFX", "{parts:?}");
        }
        assert_eq!(
            pack(
                &[
                    "Crafting Sound FX.zip",
                    "Crafting Sound FX/Hammer/Hammer A.wav"
                ],
                false
            ),
            "Crafting Sound FX"
        );
        assert_eq!(
            pack(
                &[
                    "Extracted/Simple Magic Sound FX Pack Vol. 1-1705735581159/Simple Magic SFX.zip",
                    "Magic/Air/Air Spell A.wav"
                ],
                false
            ),
            "Simple Magic SFX"
        );
        // Only the timestamped outer folder looks like a pack.
        assert_eq!(
            pack(
                &[
                    "Extracted/Simple Magic Sound FX Pack Vol. 1-1705735581159/Magic.zip",
                    "Magic/Air/Air Spell A.wav"
                ],
                false
            ),
            "Simple Magic Sound FX Pack Vol. 1"
        );
        // No pack-like name: the inner zip's top folder, then the zip, then the file's folder, then the root.
        assert_eq!(
            pack(
                &[
                    "Extracted/Godot Music Plugin-1724795966950/Mixtape Vol. 1.zip",
                    "Mixtape Vol. 1/Ambient - Earth (RT 3.76)/Track.wav"
                ],
                false
            ),
            "Mixtape Vol. 1"
        );
        assert_eq!(
            pack(
                &["Extracted/Plugin/Mixtape Vol. 1-1705714678028.zip", "x.wav"],
                false
            ),
            "Mixtape Vol. 1"
        );
        assert_eq!(pack(&["Extracted/Foo/x.wav"], false), "Foo");
        assert_eq!(pack(&["x.wav"], false), "Ovani Music");
        assert_eq!(pack(&["Song (RT 1)/X Main.wav"], true), "Ovani Music");
        assert_eq!(pack(&["", " / /x.wav"], false), "Ovani Music");
        assert!(looks_like_pack(
            "Ambient Music Pack Vol. 4-1705714678028.zip"
        ));
        assert!(looks_like_pack("pack"));
        assert!(!looks_like_pack("Backpack Sounds"));
        assert!(!looks_like_pack("Non Loops"));
        // VC-25 leftovers (fixed in VC-09): one-word pack names, plugin zips, format folders.
        assert!(looks_like_pack("cosmosmusicpack"));
        assert!(looks_like_pack("Retro SoundPacks"));
        assert_eq!(
            pack(&["Game Music/cosmosmusicpack/x.wav"], false),
            "cosmosmusicpack"
        );
        assert_eq!(
            pack(
                &[
                    "Plugins/Auto Footsteps-1724795966950.zip",
                    "AutoFootStepsPlugin_0.0.5/Content/Audio/Step A.wav"
                ],
                false
            ),
            "Auto Footsteps"
        );
        assert_eq!(
            pack(&["Footsteps.zip", "Content/Step A.wav"], false),
            "Footsteps"
        );
        for folder in ["WAV", "WAVE (Looped)", "NEW VERSION", "24bit 48kHz"] {
            assert!(is_format_folder(folder), "{folder}");
            assert_eq!(
                pack(
                    &[&format!(
                        "Game Music/Bundle/Space Odyssey/{folder}/Track.wav"
                    )],
                    false
                ),
                "Space Odyssey"
            );
        }
        assert_eq!(
            pack(
                &["Game Music/Space Odyssey/WAV/Odyssey (RT 1)/Odyssey Main.wav"],
                true
            ),
            "Space Odyssey"
        );
        assert!(!is_format_folder("Birds General"));
        assert!(!is_format_folder(""));
    }

    #[test]
    fn ancestor_lists() {
        assert_eq!(
            ancestors(&["E1/outer.zip", "a\\inner.zip", "b//c/x.wav"]),
            [
                Ancestor::Folder("E1"),
                Ancestor::Zip("outer.zip"),
                Ancestor::Folder("a"),
                Ancestor::Zip("inner.zip"),
                Ancestor::Folder("b"),
                Ancestor::Folder("c"),
            ]
        );
        assert_eq!(ancestors(&["x.wav"]), []);
        assert_eq!(ancestors(&[]), []);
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
        let kind = |parts: &[&str], secs: f64| kind_for(&ancestors(parts), secs);
        // Any ancestor saying SFX wins over a long duration: a folder in the zip, the inner zip, the outer zip or a
        // loose folder.
        assert_eq!(
            kind(
                &[
                    "Animals Sound FX Pack.zip",
                    "Animals Sound FX Pack/Loops/Hooves Grass Loop.wav"
                ],
                120.0
            ),
            TrackKind::Sfx
        );
        assert_eq!(
            kind(
                &["Extracted/Animals Sound FX Pack/x.zip", "Loops/a.wav"],
                120.0
            ),
            TrackKind::Sfx
        );
        assert_eq!(
            kind(&["Packs/Casual Mobile SFX.zip", "Ambiences/Rain.wav"], 95.0),
            TrackKind::Sfx
        );
        assert_eq!(
            kind(
                &[
                    "Casual & Mobile Sound FX Pack Vol. 1-1705710022155.zip",
                    "inner.zip",
                    "Ambiences/Rain.wav"
                ],
                95.0
            ),
            TrackKind::Sfx
        );
        assert_eq!(
            kind(&["x.zip", "Casual Mobile SFX.zip", "Rain.wav"], 95.0),
            TrackKind::Sfx
        );
        assert_eq!(
            kind(&["Extracted/Fire SFX/Big Fire/Loop.wav"], 300.0),
            TrackKind::Sfx
        );
        // Otherwise the duration decides.
        let song = [
            "80s Music Pack Vol. 2.zip",
            "80s Music Pack Vol. 2/Neon Mall (RT 4.142)/X Main.wav",
        ];
        assert_eq!(kind(&song, 150.0), TrackKind::Music);
        // The `Music` in the pack name decides, whatever the duration.
        assert_eq!(kind(&song, 29.9), TrackKind::Music);
        let loop_ = ["Loops/a.wav"];
        assert_eq!(kind(&loop_, 30.0), TrackKind::Music);
        assert_eq!(kind(&loop_, 29.9), TrackKind::Sfx);
        assert_eq!(kind(&["Loops/a.wav"], 12.0), TrackKind::Sfx);
        assert_eq!(kind(&["Voices of the Void/a.wav"], 45.0), TrackKind::Music);
        // A `Music` ancestor makes short files Music (the real Ovani layout: `Game Music/<bundle>/<pack>/<file>`).
        assert!(name_says_music("Game Music"));
        assert!(name_says_music(
            "Ambient MUSIC Pack Vol. 4-1705714678028.zip"
        ));
        assert!(!name_says_music("Musical Boxes"));
        assert!(!name_says_music(
            "bigactionmusicbundle2_powerfuldynamicenergetic"
        ));
        let logo = [
            "Game Music/bigactionmusicbundle2_powerfuldynamicenergetic/Logos Pack - Action Games/Logo 1.wav",
        ];
        assert_eq!(kind(&logo, 4.0), TrackKind::Music);
        assert_eq!(
            kind(
                &["Game Music/musicloopsminiset/Cinematic Heroical Loops/Hope.wav"],
                20.0
            ),
            TrackKind::Music
        );
        assert_eq!(
            kind(&["Action Flick Music Pack.zip", "Loops/Stinger.wav"], 3.0),
            TrackKind::Music
        );
        // Without a `Music` name the duration still decides; SFX names beat `Music` names.
        assert_eq!(
            kind(&["Logos Pack - Action Games/Logo 1.wav"], 4.0),
            TrackKind::Sfx
        );
        assert_eq!(
            kind(&["Music/Fire SFX/Big Fire/Loop.wav"], 300.0),
            TrackKind::Sfx
        );
        assert_eq!(kind(&["Music/Voice VO/Line.wav"], 300.0), TrackKind::Sfx);
    }

    #[test]
    fn non_ascii_whitespace_separators() {
        for sep in ['\u{a0}', '\u{2003}', '\u{3000}'] {
            assert_eq!(
                parse_take(&format!("Hit{sep}A")),
                Some(("Hit", Take::Letter(b'A'), "A")),
                "{sep:?}"
            );
            assert_eq!(
                parse_take(&format!("Hit{sep}{sep}02")),
                Some(("Hit", Take::Number(2), "02"))
            );
            assert_eq!(parse_take(&format!("{sep}A")), None);
            assert_eq!(parse_take(&format!("Hit{sep}")), None);
            assert_eq!(parse_take(&format!("\u{e9}{sep}\u{e9}")), None);
            let odd = format!("\u{3042}{sep}\u{3044}");
            let names = [
                format!("Hit{sep}A.wav"),
                format!("Hit{sep}B.wav"),
                format!("Song{sep}Main.wav"),
                format!("Song{sep}Cut{sep}30.wav"),
                format!("{sep}.wav"),
                format!("{odd}.wav"),
            ];
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let groups = group_folder(&refs);
            let summary: Vec<(GroupType, &str, usize)> = groups
                .iter()
                .map(|g| (g.group_type, g.name.as_str(), g.members.len()))
                .collect();
            assert_eq!(
                summary,
                [
                    (GroupType::Takes, "Hit", 2),
                    (GroupType::Song, "Song", 2),
                    (GroupType::Single, "", 1),
                    (GroupType::Single, odd.as_str(), 1),
                ],
                "{sep:?}"
            );
        }
    }

    #[test]
    fn hash_is_not_a_take_separator() {
        assert_eq!(parse_take("Loop#2"), None);
        assert_eq!(parse_take("Happy Acoustic #1"), None);
        let names: Vec<String> = (1..=16)
            .map(|n| format!("Happy Acoustic #{n}.mp3"))
            .collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let groups = group_folder(&refs);
        assert_eq!(groups.len(), 16);
        assert!(groups.iter().all(|g| g.group_type == GroupType::Single));
        assert_eq!(groups[0].name, "Happy Acoustic #1");
    }
}

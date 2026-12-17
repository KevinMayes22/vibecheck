//! Read-only smoke test against a real library (the owner's `E:\Ovani Music`). Ignored by default:
//!
//! ```text
//! set VC_SMOKE_LIBRARY=E:\Ovani Music
//! cargo test -p vc-core --release archive::smoke -- --ignored --nocapture
//! ```
//!
//! It lists every zip (and spools every inner zip into a temp dir on the internal drive, never next to the library),
//! walks loose files, applies the grouping, pack and kind rules and prints counts. Durations for the kind rule are
//! estimated from WAV headers only (no decoding); other formats count as "unknown duration". Nothing is written to the
//! library: zips are only opened for reading, and the test refuses to run if the spool dir is inside the library.
//! Set `VC_SMOKE_NO_SPOOL=1` to skip the (slow, ~30 GB of reads on a USB HDD) nested zips.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::grouping::{self, Ancestor, FileGroup};
use super::*;
use crate::audio::{is_junk_path, should_index_path};
use crate::store::{GroupType, TrackKind};

#[derive(Default)]
struct Counts {
    files: usize,
    songs: usize,
    versions: usize,
    take_groups: usize,
    takes: usize,
    singles: usize,
    /// Files whose kind is SFX by an ancestor name.
    sfx_by_name: usize,
    /// Files whose kind the (WAV header) duration decided.
    music_by_duration: usize,
    sfx_by_duration: usize,
    /// Files whose lead is not a WAV (duration not estimated).
    unknown: usize,
}

impl Counts {
    fn add(&mut self, g: &FileGroup, kind: Option<(TrackKind, bool)>) {
        let n = g.members.len();
        self.files += n;
        match g.group_type {
            GroupType::Song => {
                self.songs += 1;
                self.versions += n - 1;
            }
            GroupType::Takes => {
                self.take_groups += 1;
                self.takes += n;
            }
            GroupType::Single => self.singles += 1,
        }
        match kind {
            Some((_, true)) => self.sfx_by_name += n,
            Some((TrackKind::Music, false)) => self.music_by_duration += n,
            Some((TrackKind::Sfx, false)) => self.sfx_by_duration += n,
            None => self.unknown += n,
        }
    }

    fn print(&self, label: &str) {
        println!(
            "{label}: {} audio files -> {} songs (+{} versions), {} take groups ({} takes), {} singles; kind: {} SFX by \
             name, {} Music by duration, {} SFX by duration, {} unknown duration (not WAV)",
            self.files,
            self.songs,
            self.versions,
            self.take_groups,
            self.takes,
            self.singles,
            self.sfx_by_name,
            self.music_by_duration,
            self.sfx_by_duration,
            self.unknown,
        );
    }
}

/// Per pack name: files, and the containers (on-disk zip or loose top folders) they came from.
#[derive(Default)]
struct Packs(BTreeMap<String, (usize, BTreeSet<String>)>);

impl Packs {
    fn add(&mut self, pack: &str, files: usize, container: &str) {
        let e = self.0.entry(pack.to_owned()).or_default();
        e.0 += files;
        e.1.insert(container.to_owned());
    }
}

/// Duration of a WAV from its first bytes (`fmt ` byte rate and `data` size, or `total` for a streamed header).
fn wav_secs(head: &[u8], total: u64) -> Option<f64> {
    let u32_at = |i: usize| -> Option<u32> {
        Some(u32::from_le_bytes(head.get(i..i + 4)?.try_into().ok()?))
    };
    if head.get(..4)? != b"RIFF" || head.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut pos, mut byte_rate) = (12usize, None);
    while pos + 8 <= head.len() {
        let id = head.get(pos..pos + 4)?;
        let len = u32_at(pos + 4)?;
        if id == b"fmt " {
            byte_rate = u32_at(pos + 16);
        } else if id == b"data" {
            let data = if len == 0 || len == u32::MAX {
                total.saturating_sub(pos as u64 + 8)
            } else {
                u64::from(len)
            };
            let rate = byte_rate.filter(|&r| r > 0)?;
            return Some(data as f64 / f64::from(rate));
        }
        pos += 8 + len as usize + (len as usize & 1);
    }
    None
}

fn head_of(mut r: impl Read) -> Vec<u8> {
    let mut buf = vec![0u8; 64 << 10];
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    buf.truncate(n);
    buf
}

/// Kind of a group: `(kind, decided by name)`, `None` if the duration was needed but unknown.
fn kind_of(
    ancestors: &[Ancestor<'_>],
    secs: impl FnOnce() -> Option<f64>,
) -> Option<(TrackKind, bool)> {
    if ancestors.iter().any(|a| grouping::pack_is_sfx(a.name())) {
        return Some((TrackKind::Sfx, true));
    }
    secs().map(|s| (grouping::kind_for(ancestors, s), false))
}

fn walk(dir: &Path, zips: &mut Vec<PathBuf>, loose: &mut Vec<PathBuf>, junk: &mut usize) {
    let Ok(rd) = fs::read_dir(dir) else {
        println!("unreadable dir {}", dir.display());
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk(&p, zips, loose, junk);
        } else if ft.is_file() {
            let s = p.to_string_lossy();
            if is_junk_path(&s) {
                *junk += 1;
            } else if is_zip_path(&s) {
                zips.push(p);
            } else if should_index_path(&p) {
                loose.push(p);
            }
        }
    }
}

/// Groups the audio of one container. `outer` is the zip path(s) above the entries, outermost first (relative to the
/// library root, then inner zip entry paths).
#[allow(clippy::too_many_arguments)]
fn group_container<R: Read + std::io::Seek>(
    reader: &mut ZipReader<R>,
    entries: &[ZipEntry],
    outer: &[&str],
    root_name: &str,
    container: &str,
    counts: &mut Counts,
    packs: &mut Packs,
) {
    let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
    for g in grouping::group_paths(&paths) {
        let lead = &entries[g.lead().index];
        let mut parts = outer.to_vec();
        parts.push(&lead.path);
        let ancestors = grouping::ancestors(&parts);
        let pack = grouping::pack_of(&ancestors, g.group_type == GroupType::Song, root_name);
        let kind = kind_of(&ancestors, || {
            let head = head_of(reader.open_entry(lead).ok()?);
            wav_secs(&head, lead.size)
        });
        packs.add(&pack, g.members.len(), container);
        counts.add(&g, kind);
    }
}

#[test]
#[ignore = "needs the owner's library; run with VC_SMOKE_LIBRARY set"]
fn smoke_real_library() {
    let Some(lib) = std::env::var_os("VC_SMOKE_LIBRARY").map(PathBuf::from) else {
        println!("VC_SMOKE_LIBRARY not set; skipping");
        return;
    };
    let spool_root = tempfile::tempdir().unwrap();
    let lib_canon = fs::canonicalize(&lib).unwrap();
    let spool_canon = fs::canonicalize(spool_root.path()).unwrap();
    assert!(
        !spool_canon.starts_with(&lib_canon),
        "spool dir must not be inside the library"
    );
    let spool = Spool::new(spool_root.path().join("spool"));
    let no_spool = std::env::var_os("VC_SMOKE_NO_SPOOL").is_some();
    let root_name = lib
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let t = Instant::now();
    let (mut zips, mut loose, mut loose_junk) = (Vec::new(), Vec::new(), 0usize);
    walk(&lib, &mut zips, &mut loose, &mut loose_junk);
    zips.sort();
    println!(
        "walk: {} zips, {} loose audio files, {} loose junk files ({:.2?})",
        zips.len(),
        loose.len(),
        loose_junk,
        t.elapsed()
    );

    let mut zip_counts = Counts::default();
    let mut nested_counts = Counts::default();
    let mut packs = Packs::default();
    let mut identities = HashSet::new();
    let (mut entries_total, mut junk, mut other, mut encrypted, mut unsupported) = (0, 0, 0, 0, 0);
    let (mut inner_total, mut too_deep, mut zip_errors, mut suspicious) = (0, 0, 0, 0);
    let mut list_time = Duration::ZERO;
    let mut spool_time = Duration::ZERO;
    let mut spooled_bytes = 0u64;
    let mut methods: BTreeMap<String, usize> = BTreeMap::new();
    let mut tally = |listing: &ZipListing, entries_total: &mut usize| {
        for e in &listing.entries {
            *entries_total += 1;
            *methods.entry(e.compression.clone()).or_default() += 1;
            encrypted += usize::from(e.encrypted);
            unsupported += usize::from(!e.compression_supported);
            suspicious += usize::from(matches!(
                e.skip_error(),
                Some(ArchiveError::SuspiciousRatio { .. })
            ));
        }
    };

    for zip in &zips {
        let t = Instant::now();
        let reader = match ZipReader::open(zip) {
            Ok(r) => r,
            Err(e) => {
                zip_errors += 1;
                println!("ERROR {}: {e}", zip.display());
                continue;
            }
        };
        let listing = match reader.list() {
            Ok(l) => l,
            Err(e) => {
                zip_errors += 1;
                println!("ERROR {}: {e}", zip.display());
                continue;
            }
        };
        list_time += t.elapsed();
        let mut reader = reader;
        let rel = zip
            .strip_prefix(&lib)
            .unwrap_or(zip)
            .to_string_lossy()
            .into_owned();
        junk += listing.junk;
        other += listing.other;
        tally(&listing, &mut entries_total);
        let audio: Vec<ZipEntry> = listing.audio().cloned().collect();
        identities.extend(audio.iter().map(ZipEntry::identity));
        group_container(
            &mut reader,
            &audio,
            &[&rel],
            &root_name,
            &rel,
            &mut zip_counts,
            &mut packs,
        );

        for inner in listing.inner_zips().cloned().collect::<Vec<_>>() {
            inner_total += 1;
            if no_spool {
                continue;
            }
            let t = Instant::now();
            let mut spooled = match spool.spool(&mut reader, &inner, &mut |_| {}) {
                Ok(s) => s,
                Err(e) => {
                    zip_errors += 1;
                    println!("ERROR {} > {}: {e}", zip.display(), inner.path);
                    continue;
                }
            };
            spool_time += t.elapsed();
            spooled_bytes += inner.size;
            let inner_listing = match spooled.reader().list() {
                Ok(l) => l,
                Err(e) => {
                    zip_errors += 1;
                    println!("ERROR {} > {}: {e}", zip.display(), inner.path);
                    continue;
                }
            };
            junk += inner_listing.junk;
            other += inner_listing.other;
            too_deep += inner_listing.inner_zips().count();
            tally(&inner_listing, &mut entries_total);
            let inner_audio: Vec<ZipEntry> = inner_listing.audio().cloned().collect();
            identities.extend(inner_audio.iter().map(ZipEntry::identity));
            let container = format!("{rel} > {}", inner.path);
            group_container(
                spooled.reader(),
                &inner_audio,
                &[&rel, &inner.path],
                &root_name,
                &container,
                &mut nested_counts,
                &mut packs,
            );
            println!(
                "  nested {container} ({} MiB, {} audio, {:.1?})",
                inner.size >> 20,
                inner_audio.len(),
                t.elapsed()
            );
        }
    }

    // Loose files: grouped per folder, paths relative to the library root.
    let rel_loose: Vec<String> = loose
        .iter()
        .map(|p| {
            p.strip_prefix(&lib)
                .unwrap_or(p)
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let rel_refs: Vec<&str> = rel_loose.iter().map(String::as_str).collect();
    let mut loose_counts = Counts::default();
    for g in grouping::group_paths(&rel_refs) {
        let i = g.lead().index;
        let ancestors = grouping::ancestors(&[rel_refs[i]]);
        let pack = grouping::pack_of(&ancestors, g.group_type == GroupType::Song, &root_name);
        let kind = kind_of(&ancestors, || {
            let size = fs::metadata(&loose[i]).ok()?.len();
            wav_secs(&head_of(File::open(&loose[i]).ok()?), size)
        });
        // Container: the first two folders (`Extracted\<Pack>`), enough to tell packs apart.
        let container: Vec<&str> = rel_refs[i].split(['\\', '/']).collect();
        let container = container[..container.len().saturating_sub(1).min(2)].join("\\");
        packs.add(&pack, g.members.len(), &format!("loose {container}"));
        loose_counts.add(&g, kind);
    }

    println!("---");
    println!(
        "zips: {} on disk ({} failed), listing all central directories took {:.2?}",
        zips.len(),
        zip_errors,
        list_time
    );
    println!(
        "inner zips: {inner_total} (spooled {} MiB in {:.1?}{}); zips inside inner zips (too deep, skipped): {too_deep}",
        spooled_bytes >> 20,
        spool_time,
        if no_spool { ", spooling disabled" } else { "" }
    );
    println!(
        "entries listed: {entries_total} (audio + inner zips); junk ignored in zips: {junk}; other non-audio ignored: {other}; \
         encrypted: {encrypted}; unsupported compression: {unsupported}; suspicious ratio: {suspicious}; methods: {methods:?}"
    );
    println!(
        "distinct audio content in zips by (size, crc32): {}",
        identities.len()
    );
    zip_counts.print("on-disk zip entries");
    nested_counts.print("nested zip entries");
    loose_counts.print("loose files");
    println!("distinct pack names: {}", packs.0.len());
    for (pack, (files, containers)) in &packs.0 {
        println!(
            "  pack: {pack} [{files} files, SFX name: {}]",
            grouping::pack_is_sfx(pack)
        );
        for c in containers {
            println!("      from {c}");
        }
    }
    assert!(
        fs::read_dir(spool.dir()).map(|d| d.count()).unwrap_or(0) == 0,
        "spool must be empty after the run"
    );
}

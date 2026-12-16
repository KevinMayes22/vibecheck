//! Read-only smoke test against a real library (the owner's `E:\Ovani Music`). Ignored by default:
//!
//! ```text
//! set VC_SMOKE_LIBRARY=E:\Ovani Music
//! cargo test -p vc-core --release archive::smoke -- --ignored --nocapture
//! ```
//!
//! It lists every zip (and spools every inner zip into a temp dir on the internal drive, never next to the library),
//! walks loose files, applies the grouping rules and prints counts. Nothing is written to the library: zips are only
//! opened for reading, and the test refuses to run if the spool dir is inside the library.
//! Set `VC_SMOKE_NO_SPOOL=1` to skip the (slow, ~30 GB of reads on a USB HDD) nested zips.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::grouping::{self, FileGroup};
use super::*;
use crate::audio::{is_junk_path, should_index_path};
use crate::store::GroupType;

#[derive(Default)]
struct Counts {
    files: usize,
    songs: usize,
    versions: usize,
    take_groups: usize,
    takes: usize,
    singles: usize,
    sfx_by_pack: usize,
    /// Files whose container name says SFX but whose (literal) pack name does not.
    sfx_container_pack_not_sfx: usize,
}

impl Counts {
    fn add(&mut self, groups: &[FileGroup], packs: &[String], container_sfx: bool) {
        for (g, pack) in groups.iter().zip(packs) {
            self.files += g.members.len();
            match g.group_type {
                GroupType::Song => {
                    self.songs += 1;
                    self.versions += g.members.len() - 1;
                }
                GroupType::Takes => {
                    self.take_groups += 1;
                    self.takes += g.members.len();
                }
                GroupType::Single => self.singles += 1,
            }
            if grouping::pack_is_sfx(pack) {
                self.sfx_by_pack += g.members.len();
            } else if container_sfx {
                self.sfx_container_pack_not_sfx += g.members.len();
            }
        }
    }

    fn print(&self, label: &str) {
        println!(
            "{label}: {} audio files -> {} songs (+{} versions), {} take groups ({} takes), {} singles; \
             {} files in SFX-named packs; {} files from SFX-named zips/folders whose literal pack is not SFX-named",
            self.files,
            self.songs,
            self.versions,
            self.take_groups,
            self.takes,
            self.singles,
            self.sfx_by_pack,
            self.sfx_container_pack_not_sfx
        );
    }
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

fn group_container(
    entries: &[ZipEntry],
    fallback: &str,
    container_sfx: bool,
    counts: &mut Counts,
    packs: &mut BTreeSet<String>,
) {
    let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
    let groups = grouping::group_paths(&paths);
    let names: Vec<String> = groups
        .iter()
        .map(|g| {
            grouping::pack_for_path(
                paths[g.lead().index],
                g.group_type == GroupType::Song,
                fallback,
            )
        })
        .collect();
    packs.extend(names.iter().cloned());
    counts.add(&groups, &names, container_sfx);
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
    let mut packs = BTreeSet::new();
    let mut identities = HashSet::new();
    let (mut entries_total, mut junk, mut other, mut encrypted, mut unsupported) = (0, 0, 0, 0, 0);
    let (mut inner_total, mut too_deep, mut zip_errors) = (0, 0, 0);
    let mut list_time = Duration::ZERO;
    let mut spool_time = Duration::ZERO;
    let mut spooled_bytes = 0u64;
    let mut methods: BTreeMap<String, usize> = BTreeMap::new();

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
        let zip_name = zip.file_name().unwrap().to_string_lossy().into_owned();
        let rel = zip
            .strip_prefix(&lib)
            .unwrap_or(zip)
            .to_string_lossy()
            .into_owned();
        let container_sfx = rel.split(['\\', '/']).any(grouping::pack_is_sfx);
        junk += listing.junk;
        other += listing.other;
        let audio: Vec<ZipEntry> = listing.audio().cloned().collect();
        for e in &listing.entries {
            entries_total += 1;
            *methods.entry(e.compression.clone()).or_default() += 1;
            encrypted += usize::from(e.encrypted);
            unsupported += usize::from(!e.compression_supported);
        }
        identities.extend(audio.iter().map(ZipEntry::identity));
        group_container(
            &audio,
            &zip_name,
            container_sfx,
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
            let inner_audio: Vec<ZipEntry> = inner_listing.audio().cloned().collect();
            for e in &inner_listing.entries {
                entries_total += 1;
                *methods.entry(e.compression.clone()).or_default() += 1;
                encrypted += usize::from(e.encrypted);
                unsupported += usize::from(!e.compression_supported);
            }
            identities.extend(inner_audio.iter().map(ZipEntry::identity));
            let inner_sfx = container_sfx || grouping::pack_is_sfx(&inner.path);
            group_container(
                &inner_audio,
                &zip_name,
                inner_sfx,
                &mut nested_counts,
                &mut packs,
            );
            println!(
                "  nested {} > {} ({} MiB, {} audio, {:.1?})",
                zip_name,
                inner.path,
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
    let loose_groups = grouping::group_paths(&rel_refs);
    let root_name = lib
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let loose_packs: Vec<String> = loose_groups
        .iter()
        .map(|g| {
            grouping::pack_for_path(
                rel_refs[g.lead().index],
                g.group_type == GroupType::Song,
                &root_name,
            )
        })
        .collect();
    let mut loose_counts = Counts::default();
    // Per group: does any folder above the file say SFX?
    for (g, pack) in loose_groups.iter().zip(&loose_packs) {
        let sfx_path = rel_refs[g.lead().index]
            .split(['\\', '/'])
            .any(grouping::pack_is_sfx);
        loose_counts.add(
            std::slice::from_ref(g),
            std::slice::from_ref(pack),
            sfx_path,
        );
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
         encrypted: {encrypted}; unsupported compression: {unsupported}; methods: {methods:?}"
    );
    println!(
        "distinct audio content in zips by (size, crc32): {}",
        identities.len()
    );
    zip_counts.print("on-disk zip entries");
    nested_counts.print("nested zip entries");
    loose_counts.print("loose files");
    println!("distinct pack names from zips: {}", packs.len());
    for p in packs.iter().take(400) {
        println!("  pack: {p}");
    }
    assert!(
        fs::read_dir(spool.dir()).map(|d| d.count()).unwrap_or(0) == 0,
        "spool must be empty after the run"
    );
}

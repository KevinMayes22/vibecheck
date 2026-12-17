//! Synthetic-vector tests. A window vector `w(a)` has cosine `a` with the query `e0`, so expected scores are exact
//! up to float16 rounding.

use std::collections::HashSet;

use half::f16;

use super::matrix::Matrix;
use super::*;
use crate::store::{
    AudioSpec, EmbeddingMatrix, GroupMemberSpec, GroupSpec, LocationSource, RootId, Store, VolumeId,
};

const MODEL: &str = "m";
const TOL: f32 = 2e-3;

/// Unit vector with cosine `a` to `e0`; the rest of its length goes to dimension `1 + salt` (salt < 500).
fn w(a: f32, salt: usize) -> Vec<f32> {
    let mut v = vec![0.0; EMBEDDING_DIM];
    v[0] = a;
    v[1 + salt] = (1.0 - a * a).max(0.0).sqrt();
    v
}

fn e0() -> QueryVector {
    let mut v = vec![0.0; EMBEDDING_DIM];
    v[0] = 1.0;
    QueryVector::new(v).unwrap()
}

struct Lib {
    store: Store,
    vol: VolumeId,
    root: RootId,
    next: i64,
    salt: usize,
}

impl Lib {
    fn new() -> Self {
        let store = Store::open_in_memory().unwrap();
        let vol = store.upsert_volume("{vol-a}", None, "Drive A", 1).unwrap();
        let root = store
            .add_root(vol, "Music", "E:\\Music", 1)
            .unwrap()
            .root_id;
        Self {
            store,
            vol,
            root,
            next: 1,
            salt: 0,
        }
    }

    fn add_root(&self, guid: &str, rel: &str) -> RootId {
        let vol = self.store.upsert_volume(guid, None, guid, 1).unwrap();
        self.store.add_root(vol, rel, rel, 1).unwrap().root_id
    }

    /// Audio with one loose location in `root`, duration `dur` and windows with cosines `cos` (10 s apart).
    fn audio_in(&mut self, root: RootId, dur: f64, cos: &[f32], title: Option<&str>) -> AudioId {
        let n = self.next;
        self.next += 1;
        let gen_ = self.store.begin_generation().unwrap();
        let (id, _) = self
            .store
            .record_track(
                &AudioSpec {
                    size: 1000 + n,
                    crc32: n as u32,
                    duration_sec: Some(dur),
                    title: title.map(str::to_owned),
                    ..AudioSpec::default()
                },
                root,
                &LocationSource::Loose {
                    rel_path: format!("f{n}.wav"),
                },
                1,
                1,
                gen_,
            )
            .unwrap();
        let windows: Vec<_> = cos
            .iter()
            .enumerate()
            .map(|(i, &a)| {
                self.salt = (self.salt + 1) % 400;
                WindowEmbedding::from_f32(i as f32 * 10.0, &w(a, self.salt))
            })
            .collect();
        if !windows.is_empty() {
            self.store.replace_embeddings(id, MODEL, &windows).unwrap();
        }
        id
    }

    fn audio(&mut self, dur: f64, cos: &[f32]) -> AudioId {
        let root = self.root;
        self.audio_in(root, dur, cos, None)
    }

    fn group(
        &self,
        t: GroupType,
        pack: &str,
        name: &str,
        kind: TrackKind,
        main: Option<AudioId>,
        members: &[(AudioId, &str, bool)],
    ) -> GroupId {
        self.store
            .upsert_group(&GroupSpec {
                group_type: t,
                pack: pack.into(),
                name: name.into(),
                kind,
                main_audio_id: main,
                source: None,
                members: members
                    .iter()
                    .enumerate()
                    .map(|(i, (a, l, e))| GroupMemberSpec {
                        audio_id: *a,
                        label: (*l).into(),
                        sort: i as i64,
                        embedded: *e,
                    })
                    .collect(),
            })
            .unwrap()
    }

    fn single(&mut self, name: &str, cos: &[f32]) -> (GroupId, AudioId) {
        let a = self.audio(20.0, cos);
        (self.single_of(a, "Pack", name, TrackKind::Music), a)
    }

    fn single_of(&self, a: AudioId, pack: &str, name: &str, kind: TrackKind) -> GroupId {
        self.group(
            GroupType::Single,
            pack,
            name,
            kind,
            None,
            &[(a, name, true)],
        )
    }

    fn index(&self) -> SearchIndex {
        SearchIndex::load(&self.store, MODEL, WindowConfig::default()).unwrap()
    }

    fn online(&self) -> HashSet<RootId> {
        let _ = self.vol;
        HashSet::from([self.root])
    }

    fn opts(&self) -> SearchOptions {
        SearchOptions {
            online_roots: self.online(),
            ..SearchOptions::default()
        }
    }

    fn opts_with(&self, filters: Filters) -> SearchOptions {
        SearchOptions {
            filters,
            ..self.opts()
        }
    }
}

fn names(r: &SearchResults) -> Vec<&str> {
    r.rows.iter().map(|r| r.name.as_str()).collect()
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < TOL
}

#[test]
fn max_sim_ranks_by_best_window_and_keeps_its_start() {
    let mut lib = Lib::new();
    lib.single("peaky", &[0.2, 0.9, 0.1]);
    lib.single("flat", &[0.8, 0.8, 0.8]);
    let r = lib.index().search(&e0(), &lib.opts());
    assert_eq!(names(&r), ["peaky", "flat"]);
    assert!(close(r.rows[0].cosine, 0.9));
    assert!(close(r.rows[0].mean_cosine, 0.4));
    assert_eq!(r.rows[0].best_start_sec, 10.0);
    assert_eq!(r.rows[0].rank, 1);
    assert_eq!(r.rows[1].rank, 2);
}

#[test]
fn mean_breaks_ties_then_group_id() {
    let mut lib = Lib::new();
    let (first, _) = lib.single("low-mean", &[0.9, 0.1]);
    lib.single("high-mean", &[0.9, 0.5]);
    let (twin, _) = lib.single("low-mean-twin", &[0.9, 0.1]);
    let r = lib.index().search(&e0(), &lib.opts());
    assert_eq!(names(&r), ["high-mean", "low-mean", "low-mean-twin"]);
    assert!(first < twin);
}

#[test]
fn song_row_ranks_by_main_only() {
    let mut lib = Lib::new();
    let main = lib.audio(120.0, &[0.3, 0.2]);
    // A version that (wrongly) has vectors: it must never rank.
    let version = lib.audio(120.0, &[0.99]);
    let song = lib.group(
        GroupType::Song,
        "Ovani Pack",
        "Song",
        TrackKind::Music,
        Some(main),
        &[(main, "Main", true), (version, "Intensity 1", false)],
    );
    lib.single("other", &[0.5]);
    let r = lib.index().search(&e0(), &lib.opts());
    assert_eq!(names(&r), ["other", "Song"]);
    let row = &r.rows[1];
    assert_eq!(row.group_id, song);
    assert_eq!(row.audio_id, main);
    assert_eq!(row.label, "Main");
    assert!(close(row.cosine, 0.3));
    assert_eq!(row.members.len(), 2);
    assert!(row.members[0].is_best && row.members[0].embedded);
    assert!(!row.members[1].embedded && row.members[1].cosine.is_none());
}

#[test]
fn take_group_ranks_by_best_take_and_reports_it() {
    let mut lib = Lib::new();
    let a = lib.audio(3.0, &[0.2]);
    let b = lib.audio(3.0, &[0.7]);
    let c = lib.audio(3.0, &[0.4]);
    let g = lib.group(
        GroupType::Takes,
        "SFX Pack",
        "Sword Combo",
        TrackKind::Sfx,
        None,
        &[(a, "A", true), (b, "B", true), (c, "C", true)],
    );
    lib.single("mid", &[0.5]);
    let r = lib.index().search(&e0(), &lib.opts());
    assert_eq!(names(&r), ["Sword Combo", "mid"]);
    let row = &r.rows[0];
    assert_eq!(
        (row.group_id, row.audio_id, row.label.as_str()),
        (g, b, "B")
    );
    assert_eq!(row.group_type, GroupType::Takes);
    let best: Vec<bool> = row.members.iter().map(|m| m.is_best).collect();
    assert_eq!(best, [false, true, false]);
    assert!(close(row.members[0].cosine.unwrap(), 0.2));
    assert_eq!(r.rows.len(), 2, "takes are one row, not three");
}

#[test]
fn audio_outside_groups_never_ranks() {
    let mut lib = Lib::new();
    lib.audio(20.0, &[0.9]);
    lib.single("grouped", &[0.1]);
    let r = lib.index().search(&e0(), &lib.opts());
    assert_eq!(names(&r), ["grouped"]);
}

#[test]
fn pack_and_kind_filters_with_override() {
    let mut lib = Lib::new();
    let a = lib.audio(60.0, &[0.9]);
    lib.single_of(a, "Ovani Pack", "music", TrackKind::Music);
    let b = lib.audio(2.0, &[0.8]);
    lib.single_of(b, "Whoosh Pack", "sfx", TrackKind::Sfx);
    let c = lib.audio(40.0, &[0.7]);
    lib.single_of(c, "Ambience Pack", "ambience", TrackKind::Music);
    lib.store
        .set_pack_override("Ambience Pack", TrackKind::Sfx)
        .unwrap();
    let idx = lib.index();
    let run = |f: Filters| names(&idx.search(&e0(), &lib.opts_with(f))).join(",");
    assert_eq!(run(Filters::default()), "music,sfx,ambience");
    let kind = |kind| Filters {
        kind,
        ..Filters::default()
    };
    assert_eq!(run(kind(KindFilter::Music)), "music");
    assert_eq!(run(kind(KindFilter::Sfx)), "sfx,ambience");
    let packs = Filters {
        packs: Some(HashSet::from([
            "Whoosh Pack".to_owned(),
            "Ovani Pack".to_owned(),
        ])),
        ..Filters::default()
    };
    assert_eq!(run(packs), "music,sfx");
}

#[test]
fn online_flag_and_online_only_filter() {
    let mut lib = Lib::new();
    let offline_root = lib.add_root("{vol-b}", "Offline");
    let off = lib.audio_in(offline_root, 20.0, &[0.9], None);
    lib.single_of(off, "P", "offline", TrackKind::Music);
    lib.single("online", &[0.5]);
    // A take group whose best take is offline: with online-only it is represented by its best online take.
    let t_off = lib.audio_in(offline_root, 3.0, &[0.8], None);
    let t_on = lib.audio(3.0, &[0.3]);
    lib.group(
        GroupType::Takes,
        "P",
        "takes",
        TrackKind::Sfx,
        None,
        &[(t_off, "A", true), (t_on, "B", true)],
    );
    let idx = lib.index();

    let all = idx.search(&e0(), &lib.opts());
    assert_eq!(names(&all), ["offline", "takes", "online"]);
    let online: Vec<bool> = all.rows.iter().map(|r| r.online).collect();
    assert_eq!(online, [false, false, true]);
    assert!(all.rows[1].members[1].online);

    let only = idx.search(
        &e0(),
        &lib.opts_with(Filters {
            online_only: true,
            ..Filters::default()
        }),
    );
    assert_eq!(names(&only), ["online", "takes"]);
    assert_eq!(only.rows[1].audio_id, t_on);
    assert!(only.rows.iter().all(|r| r.online));
}

#[test]
fn audio_with_a_location_on_any_online_root_is_online() {
    let mut lib = Lib::new();
    let offline_root = lib.add_root("{vol-b}", "Offline");
    let a = lib.audio_in(offline_root, 20.0, &[0.9], None);
    let gen_ = lib.store.begin_generation().unwrap();
    lib.store
        .upsert_location(
            a,
            lib.root,
            &LocationSource::Loose {
                rel_path: "copy.wav".into(),
            },
            1,
            1,
            gen_,
        )
        .unwrap();
    lib.single_of(a, "P", "dup", TrackKind::Music);
    let r = lib.index().search(&e0(), &lib.opts());
    assert!(r.rows[0].online);
}

#[test]
fn duration_root_and_tag_text_filters() {
    let mut lib = Lib::new();
    let other_root = lib.add_root("{vol-b}", "Other");
    let a = lib.audio_in(lib.root, 5.0, &[0.9], Some("Rainy Graveyard"));
    lib.single_of(a, "P", "short", TrackKind::Sfx);
    let b = lib.audio_in(other_root, 90.0, &[0.8], None);
    lib.single_of(b, "P", "Long Boss Battle", TrackKind::Music);
    let idx = lib.index();
    let run = |f: Filters| names(&idx.search(&e0(), &lib.opts_with(f))).join(",");
    assert_eq!(
        run(Filters {
            min_duration_sec: Some(30.0),
            ..Filters::default()
        }),
        "Long Boss Battle"
    );
    assert_eq!(
        run(Filters {
            max_duration_sec: Some(30.0),
            ..Filters::default()
        }),
        "short"
    );
    assert_eq!(
        run(Filters {
            roots: Some(HashSet::from([other_root])),
            ..Filters::default()
        }),
        "Long Boss Battle"
    );
    let text = |t: &str| Filters {
        text: Some(t.into()),
        ..Filters::default()
    };
    assert_eq!(
        run(text("graveyard")),
        "short",
        "title tag, case-insensitive"
    );
    assert_eq!(
        run(text("boss  battle")),
        "Long Boss Battle",
        "row name, all terms"
    );
    assert_eq!(run(text("boss graveyard")), "", "every term must match");
    assert_eq!(
        run(text("   ")),
        "short,Long Boss Battle",
        "blank = no filter"
    );
}

#[test]
fn relative_percent_is_min_max_over_returned_rows() {
    let mut lib = Lib::new();
    lib.single("a", &[0.9]);
    lib.single("b", &[0.5]);
    lib.single("c", &[0.1]);
    lib.single("d", &[0.05]);
    let idx = lib.index();
    let r = idx.search(
        &e0(),
        &SearchOptions {
            top_k: 3,
            ..lib.opts()
        },
    );
    let pct: Vec<f32> = r.rows.iter().map(|r| r.match_percent).collect();
    assert_eq!(pct.len(), 3);
    assert!(close(pct[0], 100.0) && (pct[1] - 50.0).abs() < 0.5 && close(pct[2], 0.0));
    assert!(close(r.rows[2].cosine, 0.1), "raw cosine kept");

    let one = idx.search(
        &e0(),
        &SearchOptions {
            top_k: 1,
            ..lib.opts()
        },
    );
    assert_eq!(one.rows[0].match_percent, 100.0);
    assert!(close(one.scale.unwrap().max, 0.9));
}

#[test]
fn empty_index_returns_no_rows() {
    let lib = Lib::new();
    let r = lib.index().search(&e0(), &lib.opts());
    assert!(r.rows.is_empty() && r.scale.is_none());
}

#[test]
fn more_like_this_excludes_self() {
    let mut lib = Lib::new();
    // Query vectors point along e0 for "seed", so its own row would be the best match.
    let (seed, _) = lib.single("seed", &[0.95, 0.9]);
    lib.single("near", &[0.8]);
    lib.single("far", &[0.1]);
    let idx = lib.index();
    let r = idx.more_like_this(seed, None, &lib.opts()).unwrap();
    assert_eq!(names(&r), ["near", "far"]);
    assert!(matches!(
        idx.more_like_this(GroupId(999), None, &lib.opts()),
        Err(SearchError::UnknownGroup(999))
    ));
}

#[test]
fn more_like_this_uses_the_given_take_and_rejects_versions() {
    let mut lib = Lib::new();
    let a = lib.audio(3.0, &[0.9]);
    let b = lib.audio(3.0, &[-0.9]);
    let g = lib.group(
        GroupType::Takes,
        "P",
        "takes",
        TrackKind::Sfx,
        None,
        &[(a, "A", true), (b, "B", true)],
    );
    let idx = lib.index();
    let qa = idx.more_like_this_query(g, Some(a)).unwrap();
    let qb = idx.more_like_this_query(g, Some(b)).unwrap();
    assert!(qa.as_slice()[0] > 0.85 && qb.as_slice()[0] < -0.85);
    assert_eq!(idx.more_like_this_query(g, None).unwrap(), qa, "first take");

    let main = lib.audio(60.0, &[0.5]);
    let version = lib.audio(60.0, &[]);
    let song = lib.group(
        GroupType::Song,
        "P",
        "song",
        TrackKind::Music,
        Some(main),
        &[(main, "Main", true), (version, "Cut 30", false)],
    );
    let idx = lib.index();
    assert!(matches!(
        idx.more_like_this_query(song, Some(version)),
        Err(SearchError::NoVectors(_))
    ));
    assert!(idx.more_like_this_query(song, None).is_ok());
}

#[test]
fn window_scores_follow_the_result_scale() {
    let mut lib = Lib::new();
    lib.single("top", &[0.9]);
    lib.single("bottom", &[0.1]);
    // 25 s track with windows stored at 0, 10 and 20 s.
    let long = lib.audio(25.0, &[0.5, 1.0, 0.0]);
    lib.single_of(long, "P", "long", TrackKind::Music);
    let short = lib.audio(8.0, &[0.3]);
    lib.single_of(short, "P", "short", TrackKind::Sfx);
    let idx = lib.index();
    let r = idx.search(
        &e0(),
        &SearchOptions {
            top_k: 2,
            ..lib.opts()
        },
    );
    assert_eq!(names(&r), ["long", "top"]);
    let scale = r.scale.unwrap();
    assert!(close(scale.min, 0.9) && close(scale.max, 1.0));

    let ws = idx.window_scores(long, &r.query, r.scale).unwrap();
    assert_eq!(ws.len(), 3);
    assert_eq!((ws[1].start_sec, ws[1].len_sec), (10.0, 10.0));
    assert!(close(ws[0].s, 0.0), "below the range clamps to 0");
    assert!(close(ws[1].s, 1.0));
    assert!(close(ws[0].cosine, 0.5));
    // Stored start 20 s on a 25 s track: the length is cut to what remains.
    assert_eq!(ws[2].start_sec, 20.0);
    assert_eq!(ws[2].len_sec, 5.0);

    let ws = idx.window_scores(short, &r.query, r.scale).unwrap();
    assert_eq!(ws.len(), 1);
    assert_eq!((ws[0].start_sec, ws[0].len_sec), (0.0, 8.0), "whole clip");
    assert_eq!(ws[0].s, 0.0);

    assert!(idx.window_scores(AudioId(999), &r.query, r.scale).is_none());
    // No result set: the track's own range.
    let own = idx.window_scores(long, &r.query, None).unwrap();
    assert!(close(own[0].s, 0.5) && close(own[1].s, 1.0) && close(own[2].s, 0.0));
}

#[test]
fn match_scale_flat_and_clamped() {
    let flat = MatchScale { min: 0.4, max: 0.4 };
    assert_eq!(flat.s(0.4), 1.0);
    assert_eq!(flat.s(0.5), 1.0);
    assert_eq!(flat.s(0.3), 0.0);
    let s = MatchScale { min: 0.2, max: 0.6 };
    assert_eq!(s.s(0.0), 0.0);
    assert_eq!(s.s(1.0), 1.0);
    assert!(close(s.percent(0.4), 50.0));
    assert_eq!(MatchScale::from_cosines([]), None);
}

#[test]
fn incremental_updates_without_rebuild() {
    let mut lib = Lib::new();
    lib.single("old", &[0.5]);
    let mut idx = lib.index();
    assert_eq!(idx.window_count(), 1);

    // The writer commits a new track, then tells the index.
    let a = lib.audio(20.0, &[0.9, 0.2]);
    let g = lib.single_of(a, "P", "new", TrackKind::Music);
    let windows = lib.store.embedding_windows(a, MODEL).unwrap();
    idx.set_vectors(a, &windows).unwrap();
    assert_eq!(
        names(&idx.search(&e0(), &lib.opts())),
        ["old"],
        "not in the catalog yet"
    );
    idx.refresh_audio(&lib.store, &[a]).unwrap();
    assert_eq!(names(&idx.search(&e0(), &lib.opts())), ["new", "old"]);
    assert_eq!(idx.window_count(), 3);

    // Re-embedding replaces the rows.
    let low = [WindowEmbedding::from_f32(0.0, &w(0.1, 7))];
    idx.set_vectors(a, &low).unwrap();
    assert_eq!(names(&idx.search(&e0(), &lib.opts())), ["old", "new"]);
    assert_eq!(idx.window_count(), 2);

    // Garbage collection removes audio and its group.
    let loc = lib.store.locations_for_audio(a).unwrap()[0].id;
    let report = lib.store.remove_location(loc).unwrap();
    assert_eq!(report.audio_ids, [a]);
    assert_eq!(report.group_ids, [g]);
    idx.apply_gc(&lib.store, &report).unwrap();
    assert_eq!(names(&idx.search(&e0(), &lib.opts())), ["old"]);
    assert_eq!(idx.window_count(), 1);

    assert!(matches!(
        idx.set_vectors(
            a,
            &[WindowEmbedding {
                start_sec: 0.0,
                vector: vec![f16::ZERO; 3]
            }]
        ),
        Err(SearchError::InvalidVector(_))
    ));
}

#[test]
fn demoted_song_is_searchable_after_gc() {
    let mut lib = Lib::new();
    let main = lib.audio(60.0, &[0.2]);
    let version = lib.audio(60.0, &[]);
    let song = lib.group(
        GroupType::Song,
        "P",
        "song",
        TrackKind::Music,
        Some(main),
        &[(main, "Main", true), (version, "Intensity 1", false)],
    );
    let mut idx = lib.index();
    let loc = lib.store.locations_for_audio(main).unwrap()[0].id;
    let report = lib.store.remove_location(loc).unwrap();
    assert_eq!(report.demoted_group_ids, [song]);
    idx.apply_gc(&lib.store, &report).unwrap();
    assert!(
        idx.search(&e0(), &lib.opts()).rows.is_empty(),
        "no vectors yet"
    );
    // The scan embeds the former version.
    let windows = [WindowEmbedding::from_f32(0.0, &w(0.6, 3))];
    lib.store
        .replace_embeddings(version, MODEL, &windows)
        .unwrap();
    idx.set_vectors(version, &windows).unwrap();
    let r = idx.search(&e0(), &lib.opts());
    assert_eq!(r.rows[0].group_id, song);
    assert_eq!(r.rows[0].audio_id, version);
    assert_eq!(r.rows[0].group_type, GroupType::Single);
}

#[test]
fn reload_catalog_picks_up_pack_overrides() {
    let mut lib = Lib::new();
    let a = lib.audio(60.0, &[0.9]);
    lib.single_of(a, "Pack", "x", TrackKind::Music);
    let mut idx = lib.index();
    let sfx = lib.opts_with(Filters {
        kind: KindFilter::Sfx,
        ..Filters::default()
    });
    assert!(idx.search(&e0(), &sfx).rows.is_empty());
    lib.store.set_pack_override("Pack", TrackKind::Sfx).unwrap();
    idx.reload_catalog(&lib.store).unwrap();
    assert_eq!(idx.search(&e0(), &sfx).rows.len(), 1);
}

#[test]
fn query_vector_is_validated_and_normalised() {
    assert!(matches!(
        QueryVector::new(vec![1.0; 3]),
        Err(SearchError::InvalidVector(_))
    ));
    assert!(QueryVector::new(vec![0.0; EMBEDDING_DIM]).is_err());
    let mut nan = vec![0.0; EMBEDDING_DIM];
    nan[0] = f32::NAN;
    assert!(QueryVector::new(nan).is_err());
    let q = QueryVector::new(vec![2.0; EMBEDDING_DIM]).unwrap();
    let norm: f32 = q.as_slice().iter().map(|v| v * v).sum();
    assert!((norm - 1.0).abs() < 1e-5);
}

// ---- matrix internals ------------------------------------------------------------------------------------------

fn h(v: &[f32]) -> Vec<f16> {
    v.iter().map(|&x| f16::from_f32(x)).collect()
}

#[test]
fn matrix_regroups_interleaved_rows() {
    let dim = 4;
    let m = EmbeddingMatrix {
        dim,
        audio_ids: vec![AudioId(2), AudioId(1), AudioId(2), AudioId(1)],
        window_idx: vec![1, 0, 0, 1],
        start_secs: vec![10.0, 0.0, 0.0, 10.0],
        data: h(&[
            0.0, 1.0, 0.0, 0.0, //
            1.0, 0.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ]),
    };
    let mx = Matrix::from_embedding_matrix(m);
    let s2 = mx.span(AudioId(2)).unwrap();
    assert_eq!(s2.len, 2);
    assert_eq!(mx.start_sec(s2.first), 0.0);
    assert_eq!(mx.row(s2.first)[2], f16::ONE, "window 0 of audio 2 first");
    assert_eq!(mx.row(s2.first + 1)[1], f16::ONE);
    let s1 = mx.span(AudioId(1)).unwrap();
    assert_eq!(mx.row(s1.first)[0], f16::ONE);
}

#[test]
fn matrix_keeps_contiguous_rows_in_place() {
    let m = EmbeddingMatrix {
        dim: 2,
        audio_ids: vec![AudioId(5), AudioId(5), AudioId(3)],
        window_idx: vec![0, 1, 0],
        start_secs: vec![0.0, 10.0, 0.0],
        data: h(&[1.0, 0.0, 0.0, 1.0, 1.0, 0.0]),
    };
    let mx = Matrix::from_embedding_matrix(m);
    assert_eq!(mx.span(AudioId(5)).unwrap().first, 0);
    assert_eq!(mx.span(AudioId(3)).unwrap().first, 2);
}

#[test]
fn matrix_compaction_preserves_live_rows_and_scores() {
    let dim = EMBEDDING_DIM;
    let mut mx = Matrix::new(dim);
    let n = 9000;
    for i in 0..n {
        let v = h(&w((i % 100) as f32 / 100.0, i % 300));
        mx.set(AudioId(i as i64), &[(i as f32, v.as_slice())]);
    }
    let q = e0();
    // Remove two thirds: compaction must have run (dead >= 4096 and >= a quarter).
    for i in (0..n).filter(|i| i % 3 != 0) {
        mx.remove(AudioId(i as i64));
    }
    assert!(mx.rows() < n, "compaction ran during the removals");
    assert_eq!(mx.live_rows(), n / 3);
    let check = |mx: &Matrix| {
        let scores = mx.score_all(q.as_slice());
        for i in (0..n).step_by(3) {
            let span = mx.span(AudioId(i as i64)).unwrap();
            assert_eq!(mx.start_sec(span.first), i as f32);
            let want = (i % 100) as f32 / 100.0;
            assert!((scores[span.first] - want).abs() < TOL, "row {i}");
        }
    };
    check(&mx);
    mx.compact();
    assert_eq!(mx.rows(), mx.live_rows());
    check(&mx);
}

#[test]
fn parallel_scoring_matches_scalar() {
    let dim = EMBEDDING_DIM;
    let mut mx = Matrix::new(dim);
    let n = 40_000; // several threads
    for i in 0..n {
        let v = h(&w(((i * 7) % 201) as f32 / 100.0 - 1.0, i % 500));
        mx.set(AudioId(i as i64), &[(0.0, v.as_slice())]);
    }
    let q = e0();
    let scores = mx.score_all(q.as_slice());
    let mut row = vec![0.0f32; dim];
    for i in (0..n).step_by(997) {
        mx.row(i).convert_to_f32_slice(&mut row);
        let want: f32 = row.iter().zip(q.as_slice()).map(|(a, b)| a * b).sum();
        assert!((scores[i] - want).abs() < 1e-5);
    }
}

// ---- fix round 1 ----------------------------------------------------------------------------------------------

/// The incrementally maintained catalog equals a freshly loaded one, and so do the results.
fn assert_matches_fresh(lib: &Lib, idx: &SearchIndex, opts: &SearchOptions) {
    let fresh = lib.index();
    assert_eq!(
        idx.catalog, fresh.catalog,
        "catalog differs from a fresh load"
    );
    assert_eq!(idx.search(&e0(), opts), fresh.search(&e0(), opts));
}

#[test]
fn gc_of_one_take_or_version_leaves_no_ghost_member() {
    let mut lib = Lib::new();
    let t1 = lib.audio(30.0, &[0.9]);
    let t2 = lib.audio(30.0, &[0.5]);
    let takes = lib.group(
        GroupType::Takes,
        "P",
        "takes",
        TrackKind::Music,
        None,
        &[(t1, "A", true), (t2, "B", true)],
    );
    let main = lib.audio(60.0, &[0.7]);
    let version = lib.audio(60.0, &[]);
    lib.group(
        GroupType::Song,
        "P",
        "song",
        TrackKind::Music,
        Some(main),
        &[(main, "Main", true), (version, "Intensity 1", false)],
    );
    let mut idx = lib.index();
    for gone in [t1, version] {
        let loc = lib.store.locations_for_audio(gone).unwrap()[0].id;
        let report = lib.store.remove_location(loc).unwrap();
        assert_eq!(report.audio_ids, [gone]);
        assert!(report.group_ids.is_empty(), "the group survives");
        idx.apply_gc(&lib.store, &report).unwrap();
    }
    let r = idx.search(&e0(), &lib.opts());
    let takes_row = r.rows.iter().find(|r| r.group_id == takes).unwrap();
    assert_eq!(takes_row.members.len(), 1);
    assert_eq!(takes_row.audio_id, t2);
    let song_row = r.rows.iter().find(|r| r.name == "song").unwrap();
    assert_eq!(song_row.members.len(), 1, "the deleted version is gone");
    assert!(
        r.rows
            .iter()
            .flat_map(|r| &r.members)
            .all(|m| m.duration_sec.is_some())
    );
    assert_matches_fresh(&lib, &idx, &lib.opts());

    // The I/O-free removal drops the membership too.
    let mut idx = lib.index();
    idx.remove_audio(&[t2]);
    assert!(
        !idx.catalog.groups.contains_key(&takes),
        "emptied group dropped"
    );
    assert!(!idx.catalog.audio_group.contains_key(&t2));
}

#[test]
fn non_finite_vectors_never_poison_the_scale() {
    let mut lib = Lib::new();
    lib.single("good", &[0.8]);
    lib.single("other", &[0.4, 0.2]);
    let (_, bad) = lib.single("bad", &[0.6]);
    // A corrupt stored row: the store refuses non-finite vectors, so damage the blob directly.
    let mut v = w(0.6, 9);
    lib.store
        .replace_embeddings(
            bad,
            MODEL,
            &[
                WindowEmbedding::from_f32(0.0, &v),
                WindowEmbedding::from_f32(10.0, &w(0.3, 4)),
            ],
        )
        .unwrap();
    v[5] = f32::NAN;
    let blob: Vec<u8> = v
        .iter()
        .flat_map(|x| half::f16::from_f32(*x).to_le_bytes())
        .collect();
    lib.store
        .conn()
        .execute(
            "UPDATE embeddings SET vector = ?1 WHERE audio_id = ?2 AND window_idx = 0",
            rusqlite::params![blob, bad],
        )
        .unwrap();
    let mut idx = lib.index();
    assert_eq!(idx.invalid_windows(), 1);
    assert_eq!(
        idx.window_count(),
        4,
        "the bad row is skipped, its sibling kept"
    );
    let r = idx.search(&e0(), &lib.opts());
    assert_eq!(names(&r), ["good", "other", "bad"]);
    assert!(r.rows.iter().all(|r| r.match_percent.is_finite()));
    assert!(close(r.rows[2].cosine, 0.3));
    assert_eq!(idx.window_scores(bad, &r.query, r.scale).unwrap().len(), 1);

    let nan = [WindowEmbedding::from_f32(0.0, &v)];
    assert!(matches!(
        idx.set_vectors(bad, &nan),
        Err(SearchError::InvalidVector(_))
    ));
    assert_eq!(idx.window_count(), 4, "refused vectors change nothing");
    let inf_start = [WindowEmbedding::from_f32(f32::INFINITY, &w(0.1, 1))];
    assert!(idx.set_vectors(bad, &inf_start).is_err());

    let s = MatchScale::from_cosines([0.2, f32::NAN, 0.6, f32::INFINITY]).unwrap();
    assert_eq!((s.min, s.max), (0.2, 0.6));
    assert_eq!(MatchScale::from_cosines([f32::NAN]), None);
}

#[test]
fn losing_a_location_on_one_root_updates_roots_and_online() {
    let mut lib = Lib::new();
    let other = lib.add_root("{vol-b}", "Other");
    let root = lib.root;
    let a = lib.audio_in(root, 30.0, &[0.9], None);
    let add_location = |lib: &Lib, root: RootId, rel: &str| {
        let gen_ = lib.store.begin_generation().unwrap();
        lib.store
            .upsert_location(
                a,
                root,
                &LocationSource::Loose {
                    rel_path: rel.into(),
                },
                1001,
                1,
                gen_,
            )
            .unwrap();
    };
    add_location(&lib, other, "copy.wav");
    lib.single_of(a, "P", "two-roots", TrackKind::Music);
    let mut idx = lib.index();
    let in_root = |root: RootId| {
        lib.opts_with(Filters {
            roots: Some(HashSet::from([root])),
            ..Filters::default()
        })
    };
    let online_only = lib.opts_with(Filters {
        online_only: true,
        ..Filters::default()
    });
    assert_eq!(idx.search(&e0(), &in_root(root)).rows.len(), 1);
    assert_eq!(idx.search(&e0(), &online_only).rows.len(), 1);

    // Remove the copy in the online root: the audio survives in `other` only (offline).
    let loc = lib
        .store
        .locations_for_audio(a)
        .unwrap()
        .into_iter()
        .find(|l| l.root_id == root)
        .unwrap()
        .id;
    let report = lib.store.remove_location(loc).unwrap();
    assert!(report.audio_ids.is_empty());
    assert_eq!(report.touched_audio_ids, [a]);
    idx.apply_gc(&lib.store, &report).unwrap();
    assert!(idx.search(&e0(), &in_root(root)).rows.is_empty());
    assert_eq!(idx.search(&e0(), &in_root(other)).rows.len(), 1);
    assert!(idx.search(&e0(), &online_only).rows.is_empty());
    let row = &idx.search(&e0(), &lib.opts()).rows[0];
    assert!(!row.online && !row.members[0].online);
    assert_matches_fresh(&lib, &idx, &lib.opts());

    // Back in the first root, then the whole `other` root is removed.
    add_location(&lib, root, "back.wav");
    idx.refresh_audio(&lib.store, &[a]).unwrap();
    assert_eq!(idx.search(&e0(), &in_root(other)).rows.len(), 1);
    let report = lib.store.remove_root(other).unwrap();
    assert_eq!(report.touched_audio_ids, [a]);
    idx.apply_gc(&lib.store, &report).unwrap();
    assert!(idx.search(&e0(), &in_root(other)).rows.is_empty());
    assert_eq!(idx.search(&e0(), &online_only).rows.len(), 1);
    assert_matches_fresh(&lib, &idx, &lib.opts());
}

#[test]
fn deltas_are_read_with_shared_access_and_applied_without_io() {
    let mut lib = Lib::new();
    lib.single("old", &[0.5]);
    let mut idx = lib.index();
    let a = lib.audio(20.0, &[0.9]);
    lib.single_of(a, "P", "new", TrackKind::Music);
    let windows = lib.store.embedding_windows(a, MODEL).unwrap();
    idx.set_vectors(a, &windows).unwrap();
    let delta = {
        let shared: &SearchIndex = &idx; // what a read lock gives
        shared.audio_delta(&lib.store, &[a]).unwrap()
    };
    idx.apply_delta(delta).unwrap();
    assert_eq!(names(&idx.search(&e0(), &lib.opts())), ["new", "old"]);
    assert_matches_fresh(&lib, &idx, &lib.opts());

    // A GC delta drops deleted audio with its vectors.
    let loc = lib.store.locations_for_audio(a).unwrap()[0].id;
    let report = lib.store.remove_location(loc).unwrap();
    let delta = idx.gc_delta(&lib.store, &report).unwrap();
    idx.apply_delta(delta).unwrap();
    assert_eq!(idx.window_count(), 1);
    assert_matches_fresh(&lib, &idx, &lib.opts());

    lib.store.set_pack_override("Pack", TrackKind::Sfx).unwrap();
    let delta = idx.reload_delta(&lib.store).unwrap();
    idx.apply_delta(delta).unwrap();
    assert_eq!(idx.search(&e0(), &lib.opts()).rows[0].kind, TrackKind::Sfx);
}

#[test]
fn a_delta_read_before_another_update_is_refused() {
    let mut lib = Lib::new();
    lib.single("old", &[0.5]);
    let mut idx = lib.index();
    let a = lib.audio(20.0, &[0.9]);
    lib.single_of(a, "P", "new", TrackKind::Music);
    let windows = lib.store.embedding_windows(a, MODEL).unwrap();
    let early = idx.audio_delta(&lib.store, &[a]).unwrap();
    idx.set_vectors(a, &windows).unwrap();
    let before = idx.generation();
    assert!(matches!(
        idx.apply_delta(early.clone()),
        Err(SearchError::StaleDelta { .. })
    ));
    assert_eq!(idx.generation(), before, "a refused delta changes nothing");
    let fresh = idx.audio_delta(&lib.store, &[a]).unwrap();
    idx.apply_delta(fresh.clone()).unwrap();
    // A delta can be applied once only.
    assert!(idx.apply_delta(fresh).is_err());
    assert_matches_fresh(&lib, &idx, &lib.opts());
}

#[test]
fn flat_result_scale_falls_back_to_the_tracks_own_range() {
    let mut lib = Lib::new();
    let (_, a) = lib.single("only", &[0.2, 0.8, 0.5]);
    let idx = lib.index();
    let r = idx.search(&e0(), &lib.opts());
    assert_eq!(r.rows.len(), 1);
    assert!(r.scale.unwrap().is_flat());
    assert_eq!(r.rows[0].match_percent, 100.0);
    let ws = idx.window_scores(a, &r.query, r.scale).unwrap();
    let s: Vec<f32> = ws.iter().map(|w| w.s).collect();
    assert!(
        close(s[0], 0.0) && close(s[1], 1.0) && close(s[2], 0.5),
        "{s:?}"
    );
}

#[test]
fn top_k_selection_equals_the_sorted_prefix() {
    let mut lib = Lib::new();
    for i in 0..40 {
        // Many ties, so the group-id tie-break matters.
        lib.single(&format!("t{i}"), &[(i % 7) as f32 / 10.0]);
    }
    let idx = lib.index();
    let all = idx.search(
        &e0(),
        &SearchOptions {
            top_k: 1000,
            ..lib.opts()
        },
    );
    assert_eq!(all.rows.len(), 40);
    for k in [0, 1, 5, 13, 40] {
        let r = idx.search(
            &e0(),
            &SearchOptions {
                top_k: k,
                ..lib.opts()
            },
        );
        let got: Vec<GroupId> = r.rows.iter().map(|r| r.group_id).collect();
        let want: Vec<GroupId> = all.rows.iter().take(k).map(|r| r.group_id).collect();
        assert_eq!(got, want, "k = {k}");
    }
}

#[test]
fn matrix_drops_non_finite_rows_at_load() {
    let m = EmbeddingMatrix {
        dim: 2,
        audio_ids: vec![AudioId(1), AudioId(1), AudioId(1), AudioId(2)],
        window_idx: vec![0, 1, 2, 0],
        start_secs: vec![0.0, 10.0, 20.0, 0.0],
        data: h(&[1.0, 0.0, f32::NAN, 0.0, 0.0, 1.0, f32::INFINITY, 0.0]),
    };
    let mx = Matrix::from_embedding_matrix(m);
    assert_eq!(mx.invalid_rows(), 2);
    assert_eq!(mx.live_rows(), 2);
    let s1 = mx.span(AudioId(1)).unwrap();
    assert_eq!(s1.len, 2);
    assert_eq!(
        mx.start_sec(s1.first + 1),
        20.0,
        "window order kept, gap allowed"
    );
    assert!(
        mx.span(AudioId(2)).is_none(),
        "an audio with no valid row has no span"
    );
}

#[test]
fn matrix_growth_is_bounded_by_one_segment_and_reuses_space_after_compaction() {
    use super::matrix::SEGMENT_ROWS;
    let dim = 8;
    let mut mx = Matrix::new(dim);
    let v = h(&[0.5; 8]);
    let n = 3 * SEGMENT_ROWS + 1234;
    for i in 0..n {
        mx.set(AudioId(i as i64), &[(i as f32, v.as_slice())]);
    }
    let b = mx.bytes();
    assert_eq!(b.live, n * (dim * 2 + 4));
    // Spare vector capacity is under one segment; start times and the span table add their own slack.
    let slack = SEGMENT_ROWS * dim * 2 + n * 4 + n * 64;
    assert!(b.capacity < b.live + slack, "{b:?}");
    // Remove half (compaction runs), then append as many again: capacity stays within one segment of the peak.
    for i in (0..n).step_by(2) {
        mx.remove(AudioId(i as i64));
    }
    assert!(mx.rows() < n, "compaction ran during the removals");
    mx.compact();
    assert!(
        mx.bytes().capacity < b.capacity,
        "emptied segments are freed"
    );
    for i in (0..n).step_by(2) {
        mx.set(AudioId((n + i) as i64), &[(0.0, v.as_slice())]);
    }
    assert!(
        mx.bytes().capacity <= b.capacity + SEGMENT_ROWS * dim * 2,
        "{:?}",
        mx.bytes()
    );
    // Scores across segment boundaries are right.
    let q = [1.0 / (dim as f32).sqrt(); 8];
    let scores = mx.score_all(&q);
    let want = 0.5 * (dim as f32).sqrt();
    for i in (1..n).step_by(2) {
        let span = mx.span(AudioId(i as i64)).unwrap();
        assert!((scores[span.first] - want).abs() < 1e-3);
        assert_eq!(mx.start_sec(span.first), i as f32);
    }
}

#[test]
fn an_empty_index_is_searchable_and_a_failed_update_is_remembered_until_taken() {
    let lib = Lib::new();
    let shared = SharedIndex::new(SearchIndex::empty(MODEL, WindowConfig::default()));
    assert_eq!(shared.read().audio_count(), 0);
    assert!(
        shared
            .read()
            .search(&e0(), &SearchOptions::default())
            .rows
            .is_empty()
    );
    assert!(shared.take_failure().is_none());

    // A vector of the wrong length is refused: the update reports it and the owner is told to reload.
    let bad = [crate::store::WindowEmbedding::from_f32(0.0, &[1.0, 0.0])];
    let result = shared.commit_tracks(&lib.store, MODEL, &[(AudioId(1), &bad[..])], &[]);
    assert!(result.is_err());
    assert!(shared.take_failure().is_some());
    assert!(shared.take_failure().is_none(), "taking clears it");
}

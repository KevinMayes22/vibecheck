//! `vc-cli eval`: run one query file against a grid of model x windowing x template configurations and print one
//! comparison.

use std::path::{Path, PathBuf};

use vc_core::eval::{Metrics, QueryFile, TemplateSet, windowing_key};
use vc_core::model::TextEncoder;
use vc_core::search::{Filters, KindFilter, SearchIndex, SearchOptions, encode_text_query};
use vc_core::store::TrackKind;

use crate::cli::EvalArgs;
use crate::commands::online_roots;
use crate::env::{
    ModelRef, Result, ScanSetup, check_db_outside, check_windowing, ensure_root, fail, open_store,
    preference, resolve_model, scan_roots, window_config,
};
use crate::table;

/// One column of the comparison.
struct Column {
    label: String,
    ranks: Vec<Option<usize>>,
}

pub fn run(args: &EvalArgs, db_arg: &Option<PathBuf>, models_dir: &Path) -> Result {
    let file_text = std::fs::read_to_string(&args.queries)
        .map_err(|e| format!("cannot read {}: {e}", args.queries.display()))?;
    let file = QueryFile::parse(&file_text)?;
    let library = args.library.clone().or_else(|| {
        let base = args.queries.parent().unwrap_or(Path::new("."));
        file.library.as_ref().map(|l| base.join(l))
    });

    let model_args: Vec<Option<&str>> = if args.model.is_empty() {
        vec![None]
    } else {
        args.model.iter().map(|m| Some(m.as_str())).collect()
    };
    let models = model_args
        .iter()
        .map(|m| resolve_model(*m, models_dir))
        .collect::<Result<Vec<_>>>()?;
    let strides = if args.stride.is_empty() {
        vec![10.0]
    } else {
        args.stride.clone()
    };
    let caps = if args.cap.is_empty() {
        vec![24]
    } else {
        args.cap.clone()
    };
    let mut windowings = Vec::new();
    for &s in &strides {
        for &c in &caps {
            windowings.push(window_config(s, c)?);
        }
    }
    if db_arg.is_some() && windowings.len() > 1 {
        return fail(
            "--db holds one windowing; use --db-dir to compare several --stride / --cap values",
        );
    }
    let templates = template_sets(args);
    let db_dir = args
        .db_dir
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().join("vibecheck-eval"));

    let mut columns: Vec<Column> = Vec::new();
    let mut searched: Vec<String> = Vec::new();
    for windows in &windowings {
        let key = windowing_key(windows);
        let db = db_arg
            .clone()
            .unwrap_or_else(|| db_dir.join(format!("eval-{key}.db")));
        if let Some(folder) = &library {
            check_db_outside(&db, folder)?;
        }
        let store = open_store(&db)?;
        check_windowing(&store, windows)?;
        // The one root this run scanned: a reused DB may hold others, which must not be searched.
        let mut eval_root = None;
        if !args.no_scan {
            let Some(folder) = &library else {
                return fail(
                    "no library: set `library` in the query file or pass --library (or use --no-scan)",
                );
            };
            for r in store.list_roots()? {
                check_db_outside(&db, Path::new(&r.display_path))?;
            }
            let root = ensure_root(&store, folder)?;
            eval_root = Some(root);
            for model in &models {
                scan_roots(
                    &ScanSetup {
                        db: &db,
                        model,
                        windows,
                        device: args.device,
                        quiet: false,
                    },
                    &[root],
                )?;
            }
        }
        let mut online = online_roots(&store)?;
        if let Some(root) = eval_root {
            online.retain(|r| *r == root);
        }
        searched.push(describe_roots(&store, &db, &online, eval_root.is_some())?);
        for model in &models {
            let index = SearchIndex::load(&store, &model.id, windows.clone())?;
            if index.audio_count() == 0 {
                return fail(format!(
                    "no vectors for model {} in {}: drop --no-scan or scan it first",
                    model.id,
                    db.display()
                ));
            }
            let files = model.files()?;
            let mut text =
                TextEncoder::load(&files.text, &files.tokenizer, preference(args.device))?;
            for set in &templates {
                let ranks = rank_queries(&file, args, &index, &mut text, set, &online)?;
                columns.push(Column {
                    label: label(&models, &windowings, &templates, model, &key, set),
                    ranks,
                });
            }
        }
    }
    report(args, &file, &templates, &columns, &searched);
    Ok(())
}

/// One line naming the roots a database holds and which of them the eval searches. A database reused with another
/// `--library` (or searched with `--no-scan`) can hold roots that are not the eval's own.
fn describe_roots(
    store: &vc_core::store::Store,
    db: &Path,
    searched: &std::collections::HashSet<vc_core::store::RootId>,
    only_eval_root: bool,
) -> Result<String> {
    let roots = store.list_roots()?;
    let names = |want: bool| -> Vec<String> {
        roots
            .iter()
            .filter(|r| searched.contains(&r.id) == want)
            .map(|r| r.display_path.clone())
            .collect()
    };
    let (used, skipped) = (names(true), names(false));
    let mut line = format!(
        "{}: searching {}",
        db.display(),
        if used.is_empty() {
            "no roots".to_owned()
        } else {
            used.join(", ")
        }
    );
    if !skipped.is_empty() {
        let why = if only_eval_root {
            "other roots in this database, not searched"
        } else {
            "offline, not searched"
        };
        line.push_str(&format!("; {} ({why})", skipped.join(", ")));
    }
    if !only_eval_root && used.len() > 1 {
        line.push_str("; --no-scan searches every online root of the database");
    }
    Ok(line)
}

/// The template variants to compare: each `--template` plus raw if `--raw`; with neither, just raw (the app's
/// default). `--template-music` / `--template-sfx` replace the template of their kind in every non-raw variant.
fn template_sets(args: &EvalArgs) -> Vec<TemplateSet> {
    let mut sets: Vec<TemplateSet> = if args.template.is_empty() {
        Vec::new()
    } else {
        args.template
            .iter()
            .enumerate()
            .map(|(i, t)| set(&format!("t{}", i + 1), t))
            .collect()
    };
    for s in &mut sets {
        let mut marks = String::new();
        if let Some(t) = &args.template_music {
            s.music = Some(t.clone());
            marks.push_str("+music");
        }
        if let Some(t) = &args.template_sfx {
            s.sfx = Some(t.clone());
            marks.push_str("+sfx");
        }
        s.label.push_str(&marks);
    }
    if args.raw || sets.is_empty() {
        sets.push(TemplateSet {
            label: "raw".into(),
            music: None,
            sfx: None,
        });
    }
    sets
}

fn set(label: &str, template: &str) -> TemplateSet {
    TemplateSet {
        label: label.into(),
        music: Some(template.into()),
        sfx: Some(template.into()),
    }
}

/// Column label: only the dimensions that vary.
fn label(
    models: &[ModelRef],
    windowings: &[vc_core::audio::WindowConfig],
    templates: &[TemplateSet],
    model: &ModelRef,
    key: &str,
    set: &TemplateSet,
) -> String {
    let mut parts = Vec::new();
    if models.len() > 1 {
        parts.push(model.id.clone());
    }
    if windowings.len() > 1 {
        parts.push(key.to_owned());
    }
    if templates.len() > 1 || parts.is_empty() {
        parts.push(set.label.clone());
    }
    parts.join(" / ")
}

fn rank_queries(
    file: &QueryFile,
    args: &EvalArgs,
    index: &SearchIndex,
    text: &mut TextEncoder,
    set: &TemplateSet,
    online: &std::collections::HashSet<vc_core::store::RootId>,
) -> Result<Vec<Option<usize>>> {
    let mut ranks = Vec::with_capacity(file.queries.len());
    for q in &file.queries {
        let qv = encode_text_query(text, &q.text, set.for_kind(q.kind))?;
        let opts = SearchOptions {
            top_k: args.depth.max(args.k),
            filters: Filters {
                kind: if args.kind_filter {
                    match q.kind {
                        TrackKind::Music => KindFilter::Music,
                        TrackKind::Sfx => KindFilter::Sfx,
                    }
                } else {
                    KindFilter::All
                },
                ..Filters::default()
            },
            online_roots: online.clone(),
            ..SearchOptions::default()
        };
        let results = index.search(&qv, &opts);
        ranks.push(
            q.rank_in(
                results
                    .rows
                    .iter()
                    .map(|r| (r.pack.as_str(), r.name.as_str())),
            ),
        );
    }
    Ok(ranks)
}

fn report(
    args: &EvalArgs,
    file: &QueryFile,
    templates: &[TemplateSet],
    columns: &[Column],
    searched: &[String],
) {
    let music = file
        .queries
        .iter()
        .filter(|q| q.kind == TrackKind::Music)
        .count();
    let k = args.k;
    println!(
        "\n{} queries ({} music, {} sfx); recall@{k}, MRR@{k} and MRR over the first {} rows; searching {}",
        file.queries.len(),
        music,
        file.queries.len() - music,
        args.depth.max(args.k),
        if args.kind_filter {
            "the query's own kind"
        } else {
            "all kinds"
        }
    );
    println!("roots:");
    for line in searched {
        println!("  {line}");
    }
    println!("templates:");
    for t in templates {
        let show = |x: &Option<String>| {
            x.as_deref()
                .map_or("(raw)".to_owned(), |s| format!("{s:?}"))
        };
        if t.music == t.sfx {
            println!("  {:<12} {}", t.label, show(&t.music));
        } else {
            println!(
                "  {:<12} music {}  sfx {}",
                t.label,
                show(&t.music),
                show(&t.sfx)
            );
        }
    }

    let kinds = [Some(TrackKind::Music), Some(TrackKind::Sfx), None];
    let mut header = vec!["configuration".to_owned()];
    for name in ["music", "sfx", "all"] {
        header.push(format!("{name} R@{}", args.k));
        header.push(format!("{name} MRR@{}", args.k));
        header.push(format!("{name} MRR"));
    }
    let rows: Vec<Vec<String>> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut row = vec![format!("{} {}", column_id(i), c.label)];
            for kind in kinds {
                let ranks: Vec<Option<usize>> = file
                    .queries
                    .iter()
                    .zip(&c.ranks)
                    .filter(|(q, _)| kind.is_none_or(|k| q.kind == k))
                    .map(|(_, r)| *r)
                    .collect();
                let m = Metrics::from_ranks(&ranks, args.k);
                row.push(format!("{}/{} {:.0}%", m.hits, m.queries, m.recall * 100.0));
                row.push(format!("{:.3}", m.mrr_at_k));
                row.push(format!("{:.3}", m.mrr));
            }
            row
        })
        .collect();
    println!("\nComparison");
    table::print(&header, &rows, 1);

    if args.summary_only {
        return;
    }
    let mut header = vec!["#".to_owned(), "kind".to_owned(), "query".to_owned()];
    header.extend((0..columns.len()).map(column_id));
    let rows: Vec<Vec<String>> = file
        .queries
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let mut row = vec![
                (i + 1).to_string(),
                q.kind.as_str().to_owned(),
                table::clip(&q.text, 48),
            ];
            row.extend(columns.iter().map(|c| {
                c.ranks[i].map_or("-".to_owned(), |r| {
                    if r <= args.k {
                        r.to_string()
                    } else {
                        format!("({r})")
                    }
                })
            }));
            row
        })
        .collect();
    println!(
        "\nRank of the first expected row per query (\"-\": not in the searched rows; parentheses: beyond @{})",
        args.k
    );
    table::print(&header, &rows, 3);
}

/// Short column id for the per-query table: A..Z, then numbers.
fn column_id(i: usize) -> String {
    u8::try_from(i)
        .ok()
        .filter(|&i| i < 26)
        .map_or_else(|| (i + 1).to_string(), |i| char::from(b'A' + i).to_string())
}

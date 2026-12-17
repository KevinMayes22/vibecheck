//! The everyday subcommands: models, add-folder, roots, scan, search, like, errors, stats, gc-orphans.

use std::collections::HashSet;
use std::path::Path;

use vc_core::model::{DEFAULT_QUERY_TEMPLATE, ModelFiles, TextEncoder};
use vc_core::models::Manifest;
use vc_core::search::{
    Filters, KindFilter, ResultRow, SearchIndex, SearchOptions, encode_text_query,
};
use vc_core::store::{GroupId, RootId, Store, TrackKind};
use vc_core::volumes::{RootState, SystemVolumes, root_statuses};

use crate::cli::{Cli, Command, KindArg, ModelArgs, ModelsCommand, QueryArgs};
use crate::env::{
    Result, ScanSetup, check_windowing, default_db, ensure_root, fail, models_root, open_store,
    preference, resolve_model, scan_roots,
};

pub fn run(cli: Cli) -> Result {
    let models_dir = models_root(cli.models_dir.as_deref())?;
    let db = match &cli.db {
        Some(p) => p.clone(),
        None => default_db()?,
    };
    match cli.command {
        Command::Models(cmd) => models(cmd, &models_dir),
        Command::AddFolder { path } => add_folder(&open_store(&db)?, &db, &path),
        Command::Roots => roots(&open_store(&db)?),
        Command::Scan {
            root,
            model,
            window,
        } => scan(&db, &models_dir, root, &model, &window.config()?),
        Command::Search {
            query,
            model,
            window,
            query_args,
        } => search(
            &db,
            &models_dir,
            &query,
            &model,
            &window.config()?,
            &query_args,
        ),
        Command::Like {
            group,
            model,
            window,
            top_k,
        } => like(&db, &models_dir, group, &model, &window.config()?, top_k),
        Command::Errors { root, limit } => errors(&open_store(&db)?, root, limit),
        Command::Stats => stats(&open_store(&db)?),
        Command::GcOrphans => gc(&open_store(&db)?),
        Command::Eval(args) => crate::eval_cmd::run(&args, &cli.db, &models_dir),
    }
}

fn models(cmd: ModelsCommand, models_dir: &Path) -> Result {
    match cmd {
        ModelsCommand::Path { model } => {
            println!("{}", models_dir.display());
            if model.is_some() {
                let m = resolve_model(model.as_deref(), models_dir)?;
                println!("{}  (id {})", m.dir.display(), m.id);
            }
        }
        ModelsCommand::List => {
            let manifest = Manifest::compiled()?;
            println!("models dir: {}", models_dir.display());
            println!("manifest default: {}", manifest.default_model);
            let mut seen = HashSet::new();
            for spec in &manifest.models {
                seen.insert(spec.dir_name().to_owned());
                let dir = models_dir.join(spec.dir_name());
                println!("  {:<32} {}", spec.id, completeness(&dir));
            }
            if let Ok(entries) = std::fs::read_dir(models_dir) {
                let mut extra: Vec<_> = entries
                    .flatten()
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| !seen.contains(n))
                    .collect();
                extra.sort();
                for name in extra {
                    let dir = models_dir.join(&name);
                    println!(
                        "  {:<32} {}  (not in the manifest)",
                        name,
                        completeness(&dir)
                    );
                }
            }
        }
    }
    Ok(())
}

fn completeness(dir: &Path) -> String {
    if !dir.is_dir() {
        return "not downloaded".into();
    }
    let missing = ModelFiles::in_dir(dir).missing().len();
    if missing == 0 {
        "files present".into()
    } else {
        format!("incomplete ({missing} file(s) missing)")
    }
}

/// Refuses a database that lives inside the folder being read: a scan would then index its own files.
fn check_db_outside(db: &Path, folder: &Path) -> Result {
    let (Ok(db), Ok(folder)) = (
        std::fs::canonicalize(db.parent().unwrap_or(Path::new("."))),
        std::fs::canonicalize(folder),
    ) else {
        return Ok(());
    };
    if db.starts_with(&folder) {
        return fail(
            "the database must not live inside the library folder (the library is read-only)",
        );
    }
    Ok(())
}

fn add_folder(store: &Store, db: &Path, path: &Path) -> Result {
    check_db_outside(db, path)?;
    let id = ensure_root(store, path)?;
    println!("root {} added: {}", id.0, path.display());
    println!("run `vc-cli scan` to index it");
    Ok(())
}

fn describe(state: &RootState) -> String {
    match state {
        RootState::Online { path } => format!("online at {}", path.display()),
        RootState::Unconfirmed { path, .. } => {
            format!("unconfirmed volume at {}", path.display())
        }
        RootState::Offline => "offline".into(),
        RootState::Missing { path } => format!("MISSING folder {}", path.display()),
        RootState::Unreadable { path, error } => {
            format!("unreadable {}: {error}", path.display())
        }
    }
}

fn roots(store: &Store) -> Result {
    let statuses = root_statuses(store, &SystemVolumes)?;
    if statuses.is_empty() {
        println!("no roots; add one with `vc-cli add-folder <path>`");
    }
    for s in statuses {
        let scanned = s.root.last_scanned_at.map_or_else(
            || "never scanned".into(),
            |t| format!("scanned at unix {t}"),
        );
        println!(
            "root {:>3}  {}  [{}; {} locations; {}]",
            s.root.id.0,
            s.root.display_path,
            describe(&s.state),
            store.count_locations(s.root.id)?,
            scanned
        );
    }
    Ok(())
}

fn scan(
    db: &Path,
    models_dir: &Path,
    root: Option<i64>,
    model: &ModelArgs,
    windows: &vc_core::audio::WindowConfig,
) -> Result {
    let store = open_store(db)?;
    let model_ref = resolve_model(model.model.as_deref(), models_dir)?;
    let ids: Vec<RootId> = match root {
        Some(id) => vec![RootId(id)],
        None => store.list_roots()?.into_iter().map(|r| r.id).collect(),
    };
    if ids.is_empty() {
        return fail("no roots; add one with `vc-cli add-folder <path>`");
    }
    for r in store.list_roots()? {
        check_db_outside(db, Path::new(&r.display_path))?;
    }
    check_windowing(&store, windows)?;
    drop(store);
    scan_roots(
        &ScanSetup {
            db,
            model: &model_ref,
            windows,
            device: model.device,
            quiet: false,
        },
        &ids,
    )
}

/// Roots currently online (their rows are playable).
pub fn online_roots(store: &Store) -> Result<HashSet<RootId>> {
    Ok(root_statuses(store, &SystemVolumes)?
        .into_iter()
        .filter(|s| matches!(s.state, RootState::Online { .. }))
        .map(|s| s.root.id)
        .collect())
}

fn kind_filter(kind: KindArg) -> KindFilter {
    match kind {
        KindArg::All => KindFilter::All,
        KindArg::Music => KindFilter::Music,
        KindArg::Sfx => KindFilter::Sfx,
    }
}

pub fn print_rows(rows: &[ResultRow]) {
    for r in rows {
        let kind = match r.kind {
            TrackKind::Music => "music",
            TrackKind::Sfx => "sfx",
        };
        println!(
            "{:>3}  {:>5.1}%  cos {:.3}  {} > {}  [{kind}, {}, +{}, best @{:.0}s, group {}]",
            r.rank,
            r.match_percent,
            r.cosine,
            r.pack,
            r.name,
            r.group_type.as_str(),
            r.members.len().saturating_sub(1),
            r.best_start_sec,
            r.group_id.0
        );
    }
    if rows.is_empty() {
        println!("(no results)");
    }
}

fn search(
    db: &Path,
    models_dir: &Path,
    query: &str,
    model: &ModelArgs,
    windows: &vc_core::audio::WindowConfig,
    q: &QueryArgs,
) -> Result {
    let store = open_store(db)?;
    let model_ref = resolve_model(model.model.as_deref(), models_dir)?;
    let files = model_ref.files()?;
    let index = SearchIndex::load(&store, &model_ref.id, windows.clone())?;
    if index.audio_count() == 0 {
        return fail(format!(
            "no vectors for model {} in this database; run `vc-cli scan --model ...` first",
            model_ref.id
        ));
    }
    let mut text = TextEncoder::load(&files.text, &files.tokenizer, preference(model.device))?;
    let template = if q.raw {
        None
    } else {
        Some(q.template.as_deref().unwrap_or(DEFAULT_QUERY_TEMPLATE))
    };
    let qv = encode_text_query(&mut text, query, template)?;
    let opts = SearchOptions {
        top_k: q.top_k,
        filters: Filters {
            kind: kind_filter(q.kind),
            packs: q.pack.clone().map(|p| [p].into_iter().collect()),
            ..Filters::default()
        },
        online_roots: online_roots(&store)?,
        ..SearchOptions::default()
    };
    print_rows(&index.search(&qv, &opts).rows);
    Ok(())
}

fn like(
    db: &Path,
    models_dir: &Path,
    group: i64,
    model: &ModelArgs,
    windows: &vc_core::audio::WindowConfig,
    top_k: usize,
) -> Result {
    let store = open_store(db)?;
    let model_ref = resolve_model(model.model.as_deref(), models_dir)?;
    let index = SearchIndex::load(&store, &model_ref.id, windows.clone())?;
    let opts = SearchOptions {
        top_k,
        online_roots: online_roots(&store)?,
        ..SearchOptions::default()
    };
    print_rows(&index.more_like_this(GroupId(group), None, &opts)?.rows);
    Ok(())
}

fn errors(store: &Store, root: Option<i64>, limit: usize) -> Result {
    let ids: Vec<RootId> = match root {
        Some(id) => vec![RootId(id)],
        None => store.list_roots()?.into_iter().map(|r| r.id).collect(),
    };
    for id in ids {
        let list = store.list_scan_errors(id)?;
        println!("root {}: {} error(s)", id.0, list.len());
        for e in list.iter().take(limit) {
            println!("  {}  ::  {}", e.location, e.error);
        }
        if list.len() > limit {
            println!("  ... {} more (raise --limit)", list.len() - limit);
        }
    }
    Ok(())
}

fn stats(store: &Store) -> Result {
    let s = store.library_stats()?;
    println!("roots              {}", s.roots);
    println!(
        "zips               {} on disk, {} inner",
        s.zips, s.inner_zips
    );
    println!(
        "locations          {} ({} loose, {} in zips, {} in inner zips)",
        s.loose_locations + s.zip_locations + s.nested_locations,
        s.loose_locations,
        s.zip_locations,
        s.nested_locations
    );
    println!("unique audio       {}", s.unique_audio);
    println!("songs              {} (+{} versions)", s.songs, s.versions);
    println!("take groups        {}", s.take_groups);
    println!("singles            {}", s.singles);
    println!(
        "rows by kind       {} music, {} sfx",
        s.music_groups, s.sfx_groups
    );
    println!("scan errors        {}", s.scan_errors);
    if s.models.is_empty() {
        println!("vectors            none");
    }
    for (model, audio, windows) in &s.models {
        println!("vectors            {model}: {audio} audio, {windows} windows");
    }
    if let Some(w) = store.get_meta("windowing")? {
        println!("windowing          {w}");
    }
    Ok(())
}

fn gc(store: &Store) -> Result {
    let r = store.gc_orphans()?;
    println!(
        "deleted {} orphaned audio and {} empty groups ({} songs demoted)",
        r.audio_deleted,
        r.groups_deleted,
        r.demoted_group_ids.len()
    );
    Ok(())
}

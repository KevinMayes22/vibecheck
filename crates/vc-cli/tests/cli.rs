//! End-to-end checks of the binary: help text for every subcommand, and the example eval on the fixtures (needs the
//! models; skips like the engine's model tests, and fails under `VC_REQUIRE_MODELS=1` when they are missing).

#![allow(clippy::expect_used)] // test helpers outside #[test] fns
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_vc-cli"))
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

/// `VC_MODELS_DIR`, else `<main checkout>/models` (a worktree's `.git` file points into the main `.git`).
fn models_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("VC_MODELS_DIR") {
        return PathBuf::from(dir);
    }
    let root = repo_root();
    if let Ok(text) = std::fs::read_to_string(root.join(".git"))
        && let Some(gitdir) = text.trim().strip_prefix("gitdir:")
        && let Some(main) = Path::new(gitdir.trim())
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
    {
        return main.join("models");
    }
    root.join("models")
}

fn text(out: &[u8]) -> String {
    String::from_utf8_lossy(out).into_owned()
}

fn run(args: &[&str]) -> Output {
    bin().args(args).output().expect("run vc-cli")
}

#[test]
fn every_subcommand_has_help() {
    let top = run(&["--help"]);
    assert!(top.status.success());
    let top = text(&top.stdout);
    for cmd in [
        "models",
        "add-folder",
        "roots",
        "scan",
        "search",
        "like",
        "errors",
        "stats",
        "gc-orphans",
        "eval",
    ] {
        assert!(top.contains(cmd), "top-level help lacks {cmd}");
        let out = run(&[cmd, "--help"]);
        assert!(out.status.success(), "{cmd} --help failed");
        let help = text(&out.stdout);
        assert!(help.contains("Usage"), "{cmd} help has no usage");
        assert!(help.lines().count() > 3, "{cmd} help is empty");
    }
    for sub in ["path", "list"] {
        assert!(run(&["models", sub, "--help"]).status.success());
    }
}

#[test]
fn eval_rejects_a_bad_query_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("q.toml");
    std::fs::write(&file, "[[query]]\ntext = \"x\"\nkind = \"music\"\n").expect("write");
    let out = run(&["eval", file.to_str().expect("utf8"), "--no-scan"]);
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("needs at least one expect row"));
}

#[test]
fn example_eval_runs_on_the_fixtures() {
    let models = models_dir();
    let present = models.join("xenova-clap-htsat-unfused").is_dir();
    if !present {
        assert!(
            !std::env::var("VC_REQUIRE_MODELS").is_ok_and(|v| v.trim() == "1"),
            "VC_REQUIRE_MODELS=1 but no models at {}",
            models.display()
        );
        eprintln!("SKIP: no models at {}", models.display());
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let queries = repo_root().join("eval").join("queries.example.toml");
    let out = run(&[
        "eval",
        queries.to_str().expect("utf8"),
        "--models-dir",
        models.to_str().expect("utf8"),
        "--db-dir",
        dir.path().to_str().expect("utf8"),
        "--device",
        "cpu",
        "--raw",
    ]);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{}\n{}", stdout, text(&out.stderr));
    assert!(stdout.contains("Comparison"), "{stdout}");
    assert!(stdout.contains("all R@10"), "{stdout}");
    // Eight indexed clips, so every query finds its row within the first ten.
    assert!(stdout.contains("4/4 100%"), "{stdout}");
    assert!(stdout.contains("raw"), "{stdout}");
}

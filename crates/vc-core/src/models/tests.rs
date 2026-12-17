//! Downloader, manifest and import tests. Network tests run against `test_server` on 127.0.0.1 only.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;
use sha2::{Digest, Sha256};

use super::state::{file_path, hex, import_path, part_path};
use super::test_server::{Reply, Req, TestServer};
use super::*;
use crate::model::ModelFiles;

const ID: &str = "test-model";
const AUDIO: &str = "onnx/audio_model.onnx";
const TEXT: &str = "onnx/text_model.onnx";
const TOKENIZER: &str = "tokenizer.json";
const PREPROC: &str = "preprocessor_config.json";
const PAGE: &str = "https://huggingface.co/Test/model";
const TOKEN: &str = "hf_secret_test_token_123";

fn bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// (role, path, body) in manifest order.
fn bodies() -> Vec<(&'static str, &'static str, Vec<u8>)> {
    vec![
        ("audio_encoder", AUDIO, bytes(1, 300_000)),
        ("text_encoder", TEXT, bytes(2, 120_000)),
        ("tokenizer", TOKENIZER, bytes(3, 2_000)),
        ("preprocessor_config", PREPROC, bytes(4, 541)),
    ]
}

fn body_of(path: &str) -> Vec<u8> {
    bodies()
        .into_iter()
        .find(|(_, p, _)| *p == path)
        .map(|(_, _, b)| b)
        .unwrap_or_default()
}

fn sha(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

/// Manifest whose file URLs are `<base>/m/<path>`.
fn manifest_json(base: &str) -> String {
    manifest_json_with(base, "")
}

/// Like [`manifest_json`] with `suffix` (for example a signed query) appended to every URL.
fn manifest_json_with(base: &str, suffix: &str) -> String {
    let files: Vec<_> = bodies()
        .into_iter()
        .map(|(role, path, body)| {
            json!({"role": role, "path": path, "url": format!("{base}/m/{path}{suffix}"),
                   "sha256": sha(&body), "size": body.len()})
        })
        .collect();
    json!({"schema": 1, "default_model": ID, "models": [{
        "id": ID, "display_name": "Test", "revision": "r1", "model_page_url": PAGE, "files": files
    }]})
    .to_string()
}

fn test_http() -> HttpConfig {
    HttpConfig {
        retry_delay: Duration::ZERO,
        io_timeout: Duration::from_secs(5),
        token_hosts: vec!["127.0.0.1".to_owned()],
        require_https: false,
        ..HttpConfig::default()
    }
}

fn manager(root: &Path, base: &str) -> ModelManager {
    let manifest = Manifest::parse_with(&manifest_json(base), true).unwrap();
    ModelManager::with_manifest(root, manifest).with_http(test_http())
}

/// Serves the bodies under `/m/<path>` with Range support.
fn plain(req: &Req, _: usize) -> Reply {
    match req.path.strip_prefix("/m/") {
        Some(p) => Reply::ranged(req, &body_of(p)),
        None => Reply::status(404),
    }
}

fn no_progress(_: &Progress) {}

fn download(mgr: &ModelManager, token: Option<&Secret>) -> Result<ModelStatus, ModelsError> {
    mgr.download_missing(ID, token, &CancelToken::new(), &mut no_progress)
}

fn assert_files_equal_bodies(dir: &Path) {
    for (_, path, body) in bodies() {
        let on_disk = fs::read(dir.join(path)).unwrap();
        assert!(on_disk == body, "{path} differs");
    }
}

fn leftovers(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "part" || x == "import") {
                out.push(p.display().to_string());
            }
        }
    }
    out
}

// --- manifest ------------------------------------------------------------------------------------------------------

#[test]
fn compiled_manifest_is_valid_and_pins_xenova() {
    let m = Manifest::compiled().unwrap();
    let spec = m.default_spec().unwrap();
    assert_eq!(spec.id, "xenova-clap-htsat-unfused");
    assert_eq!(spec.revision, "c28f2883575e590e04d3146ff0713c2448d691ba");
    assert_eq!(
        spec.total_size(),
        117_528_416 + 501_513_769 + 2_108_774 + 541
    );
    for f in &spec.files {
        assert!(f.url.starts_with(
            "https://huggingface.co/Xenova/clap-htsat-unfused/resolve/c28f2883575e590e04d3146ff0713c2448d691ba/"
        ));
        assert!(f.url.ends_with(&f.path));
    }
    // The manifest produces exactly the layout ClapModel::load expects.
    let dir = Path::new("models-root").join(spec.dir_name());
    let layout = ModelFiles::in_dir(&dir);
    let at = |role| file_path(&dir, spec.file(role).unwrap());
    assert_eq!(at(FileRole::AudioEncoder), layout.audio);
    assert_eq!(at(FileRole::TextEncoder), layout.text);
    assert_eq!(at(FileRole::Tokenizer), layout.tokenizer);
    assert_eq!(at(FileRole::PreprocessorConfig), layout.preprocessor);
}

/// Release guard: a new release may add models but must keep the entry of every model an existing install can have
/// active (its vectors are keyed by the model id, and the update flow swaps *from* it). When a model is replaced,
/// keep the old entry and add its id here.
#[test]
fn compiled_manifest_keeps_every_model_an_install_may_have_active() {
    const EVER_SHIPPED: &[&str] = &["xenova-clap-htsat-unfused"];
    let m = Manifest::compiled().unwrap();
    for id in EVER_SHIPPED {
        assert!(m.model(id).is_ok(), "the manifest dropped model {id}");
    }
    assert!(EVER_SHIPPED.contains(&m.default_model.as_str()));
}

#[test]
fn manifest_rejects_bad_input() {
    let good: serde_json::Value =
        serde_json::from_str(&manifest_json("https://example.com")).unwrap();
    let mutate = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v = good.clone();
        f(&mut v);
        Manifest::parse_with(&v.to_string(), false)
    };
    assert!(mutate(&|_| {}).is_ok());
    assert!(mutate(&|v| v["models"][0]["files"][0]["sha256"] = json!("ABC")).is_err());
    assert!(mutate(&|v| v["models"][0]["files"][0]["path"] = json!("audio_model.onnx")).is_err());
    assert!(mutate(&|v| v["models"][0]["files"][0]["path"] = json!("../x")).is_err());
    assert!(mutate(&|v| v["models"][0]["files"][0]["size"] = json!(0)).is_err());
    assert!(
        mutate(&|v| v["models"][0]["files"][0]["url"] = json!("http://example.com/a")).is_err()
    );
    assert!(
        mutate(&|v| v["models"][0]["files"][0]["url"] = json!("https://u:p@example.com/a"))
            .is_err()
    );
    assert!(mutate(&|v| v["models"][0]["files"][1]["role"] = json!("audio_encoder")).is_err());
    assert!(mutate(&|v| v["models"][0]["id"] = json!("Bad Id")).is_err());
    assert!(mutate(&|v| v["models"][0]["dir"] = json!("..")).is_err());
    // Names Windows cannot create, with or without an extension; look-alikes are fine.
    for reserved in [
        "nul", "con", "aux", "prn", "com1", "lpt9", "con.d", "nul.txt", "ends.",
    ] {
        assert!(
            mutate(&|v| v["models"][0]["dir"] = json!(reserved)).is_err(),
            "{reserved}"
        );
    }
    for fine in ["com10", "console", "com0", "lpt", "nulled.v1"] {
        assert!(
            mutate(&|v| v["models"][0]["dir"] = json!(fine)).is_ok(),
            "{fine}"
        );
    }
    assert!(mutate(&|v| v["default_model"] = json!("nope")).is_err());
    assert!(mutate(&|v| v["schema"] = json!(2)).is_err());
    assert!(
        mutate(&|v| v["models"][0]["files"]
            .as_array_mut()
            .unwrap()
            .pop()
            .map(drop)
            .unwrap_or(()))
        .is_err()
    );
    // The model page is opened in a browser: https on huggingface.co only.
    for page in [
        "http://huggingface.co/x/y",
        "https://example.com/x/y",
        "https://huggingface.co.evil.example/x",
        "https://huggingface.co@evil.example/x",
        "https://user:pw@huggingface.co/x",
        "https://cdn.huggingface.co/x",
        "file:///C:/Windows/System32/calc.exe",
        "not a url",
        "",
    ] {
        assert!(
            mutate(&|v| v["models"][0]["model_page_url"] = json!(page)).is_err(),
            "{page}"
        );
    }
    assert!(
        mutate(&|v| v["models"][0]["model_page_url"] = json!("https://huggingface.co/a/b?x=1"))
            .is_ok()
    );
    // huggingface.co files need a page to send the user to.
    assert!(
        mutate(&|v| {
            for f in v["models"][0]["files"].as_array_mut().unwrap() {
                f["url"] = json!(format!(
                    "https://huggingface.co/x/{}",
                    f["path"].as_str().unwrap()
                ));
            }
            v["models"][0]
                .as_object_mut()
                .unwrap()
                .remove("model_page_url");
        })
        .is_err()
    );
}

#[test]
fn a_github_releases_model_is_just_config() {
    let mut v: serde_json::Value =
        serde_json::from_str(&manifest_json("https://example.com")).unwrap();
    for f in v["models"][0]["files"].as_array_mut().unwrap() {
        f["url"] = json!(format!(
            "https://github.com/KevinMayes22/vibecheck-models/releases/download/v1/{}",
            f["path"].as_str().unwrap().replace('/', "_")
        ));
    }
    v["models"][0]
        .as_object_mut()
        .unwrap()
        .remove("model_page_url");
    let m = Manifest::parse(&v.to_string()).unwrap();
    assert_eq!(m.models.len(), 1);
}

// --- status ---------------------------------------------------------------------------------------------------------

#[test]
fn status_and_verify_never_touch_the_network() {
    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let st = mgr.status(ID).unwrap();
    assert_eq!(st.state, FileState::Missing);
    assert_eq!(st.bytes_to_download, st.total_size);
    assert!(mgr.ready_dir(ID).unwrap().is_none());
    mgr.verify(ID, true, &CancelToken::new(), &mut no_progress)
        .unwrap();
    assert!(matches!(
        mgr.status("nope"),
        Err(ModelsError::UnknownModel(_))
    ));
    assert!(server.requests().is_empty());
}

// --- download -------------------------------------------------------------------------------------------------------

#[test]
fn full_download_verifies_and_is_ready() {
    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let mut reports: Vec<Progress> = Vec::new();
    let st = mgr
        .download_missing(ID, None, &CancelToken::new(), &mut |p| {
            reports.push(p.clone())
        })
        .unwrap();

    assert!(st.is_ready());
    assert!(
        st.files
            .iter()
            .all(|f| f.state == FileState::Ready && f.partial_bytes == 0)
    );
    assert_eq!(st.bytes_to_download, 0);
    let dir = mgr.ready_dir(ID).unwrap().unwrap();
    assert_files_equal_bodies(&dir);
    assert!(leftovers(&dir).is_empty());
    assert!(ModelFiles::in_dir(&dir).missing().is_empty());

    // Progress: monotonic overall, ends complete, both phases seen, final report is the whole model.
    let total = st.total_size;
    assert!(
        reports
            .iter()
            .all(|p| p.overall_total == total && p.model_id == ID)
    );
    assert!(
        reports
            .windows(2)
            .all(|w| w[0].overall_done <= w[1].overall_done)
    );
    assert!(reports.iter().any(|p| p.phase == Phase::Downloading));
    assert!(reports.iter().any(|p| p.phase == Phase::Verifying));
    assert_eq!(reports.last().map(|p| p.overall_done), Some(total));

    // A second call has nothing to do and does not touch the network; status stays Ready without hashing.
    let before = server.requests().len();
    assert!(download(&mgr, None).unwrap().is_ready());
    assert_eq!(server.requests().len(), before);
    assert_eq!(server.requests().len(), 4);
    // Every request is a plain GET without credentials.
    assert!(
        server
            .requests()
            .iter()
            .all(|r| !r.headers.contains_key("authorization"))
    );
    assert!(
        server
            .requests()
            .iter()
            .all(|r| r.headers.get("accept-encoding").map(String::as_str) == Some("identity"))
    );
}

#[test]
fn download_resumes_after_a_dropped_connection() {
    let audio_hits = Arc::new(AtomicUsize::new(0));
    let hits = Arc::clone(&audio_hits);
    let server = TestServer::start(move |req, _| {
        let reply = plain(req, 0);
        if req.path.ends_with(AUDIO) && hits.fetch_add(1, Ordering::SeqCst) == 0 {
            return reply.cut(100_000);
        }
        reply
    });
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let st = download(&mgr, None).unwrap();
    assert!(st.is_ready());
    assert_files_equal_bodies(&mgr.model_dir(ID).unwrap());

    let audio: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|r| r.path.ends_with(AUDIO))
        .collect();
    assert_eq!(audio.len(), 2);
    assert!(!audio[0].headers.contains_key("range"));
    let range = audio[1].headers.get("range").cloned().unwrap();
    let from: usize = range
        .trim_start_matches("bytes=")
        .trim_end_matches('-')
        .parse()
        .unwrap();
    assert!(from > 0 && from <= 100_000, "resumed from {from}");
}

#[test]
fn cancel_keeps_the_partial_file_and_the_next_call_resumes() {
    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let dir = mgr.model_dir(ID).unwrap();
    let audio = body_of(AUDIO);
    let part = part_path(&dir.join(AUDIO));
    fs::create_dir_all(part.parent().unwrap()).unwrap();
    fs::write(&part, &audio[..100_000]).unwrap();

    let st = mgr.status(ID).unwrap();
    assert_eq!(st.files[0].state, FileState::Missing);
    assert_eq!(st.files[0].partial_bytes, 100_000);
    assert_eq!(st.bytes_to_download, st.total_size - 100_000);

    let cancel = CancelToken::new();
    let c = cancel.clone();
    let err = mgr
        .download_missing(ID, None, &cancel, &mut |_| c.cancel())
        .unwrap_err();
    assert!(matches!(err, ModelsError::Cancelled), "{err:?}");
    assert_eq!(fs::metadata(&part).unwrap().len(), 100_000);
    assert!(!dir.join(AUDIO).exists());
    assert!(!mgr.status(ID).unwrap().is_ready());

    let st = download(&mgr, None).unwrap();
    assert!(st.is_ready());
    assert_files_equal_bodies(&dir);
    let audio_reqs: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|r| r.path.ends_with(AUDIO))
        .collect();
    assert_eq!(audio_reqs.len(), 1, "cancelled run made no request");
    assert_eq!(
        audio_reqs[0].headers.get("range").map(String::as_str),
        Some("bytes=100000-")
    );
}

#[test]
fn server_that_ignores_range_restarts_the_file() {
    let server = TestServer::start(|req, _| match req.path.strip_prefix("/m/") {
        Some(p) => Reply::ok(body_of(p)),
        None => Reply::status(404),
    });
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let dir = mgr.model_dir(ID).unwrap();
    let part = part_path(&dir.join(AUDIO));
    fs::create_dir_all(part.parent().unwrap()).unwrap();
    fs::write(&part, &body_of(AUDIO)[..5_000]).unwrap();
    assert!(download(&mgr, None).unwrap().is_ready());
    assert_files_equal_bodies(&dir);
}

#[test]
fn bad_range_answers_restart_from_scratch() {
    // 416 whenever a Range is sent, full body otherwise.
    let server = TestServer::start(|req, _| match req.path.strip_prefix("/m/") {
        Some(_) if req.headers.contains_key("range") => Reply::status(416),
        Some(p) => Reply::ok(body_of(p)),
        None => Reply::status(404),
    });
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let part = part_path(&mgr.model_dir(ID).unwrap().join(TEXT));
    fs::create_dir_all(part.parent().unwrap()).unwrap();
    fs::write(&part, b"stale partial bytes").unwrap();
    assert!(download(&mgr, None).unwrap().is_ready());
}

#[test]
fn wrong_content_is_rejected_and_discarded() {
    // Right size, wrong bytes.
    let server = TestServer::start(|req, i| {
        let mut r = plain(req, i);
        if req.path.ends_with(TEXT) {
            r.body = bytes(99, r.body.len());
        }
        r
    });
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let err = download(&mgr, None).unwrap_err();
    match err {
        ModelsError::HashMismatch {
            path,
            expected,
            actual,
        } => {
            assert_eq!(path, TEXT);
            assert_eq!(expected, sha(&body_of(TEXT)));
            assert_ne!(expected, actual);
        }
        other => panic!("{other:?}"),
    }
    let dir = mgr.model_dir(ID).unwrap();
    assert!(!dir.join(TEXT).exists());
    assert!(
        leftovers(&dir).is_empty(),
        "bad download must not leave a .part"
    );
    let st = mgr.status(ID).unwrap();
    assert_eq!(
        st.files[0].state,
        FileState::Ready,
        "the audio file finished before"
    );
    assert_eq!(st.files[1].state, FileState::Missing);
    // Hash mismatches are not retried: one request for the bad file.
    assert_eq!(
        server
            .requests()
            .iter()
            .filter(|r| r.path.ends_with(TEXT))
            .count(),
        1
    );
}

#[test]
fn wrong_size_is_rejected() {
    let server = TestServer::start(|req, i| {
        let mut r = plain(req, i);
        if req.path.ends_with(TOKENIZER) {
            r.body.push(0);
        }
        r
    });
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let err = download(&mgr, None).unwrap_err();
    assert!(
        matches!(err, ModelsError::SizeMismatch { ref path, .. } if path == TOKENIZER),
        "{err:?}"
    );
    assert!(leftovers(&mgr.model_dir(ID).unwrap()).is_empty());
}

#[test]
fn corrupt_file_on_disk_is_found_and_replaced() {
    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    assert!(download(&mgr, None).unwrap().is_ready());
    let dir = mgr.model_dir(ID).unwrap();

    // Same size, different bytes: only a hash can tell.
    fs::write(dir.join(TOKENIZER), bytes(77, 2_000)).unwrap();
    assert_eq!(mgr.status(ID).unwrap().files[2].state, FileState::Verifying);
    let st = mgr
        .verify(ID, false, &CancelToken::new(), &mut no_progress)
        .unwrap();
    assert_eq!(st.files[2].state, FileState::Corrupt);
    assert_eq!(st.state, FileState::Corrupt);
    assert!(
        st.files
            .iter()
            .enumerate()
            .all(|(i, f)| i == 2 || f.state == FileState::Ready)
    );
    // Remembered without re-hashing.
    assert_eq!(mgr.status(ID).unwrap().files[2].state, FileState::Corrupt);

    // A truncated file is Corrupt at once.
    fs::write(dir.join(PREPROC), b"short").unwrap();
    assert_eq!(mgr.status(ID).unwrap().files[3].state, FileState::Corrupt);

    let before = server.requests().len();
    assert!(download(&mgr, None).unwrap().is_ready());
    assert_files_equal_bodies(&dir);
    let new: Vec<_> = server
        .requests()
        .into_iter()
        .skip(before)
        .map(|r| r.path)
        .collect();
    assert_eq!(
        new.len(),
        2,
        "only the two corrupt files are fetched: {new:?}"
    );
}

#[test]
fn files_placed_by_hand_are_verified_not_downloaded() {
    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let dir = mgr.model_dir(ID).unwrap();
    for (_, path, body) in bodies() {
        fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        fs::write(dir.join(path), body).unwrap();
    }
    assert_eq!(mgr.status(ID).unwrap().state, FileState::Verifying);
    assert!(download(&mgr, None).unwrap().is_ready());
    assert!(server.requests().is_empty());
}

#[test]
fn status_shows_the_file_in_flight_and_a_second_operation_is_busy() {
    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let mut busy = None;
    let mut seen = Vec::new();
    mgr.download_missing(ID, None, &CancelToken::new(), &mut |p| {
        if busy.is_none() {
            busy = Some(download(&mgr, None).err());
        }
        if let Ok(st) = mgr.status(ID)
            && let Some(f) = st.files.iter().find(|f| f.path == p.path)
        {
            seen.push((p.phase, f.state));
        }
    })
    .unwrap();
    assert!(matches!(busy, Some(Some(ModelsError::Busy { .. }))));
    assert!(seen.contains(&(Phase::Downloading, FileState::Downloading)));
    assert!(seen.contains(&(Phase::Verifying, FileState::Verifying)));
    // The slot is free again.
    assert!(download(&mgr, None).unwrap().is_ready());
}

// --- HF terms / token -----------------------------------------------------------------------------------------------

#[test]
fn http_401_and_403_from_the_model_host_need_terms_or_a_token() {
    for status in [401u16, 403] {
        let server = TestServer::start(move |_, _| Reply::status(status));
        let tmp = tempfile::tempdir().unwrap();
        let mgr = manager(tmp.path(), &server.base());
        match download(&mgr, None).unwrap_err() {
            ModelsError::NeedsTermsOrToken {
                model_id,
                model_page_url,
                token_sent,
            } => {
                assert_eq!(model_id, ID);
                assert_eq!(model_page_url, PAGE);
                assert!(!token_sent);
            }
            other => panic!("{status}: {other:?}"),
        }
        // With a token that gets rejected the error says so, and it is not retried.
        let token = Secret::new(TOKEN).unwrap();
        let err = download(&mgr, Some(&token)).unwrap_err();
        assert!(
            matches!(
                err,
                ModelsError::NeedsTermsOrToken {
                    token_sent: true,
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(!format!("{err:?} {err}").contains(TOKEN));
        assert_eq!(server.requests().len(), 2);
    }
}

#[test]
fn other_http_errors_are_plain_http_errors() {
    let server = TestServer::start(|_, _| Reply::status(404));
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let err = download(&mgr, None).unwrap_err();
    assert!(
        matches!(err, ModelsError::Http { status: 404, .. }),
        "{err:?}"
    );
    assert_eq!(server.requests().len(), 1, "404 is not retried");
}

#[test]
fn server_errors_are_retried_then_succeed() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = Arc::clone(&hits);
    let server = TestServer::start(move |req, i| {
        if h.fetch_add(1, Ordering::SeqCst) < 2 {
            Reply::status(503)
        } else {
            plain(req, i)
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    assert!(download(&mgr, None).unwrap().is_ready());
}

#[test]
fn token_is_sent_as_bearer_to_the_model_host_including_same_host_redirects() {
    let server = TestServer::start(|req, i| {
        if let Some(p) = req.path.strip_prefix("/m/") {
            // Relative redirect on the same host, as huggingface.co does for small files.
            return Reply::redirect(&format!("/real/{p}"));
        }
        match req.path.strip_prefix("/real/") {
            Some(p) => Reply::ranged(req, &body_of(p)),
            None => plain(req, i),
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let token = Secret::new(&format!("  {TOKEN}\n")).unwrap();
    assert!(download(&mgr, Some(&token)).unwrap().is_ready());
    let reqs = server.requests();
    assert_eq!(reqs.len(), 8);
    let want = format!("Bearer {TOKEN}");
    assert!(
        reqs.iter()
            .all(|r| r.headers.get("authorization") == Some(&want))
    );
}

#[test]
fn token_is_dropped_when_a_redirect_leaves_the_model_host_and_range_is_kept() {
    // 127.0.0.1 (token host) redirects to localhost (not a token host), like huggingface.co -> *.hf.co CDN.
    let cdn_base = Arc::new(Mutex::new(String::new()));
    let cb = Arc::clone(&cdn_base);
    let server = TestServer::start(move |req, i| {
        if let Some(p) = req.path.strip_prefix("/m/") {
            return Reply::redirect(&format!(
                "{}/cdn/{p}?X-Amz-Signature=sig",
                cb.lock().unwrap()
            ));
        }
        match req.path.strip_prefix("/cdn/") {
            Some(p) => Reply::ranged(req, &body_of(p.split('?').next().unwrap_or(p))),
            None => plain(req, i),
        }
    });
    *cdn_base.lock().unwrap() = server.base_localhost();
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let part = part_path(&mgr.model_dir(ID).unwrap().join(AUDIO));
    fs::create_dir_all(part.parent().unwrap()).unwrap();
    fs::write(&part, &body_of(AUDIO)[..1_000]).unwrap();

    let token = Secret::new(TOKEN).unwrap();
    assert!(download(&mgr, Some(&token)).unwrap().is_ready());
    assert_files_equal_bodies(&mgr.model_dir(ID).unwrap());

    let reqs = server.requests();
    let (first_hop, cdn): (Vec<_>, Vec<_>) = reqs.iter().partition(|r| r.path.starts_with("/m/"));
    assert_eq!(first_hop.len(), 4);
    assert_eq!(cdn.len(), 4);
    let want = format!("Bearer {TOKEN}");
    assert!(
        first_hop
            .iter()
            .all(|r| r.headers.get("authorization") == Some(&want))
    );
    assert!(
        cdn.iter().all(|r| !r.headers.contains_key("authorization")),
        "the token must not follow a redirect off the model host"
    );
    // The resumed file asked for its tail on both hops.
    let audio_cdn = cdn.iter().find(|r| r.path.contains("audio_model")).unwrap();
    assert_eq!(
        audio_cdn.headers.get("range").map(String::as_str),
        Some("bytes=1000-")
    );
}

#[test]
fn token_is_never_sent_to_a_host_that_is_not_a_token_host() {
    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    // File URLs on localhost; only 127.0.0.1 is trusted.
    let mgr = manager(tmp.path(), &server.base_localhost());
    let token = Secret::new(TOKEN).unwrap();
    assert!(download(&mgr, Some(&token)).unwrap().is_ready());
    assert_eq!(server.requests().len(), 4);
    assert!(
        server
            .requests()
            .iter()
            .all(|r| !r.headers.contains_key("authorization"))
    );
}

#[test]
fn a_403_after_leaving_the_model_host_is_a_plain_error() {
    // A signed CDN link that expired: not "accept the terms", so no NeedsTermsOrToken.
    let cdn_base = Arc::new(Mutex::new(String::new()));
    let cb = Arc::clone(&cdn_base);
    let server = TestServer::start(move |req, _| {
        if req.path.starts_with("/m/") {
            Reply::redirect(&format!("{}/cdn/x", cb.lock().unwrap()))
        } else {
            Reply::status(403)
        }
    });
    *cdn_base.lock().unwrap() = server.base_localhost();
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let err = download(&mgr, None).unwrap_err();
    assert!(
        matches!(err, ModelsError::Http { status: 403, .. }),
        "{err:?}"
    );
}

#[test]
fn redirect_loops_and_non_https_redirects_are_refused() {
    let server = TestServer::start(|req, _| Reply::redirect(&req.path));
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let err = download(&mgr, None).unwrap_err();
    assert!(
        matches!(&err, ModelsError::Refused(m) if m.contains("redirects")),
        "{err:?}"
    );

    // With the production config a plain-http URL is refused before any request is made.
    let server = TestServer::start(plain);
    let manifest = Manifest::parse_with(&manifest_json(&server.base()), true).unwrap();
    let mgr =
        ModelManager::with_manifest(tmp.path().join("prod"), manifest).with_http(HttpConfig {
            retry_delay: Duration::ZERO,
            ..HttpConfig::default()
        });
    let err = download(&mgr, None).unwrap_err();
    assert!(
        matches!(&err, ModelsError::Refused(m) if m.contains("non-https")),
        "{err:?}"
    );
    assert!(server.requests().is_empty());
}

#[test]
fn secret_and_errors_do_not_leak_the_token() {
    let s = Secret::new(TOKEN).unwrap();
    assert!(!format!("{s:?}").contains(TOKEN));
    assert!(Secret::new("").is_err());
    assert!(Secret::new("has space").is_err());
    assert!(Secret::new("new\nline").is_err());
    assert!(Secret::new(&"x".repeat(513)).is_err());

    let store = MemoryTokenStore::default();
    assert!(store.get().unwrap().is_none());
    store.set(&s).unwrap();
    assert_eq!(store.get().unwrap(), Some(s));
    store.clear().unwrap();
    store.clear().unwrap();
    assert!(store.get().unwrap().is_none());
}

/// Touches the real Windows Credential Manager (under a throw-away name): `cargo test -- --ignored credential`.
#[test]
#[ignore = "uses the real Windows Credential Manager"]
fn credential_manager_round_trip() {
    let store = CredentialManagerStore::with_names("VibeCheck-test", "vc12-roundtrip").unwrap();
    store.clear().unwrap();
    assert!(store.get().unwrap().is_none());
    let t = Secret::new("hf_roundtrip_value").unwrap();
    store.set(&t).unwrap();
    assert_eq!(store.get().unwrap(), Some(t));
    assert_eq!(store.persistence().as_deref(), Some("Local"));
    store.clear().unwrap();
    assert!(store.get().unwrap().is_none());
}

// --- import ---------------------------------------------------------------------------------------------------------

fn write_layout(dir: &Path) {
    for (_, path, body) in bodies() {
        let p = dir.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
}

fn import(mgr: &ModelManager, sources: &[PathBuf]) -> (ImportReport, ModelStatus) {
    mgr.import(ID, sources, &CancelToken::new(), &mut no_progress)
        .unwrap()
}

#[test]
fn import_from_a_folder_in_the_model_layout() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("usb");
    write_layout(&src);
    let mgr = manager(&tmp.path().join("models"), "http://127.0.0.1:9");
    let mut reports = Vec::new();
    let (report, st) = mgr
        .import(ID, &[src], &CancelToken::new(), &mut |p| {
            reports.push(p.clone())
        })
        .unwrap();
    assert!(st.is_ready());
    assert_eq!(report.imported.len(), 4);
    assert!(report.rejected.is_empty() && report.not_found.is_empty());
    assert_files_equal_bodies(&mgr.model_dir(ID).unwrap());
    assert!(leftovers(&mgr.model_dir(ID).unwrap()).is_empty());
    assert!(reports.iter().all(|p| p.phase == Phase::Importing));
    assert_eq!(reports.last().map(|p| p.overall_done), Some(st.total_size));
    // Importing again changes nothing.
    let (again, _) = import(&mgr, &[tmp.path().join("usb")]);
    assert_eq!(again.already_ready.len(), 4);
    assert!(again.imported.is_empty());
}

#[test]
fn import_from_a_flat_folder_and_single_files() {
    let tmp = tempfile::tempdir().unwrap();
    let flat = tmp.path().join("flat");
    fs::create_dir_all(&flat).unwrap();
    for (_, path, body) in bodies() {
        let name = path.rsplit('/').next().unwrap();
        fs::write(flat.join(name), body).unwrap();
    }
    let mgr = manager(&tmp.path().join("m1"), "http://127.0.0.1:9");
    assert!(import(&mgr, std::slice::from_ref(&flat)).1.is_ready());

    // Two single files given by hand; the rest stays missing.
    let mgr = manager(&tmp.path().join("m2"), "http://127.0.0.1:9");
    let (report, st) = import(
        &mgr,
        &[flat.join("audio_model.onnx"), flat.join("tokenizer.json")],
    );
    assert_eq!(
        report.imported,
        vec![AUDIO.to_owned(), TOKENIZER.to_owned()]
    );
    assert_eq!(report.not_found, vec![TEXT.to_owned(), PREPROC.to_owned()]);
    assert_eq!(st.state, FileState::Missing);
    // The rest arrives with a second import.
    assert!(import(&mgr, &[flat]).1.is_ready());
}

#[test]
fn import_rejects_wrong_files() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_layout(&src);
    fs::write(src.join(TEXT), bytes(5, 120_000)).unwrap(); // right size, wrong content
    fs::write(src.join(TOKENIZER), b"short").unwrap(); // wrong size
    let mgr = manager(&tmp.path().join("models"), "http://127.0.0.1:9");
    let (report, st) = import(&mgr, std::slice::from_ref(&src));
    assert_eq!(report.imported, vec![AUDIO.to_owned(), PREPROC.to_owned()]);
    assert_eq!(report.rejected.len(), 2);
    assert!(
        report
            .rejected
            .iter()
            .any(|r| r.file == TEXT && r.source == src.join(TEXT))
    );
    assert_eq!(
        report.not_found,
        vec![TEXT.to_owned(), TOKENIZER.to_owned()]
    );
    let dir = mgr.model_dir(ID).unwrap();
    assert!(!dir.join(TEXT).exists() && !dir.join(TOKENIZER).exists());
    assert!(leftovers(&dir).is_empty());
    assert_eq!(st.files[1].state, FileState::Missing);
}

#[test]
fn import_can_be_cancelled_and_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_layout(&src);
    let mgr = manager(&tmp.path().join("models"), "http://127.0.0.1:9");
    let cancel = CancelToken::new();
    let c = cancel.clone();
    let err = mgr
        .import(ID, &[src], &cancel, &mut |_| c.cancel())
        .unwrap_err();
    assert!(matches!(err, ModelsError::Cancelled));
    assert!(leftovers(&mgr.model_dir(ID).unwrap()).is_empty());
    assert!(!mgr.status(ID).unwrap().is_ready());
}

#[test]
fn importing_from_the_models_directory_itself_is_harmless() {
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(&tmp.path().join("models"), "http://127.0.0.1:9");
    let dir = mgr.model_dir(ID).unwrap();
    write_layout(&dir);
    let (report, st) = import(&mgr, std::slice::from_ref(&dir));
    assert!(report.imported.is_empty());
    assert_eq!(
        report.not_found.len(),
        4,
        "nothing to copy, but nothing destroyed either"
    );
    assert_files_equal_bodies(&dir);
    assert_eq!(st.state, FileState::Verifying);
}

#[test]
fn imported_model_is_hashed_once_and_then_ready() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_layout(&src);
    let mgr = manager(&tmp.path().join("models"), "http://127.0.0.1:9");
    import(&mgr, &[src]);
    // Full verify re-hashes everything and agrees.
    let st = mgr
        .verify(ID, true, &CancelToken::new(), &mut no_progress)
        .unwrap();
    assert!(st.is_ready());
}

use std::sync::Mutex;

// --- review fixes (round 1) -------------------------------------------------------------------------------------------

const SIG: &str = "SUPERSECRETSIGNATURE";

fn manager_with(root: &Path, base: &str, suffix: &str, cfg: HttpConfig) -> ModelManager {
    let manifest = Manifest::parse_with(&manifest_json_with(base, suffix), true).unwrap();
    ModelManager::with_manifest(root, manifest).with_http(cfg)
}

/// Like [`plain`] but ignores a query string on the request path.
fn plain_q(req: &Req, i: usize) -> Reply {
    let mut r = req.clone();
    r.path = req.path.split('?').next().unwrap_or("").to_owned();
    plain(&r, i)
}

fn audio_requests(server: &TestServer) -> Vec<Req> {
    server
        .requests()
        .into_iter()
        .filter(|r| r.path.contains(AUDIO))
        .collect()
}

type Handler = Box<dyn Fn(&Req, usize) -> Reply + Send + Sync>;

#[test]
fn signed_url_queries_never_appear_in_errors() {
    let suffix = format!("?X-Amz-Signature={SIG}");
    let cfg = HttpConfig {
        retries: 0,
        ..test_http()
    };
    let check = |err: &ModelsError, what: &str| {
        for text in [err.to_string(), format!("{err:?}")] {
            assert!(!text.contains(SIG), "{what}: {text}");
            assert!(!text.contains("X-Amz"), "{what}: {text}");
        }
    };

    // Connection refused: nothing listens on the port any more.
    let closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://127.0.0.1:{}", l.local_addr().unwrap().port())
    };
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager_with(tmp.path(), &closed, &suffix, cfg.clone());
    let err = download(&mgr, None).unwrap_err();
    assert!(matches!(err, ModelsError::Network(_)), "{err:?}");
    check(&err, "connect");

    // Connection cut in the middle of the body.
    let server = TestServer::start(|req, i| plain_q(req, i).cut(1_000));
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager_with(tmp.path(), &server.base(), &suffix, cfg.clone());
    let err = download(&mgr, None).unwrap_err();
    assert!(matches!(err, ModelsError::Network(_)), "{err:?}");
    check(&err, "cut body");

    // HTTP error, redirect loop and a redirect to an unusable target.
    let handlers: Vec<(&str, Handler)> = vec![
        ("500", Box::new(|_, _| Reply::status(500))),
        ("loop", Box::new(|req, _| Reply::redirect(&req.path))),
        (
            "ftp",
            Box::new(|_, _| Reply::redirect("ftp://x.example/a?sig=1")),
        ),
    ];
    for (what, handler) in handlers {
        let server = TestServer::start(handler);
        let tmp = tempfile::tempdir().unwrap();
        let mgr = manager_with(tmp.path(), &server.base(), &suffix, cfg.clone());
        let err = download(&mgr, None).unwrap_err();
        check(&err, what);
    }

    // Terms page fallback when the manifest has no model page.
    let server = TestServer::start(|_, _| Reply::status(403));
    let mut v: serde_json::Value =
        serde_json::from_str(&manifest_json_with(&server.base(), &suffix)).unwrap();
    v["models"][0]
        .as_object_mut()
        .unwrap()
        .remove("model_page_url");
    let tmp = tempfile::tempdir().unwrap();
    let mgr = ModelManager::with_manifest(
        tmp.path(),
        Manifest::parse_with(&v.to_string(), true).unwrap(),
    )
    .with_http(cfg);
    let err = download(&mgr, None).unwrap_err();
    assert!(
        matches!(err, ModelsError::NeedsTermsOrToken { .. }),
        "{err:?}"
    );
    check(&err, "terms fallback");
}

#[test]
fn retry_budget_resets_while_the_partial_file_grows() {
    // Six drops (more than the three retries), each after 40 kB of new data: still completes.
    let hits = Arc::new(AtomicUsize::new(0));
    let h = Arc::clone(&hits);
    let server = TestServer::start(move |req, i| {
        let reply = plain(req, i);
        if req.path.ends_with(AUDIO) && h.fetch_add(1, Ordering::SeqCst) < 6 {
            return reply.cut(40_000);
        }
        reply
    });
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    assert!(download(&mgr, None).unwrap().is_ready());
    assert_files_equal_bodies(&mgr.model_dir(ID).unwrap());
    assert_eq!(audio_requests(&server).len(), 7);

    // Without any progress the budget still runs out: 1 try + 3 retries.
    let server = TestServer::start(|req, i| plain(req, i).cut(0));
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let err = download(&mgr, None).unwrap_err();
    assert!(matches!(err, ModelsError::Network(_)), "{err:?}");
    assert_eq!(audio_requests(&server).len(), 4);
}

#[test]
fn policy_refusals_are_not_retried() {
    let cfg = HttpConfig {
        retry_delay: Duration::from_secs(30),
        max_redirects: 2,
        ..test_http()
    };
    let started = Instant::now();

    let server = TestServer::start(|req, _| Reply::redirect(&req.path));
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager_with(tmp.path(), &server.base(), "", cfg.clone());
    let err = download(&mgr, None).unwrap_err();
    assert!(matches!(err, ModelsError::Refused(_)), "{err:?}");
    assert_eq!(server.requests().len(), 3, "one attempt: 1 + 2 redirects");

    let server = TestServer::start(|_, _| Reply::redirect("ftp://example.com/x"));
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager_with(tmp.path(), &server.base(), "", cfg.clone());
    let err = download(&mgr, None).unwrap_err();
    assert!(matches!(err, ModelsError::Refused(_)), "{err:?}");
    assert_eq!(server.requests().len(), 1);

    let server = TestServer::start(|_, _| Reply::status(302));
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager_with(tmp.path(), &server.base(), "", cfg);
    let err = download(&mgr, None).unwrap_err();
    assert!(
        matches!(err, ModelsError::Refused(_)),
        "no Location: {err:?}"
    );
    assert_eq!(server.requests().len(), 1);

    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    let prod = HttpConfig {
        retry_delay: Duration::from_secs(30),
        ..HttpConfig::default()
    };
    let mgr = manager_with(tmp.path(), &server.base(), "", prod);
    let err = download(&mgr, None).unwrap_err();
    assert!(matches!(err, ModelsError::Refused(_)), "{err:?}");
    assert!(server.requests().is_empty());

    assert!(
        started.elapsed() < Duration::from_secs(20),
        "a refusal must not sleep before retrying"
    );
}

#[test]
fn a_bad_resumed_partial_file_is_refetched_not_reported() {
    // Garbage prefix: resumed with a Range request, fails the hash, then fetched whole.
    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let dir = mgr.model_dir(ID).unwrap();
    fs::create_dir_all(dir.join("onnx")).unwrap();
    fs::write(part_path(&dir.join(AUDIO)), bytes(98, 50_000)).unwrap();
    assert!(download(&mgr, None).unwrap().is_ready());
    assert_files_equal_bodies(&dir);
    let audio = audio_requests(&server);
    assert_eq!(audio.len(), 2);
    assert_eq!(
        audio[0].headers.get("range").map(String::as_str),
        Some("bytes=50000-")
    );
    assert!(!audio[1].headers.contains_key("range"));
    assert!(leftovers(&dir).is_empty());

    // Complete but wrong partial file: no resume request is possible, the whole file is fetched.
    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let dir = mgr.model_dir(ID).unwrap();
    fs::create_dir_all(dir.join("onnx")).unwrap();
    fs::write(part_path(&dir.join(AUDIO)), bytes(98, 300_000)).unwrap();
    assert!(download(&mgr, None).unwrap().is_ready());
    assert_files_equal_bodies(&dir);
    let audio = audio_requests(&server);
    assert_eq!(audio.len(), 1);
    assert!(!audio[0].headers.contains_key("range"));

    // A server that really serves wrong bytes: after the one re-fetch the mismatch is reported.
    let server = TestServer::start(|req, i| {
        if req.path.ends_with(AUDIO) {
            Reply::ranged(req, &bytes(99, 300_000))
        } else {
            plain(req, i)
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let dir = mgr.model_dir(ID).unwrap();
    fs::create_dir_all(dir.join("onnx")).unwrap();
    fs::write(part_path(&dir.join(AUDIO)), bytes(98, 50_000)).unwrap();
    let err = download(&mgr, None).unwrap_err();
    assert!(matches!(err, ModelsError::HashMismatch { .. }), "{err:?}");
    assert_eq!(audio_requests(&server).len(), 2);
    assert!(leftovers(&dir).is_empty());
}

#[test]
fn a_locked_partial_file_means_busy() {
    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let dir = mgr.model_dir(ID).unwrap();
    fs::create_dir_all(dir.join("onnx")).unwrap();
    let part = part_path(&dir.join(AUDIO));
    // Another process (here: another handle) is downloading into this file.
    let held = File::create(&part).unwrap();
    held.lock().unwrap();
    let err = download(&mgr, None).unwrap_err();
    assert!(
        matches!(&err, ModelsError::Busy { model_id } if model_id == ID),
        "{err:?}"
    );
    assert!(part.exists(), "the other download's file is left alone");
    assert!(audio_requests(&server).is_empty());

    drop(held);
    assert!(download(&mgr, None).unwrap().is_ready());
    assert_files_equal_bodies(&dir);
}

#[test]
fn a_403_after_a_same_host_redirect_still_needs_terms_or_a_token() {
    let server = TestServer::start(|req, _| {
        if req.path.starts_with("/m/") {
            Reply::redirect("/gate/x")
        } else {
            Reply::status(403)
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    let token = Secret::new(TOKEN).unwrap();
    let err = download(&mgr, Some(&token)).unwrap_err();
    assert!(
        matches!(
            &err,
            ModelsError::NeedsTermsOrToken {
                token_sent: true,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn a_failed_import_leaves_a_resumable_download_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(&tmp.path().join("models"), "http://127.0.0.1:9");
    let dir = mgr.model_dir(ID).unwrap();
    fs::create_dir_all(dir.join("onnx")).unwrap();
    let part = part_path(&dir.join(AUDIO));
    let partial = body_of(AUDIO)[..10_000].to_vec();
    fs::write(&part, &partial).unwrap();

    // Right size, wrong content: rejected.
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("audio_model.onnx"), bytes(77, 300_000)).unwrap();
    let (report, _) = import(&mgr, std::slice::from_ref(&src));
    assert_eq!(report.rejected.len(), 1);
    assert_eq!(fs::read(&part).unwrap(), partial);
    assert!(!import_path(&dir.join(AUDIO)).exists());

    // Cancelled import.
    write_layout(&src);
    let cancel = CancelToken::new();
    let c = cancel.clone();
    let err = mgr
        .import(ID, &[src], &cancel, &mut |_| c.cancel())
        .unwrap_err();
    assert!(matches!(err, ModelsError::Cancelled));
    assert_eq!(fs::read(&part).unwrap(), partial);
    assert!(!import_path(&dir.join(AUDIO)).exists());
}

#[test]
fn single_files_are_matched_by_size_and_hash_when_the_name_differs() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("downloads");
    fs::create_dir_all(&src).unwrap();
    let audio = src.join("audio_model (1).onnx");
    let text = src.join("text.onnx.download");
    let unrelated = src.join("notes.txt");
    fs::write(&audio, body_of(AUDIO)).unwrap();
    fs::write(&text, body_of(TEXT)).unwrap();
    fs::write(&unrelated, b"not a model").unwrap();
    let mgr = manager(&tmp.path().join("models"), "http://127.0.0.1:9");
    let (report, st) = import(&mgr, &[audio, text, unrelated]);
    assert_eq!(report.imported, vec![AUDIO.to_owned(), TEXT.to_owned()]);
    assert_eq!(
        report.not_found,
        vec![TOKENIZER.to_owned(), PREPROC.to_owned()]
    );
    assert!(report.rejected.is_empty());
    assert_eq!(st.state, FileState::Missing);

    // A same-size file with other content is still refused by the hash.
    let fake = src.join("whatever.bin");
    fs::write(&fake, bytes(5, 2_000)).unwrap();
    let (report, _) = import(&mgr, &[fake]);
    assert_eq!(report.rejected.len(), 1);
    assert!(!mgr.model_dir(ID).unwrap().join(TOKENIZER).exists());
}

// --- deleting an old model (VC-21) ----------------------------------------------------------------------------------

#[test]
fn delete_model_removes_its_folder_and_waits_for_a_running_operation() {
    let server = TestServer::start(plain);
    let tmp = tempfile::tempdir().unwrap();
    let mgr = manager(tmp.path(), &server.base());
    assert!(download(&mgr, None).unwrap().is_ready());
    let dir = mgr.model_dir(ID).unwrap();
    assert!(dir.is_dir());

    // Busy while another operation on the model holds its slot; nothing is removed.
    let op = mgr.begin(ID).unwrap();
    assert!(matches!(
        mgr.delete_model(ID),
        Err(ModelsError::Busy { .. })
    ));
    assert!(dir.is_dir());
    drop(op);

    mgr.delete_model(ID).unwrap();
    assert!(!dir.exists());
    assert_eq!(mgr.status(ID).unwrap().state, FileState::Missing);
    // Gone already: fine. Unknown ids are refused.
    mgr.delete_model(ID).unwrap();
    assert!(matches!(
        mgr.delete_model("no-such-model"),
        Err(ModelsError::UnknownModel(_))
    ));
    assert!(tmp.path().is_dir(), "the models root itself stays");
}

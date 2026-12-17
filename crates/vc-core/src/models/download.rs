//! HTTP side of the downloader: manual redirect following (so the HF token never leaves huggingface.co), resumable
//! Range downloads into `.part` files, size and SHA-256 verification, atomic rename.
//!
//! `reqwest` is used only here. Nothing in this module runs unless [`ModelManager::download_missing`] is called.
//!
//! [`ModelManager::download_missing`]: super::ModelManager::download_missing

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::Url;
use reqwest::blocking::{Client, Response};
use reqwest::header::{
    ACCEPT_ENCODING, AUTHORIZATION, CONTENT_RANGE, HeaderValue, LOCATION, RANGE,
};
use reqwest::redirect::Policy;

use super::error::ModelsError;
use super::manifest::{FileSpec, ModelSpec};
use super::state::{CancelToken, Phase, Reporter, file_len, part_path, sha256_file};
use super::token::Secret;

/// Network behaviour. The defaults are what the app uses; tests point them at a local server.
#[derive(Debug, Clone)]
pub struct HttpConfig {
    /// `User-Agent` header.
    pub user_agent: String,
    /// Timeout for establishing a connection.
    pub connect_timeout: Duration,
    /// Timeout for waiting on the server (each read, not the whole download).
    pub io_timeout: Duration,
    /// Redirects followed per request.
    pub max_redirects: usize,
    /// How often a file is retried (resuming) after a network error or a 5xx/408/429 answer.
    pub retries: u32,
    /// Base delay between retries (multiplied by the attempt number).
    pub retry_delay: Duration,
    /// Hosts that may receive the HF token (the host itself and its subdomains).
    pub token_hosts: Vec<String>,
    /// Refuse non-https URLs (including redirects to them) and never send the token over plain http.
    pub require_https: bool,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            user_agent: format!("VibeCheck/{}", env!("CARGO_PKG_VERSION")),
            connect_timeout: Duration::from_secs(20),
            io_timeout: Duration::from_secs(60),
            max_redirects: 8,
            retries: 3,
            retry_delay: Duration::from_secs(2),
            token_hosts: vec!["huggingface.co".to_owned()],
            require_https: true,
        }
    }
}

impl HttpConfig {
    /// Whether `url` is on a host that may receive the token (ignores the scheme).
    pub(crate) fn is_token_host(&self, url: &Url) -> bool {
        let Some(host) = url.host_str() else {
            return false;
        };
        let host = host.to_ascii_lowercase();
        self.token_hosts.iter().any(|t| {
            host == *t
                || host
                    .strip_suffix(t.as_str())
                    .is_some_and(|prefix| prefix.ends_with('.'))
        })
    }

    /// Whether a request to `url` may carry the token.
    pub(crate) fn token_allowed(&self, url: &Url) -> bool {
        self.is_token_host(url) && (url.scheme() == "https" || !self.require_https)
    }

    fn client(&self) -> Result<Client, ModelsError> {
        Client::builder()
            .user_agent(self.user_agent.as_str())
            // Redirects are followed by `Fetcher::get` so that headers are decided hop by hop.
            .redirect(Policy::none())
            .connect_timeout(self.connect_timeout)
            .timeout(self.io_timeout)
            .build()
            .map_err(|e| ModelsError::Network(describe(&e)))
    }
}

/// Everything the download of one model needs.
pub(crate) struct Fetcher<'a> {
    pub(crate) cfg: &'a HttpConfig,
    pub(crate) client: Client,
    pub(crate) token: Option<&'a Secret>,
    pub(crate) cancel: &'a CancelToken,
}

impl<'a> Fetcher<'a> {
    pub(crate) fn new(
        cfg: &'a HttpConfig,
        token: Option<&'a Secret>,
        cancel: &'a CancelToken,
    ) -> Result<Self, ModelsError> {
        Ok(Self {
            cfg,
            client: cfg.client()?,
            token,
            cancel,
        })
    }
}

/// A response plus how we got it.
struct Fetched {
    resp: Response,
    /// Number of redirects followed.
    hops: usize,
    /// URL that produced `resp`.
    url: Url,
    token_sent: bool,
}

/// Why one attempt at a file ended.
enum Step {
    /// The partial file is unusable (server ignored/misreported the range): delete it and start over.
    Restart,
    Fail(ModelsError),
}

impl From<ModelsError> for Step {
    fn from(e: ModelsError) -> Self {
        Step::Fail(e)
    }
}

impl Fetcher<'_> {
    /// GET `start` with an optional `Range: bytes=from-`, following redirects manually. The `Authorization` header is
    /// built per hop and only for token hosts; `Range` is kept on every hop.
    fn get(&self, start: &str, from: u64) -> Result<Fetched, ModelsError> {
        let mut url = Url::parse(start).map_err(|e| ModelsError::Network(e.to_string()))?;
        for hops in 0..=self.cfg.max_redirects {
            self.cancel.check()?;
            if self.cfg.require_https && url.scheme() != "https" {
                return Err(ModelsError::Network(format!(
                    "refusing non-https URL for {}",
                    redact(&url)
                )));
            }
            let mut req = self
                .client
                .get(url.clone())
                .header(ACCEPT_ENCODING, "identity");
            if from > 0 {
                req = req.header(RANGE, format!("bytes={from}-"));
            }
            let mut token_sent = false;
            if let Some(token) = self.token.filter(|_| self.cfg.token_allowed(&url))
                && let Ok(mut v) = HeaderValue::from_str(&format!("Bearer {}", token.expose()))
            {
                v.set_sensitive(true);
                req = req.header(AUTHORIZATION, v);
                token_sent = true;
            }
            let resp = req.send().map_err(|e| ModelsError::Network(describe(&e)))?;
            let status = resp.status();
            if !matches!(
                status,
                StatusCode::MOVED_PERMANENTLY
                    | StatusCode::FOUND
                    | StatusCode::SEE_OTHER
                    | StatusCode::TEMPORARY_REDIRECT
                    | StatusCode::PERMANENT_REDIRECT
            ) {
                return Ok(Fetched {
                    resp,
                    hops,
                    url,
                    token_sent,
                });
            }
            let location = resp
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    ModelsError::Network(format!("redirect without Location from {}", redact(&url)))
                })?;
            url = url
                .join(location)
                .map_err(|e| ModelsError::Network(format!("bad redirect target: {e}")))?;
            if !matches!(url.scheme(), "http" | "https") {
                return Err(ModelsError::Network("redirect to a non-http URL".into()));
            }
        }
        Err(ModelsError::Network(format!(
            "more than {} redirects",
            self.cfg.max_redirects
        )))
    }

    /// Downloads `f` to `dest` (resuming `dest.part`), verifies size and hash, and renames it into place.
    pub(crate) fn download_file(
        &self,
        model: &ModelSpec,
        f: &FileSpec,
        dest: &Path,
        report: &mut Reporter<'_>,
    ) -> Result<(), ModelsError> {
        let part = part_path(dest);
        let mut attempt = 0u32;
        loop {
            match self.try_download(model, f, dest, &part, report) {
                Ok(()) => return Ok(()),
                Err(Step::Restart) if attempt < self.cfg.retries => {
                    let _ = fs::remove_file(&part);
                    attempt += 1;
                }
                Err(Step::Restart) => {
                    let _ = fs::remove_file(&part);
                    return Err(ModelsError::Network(
                        "the server does not honour range requests".into(),
                    ));
                }
                Err(Step::Fail(e)) if retryable(&e) && attempt < self.cfg.retries => {
                    attempt += 1;
                    self.sleep(self.cfg.retry_delay * attempt)?;
                }
                Err(Step::Fail(e)) => return Err(e),
            }
        }
    }

    fn sleep(&self, total: Duration) -> Result<(), ModelsError> {
        let step = Duration::from_millis(50);
        let mut left = total;
        while !left.is_zero() {
            self.cancel.check()?;
            let d = left.min(step);
            std::thread::sleep(d);
            left -= d;
        }
        self.cancel.check()
    }

    fn try_download(
        &self,
        model: &ModelSpec,
        f: &FileSpec,
        dest: &Path,
        part: &Path,
        report: &mut Reporter<'_>,
    ) -> Result<(), Step> {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| ModelsError::io(parent, e))?;
        }
        let mut have = file_len(part);
        if have > f.size {
            fs::remove_file(part).map_err(|e| ModelsError::io(part, e))?;
            have = 0;
        }
        report.begin(&f.path, f.size, Phase::Downloading, have, true);
        if have < f.size {
            have = self.fetch_body(model, f, part, have, report)?;
        }
        if have != f.size {
            return Err(ModelsError::Network("the download ended early".into()).into());
        }

        report.begin(&f.path, f.size, Phase::Verifying, 0, false);
        let digest = sha256_file(part, self.cancel, |n| report.tick(n))?;
        if digest != f.sha256 {
            let _ = fs::remove_file(part);
            return Err(ModelsError::HashMismatch {
                path: f.path.clone(),
                expected: f.sha256.clone(),
                actual: digest,
            }
            .into());
        }
        fs::rename(part, dest).map_err(|e| ModelsError::io(dest, e))?;
        Ok(())
    }

    /// Requests the missing tail of `f` and appends it to `part`; returns the new length of `part`.
    fn fetch_body(
        &self,
        model: &ModelSpec,
        f: &FileSpec,
        part: &Path,
        mut have: u64,
        report: &mut Reporter<'_>,
    ) -> Result<u64, Step> {
        let fetched = self.get(&f.url, have)?;
        let status = fetched.resp.status();
        let append = match status.as_u16() {
            206 if have > 0 => {
                let range = fetched
                    .resp
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_content_range);
                match range {
                    Some((start, total)) if start == have && total.is_none_or(|t| t == f.size) => {
                        true
                    }
                    _ => return Err(Step::Restart),
                }
            }
            200 => {
                // Full body: either no Range was sent or the server ignored it.
                if let Some(len) = fetched.resp.content_length()
                    && len != f.size
                {
                    return Err(ModelsError::SizeMismatch {
                        path: f.path.clone(),
                        expected: f.size,
                        actual: len,
                    }
                    .into());
                }
                have = 0;
                false
            }
            401 | 403 if fetched.hops == 0 && self.cfg.is_token_host(&fetched.url) => {
                return Err(ModelsError::NeedsTermsOrToken {
                    model_id: model.id.clone(),
                    model_page_url: model
                        .model_page_url
                        .clone()
                        .unwrap_or_else(|| f.url.clone()),
                    token_sent: fetched.token_sent,
                }
                .into());
            }
            416 if have > 0 => return Err(Step::Restart),
            s => {
                return Err(ModelsError::Http {
                    status: s,
                    url: redact(&fetched.url),
                }
                .into());
            }
        };

        let mut out = OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(part)
            .map_err(|e| ModelsError::io(part, e))?;
        report.begin(&f.path, f.size, Phase::Downloading, have, true);
        let mut body = fetched.resp;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            self.cancel.check()?;
            let n = body
                .read(&mut buf)
                .map_err(|e| ModelsError::Network(describe(&e)))?;
            if n == 0 {
                break;
            }
            if have + n as u64 > f.size {
                drop(out);
                let _ = fs::remove_file(part);
                return Err(ModelsError::SizeMismatch {
                    path: f.path.clone(),
                    expected: f.size,
                    actual: have + n as u64,
                }
                .into());
            }
            out.write_all(&buf[..n])
                .map_err(|e| ModelsError::io(part, e))?;
            have += n as u64;
            report.tick(have);
        }
        out.sync_all().map_err(|e| ModelsError::io(part, e))?;
        Ok(have)
    }
}

fn retryable(e: &ModelsError) -> bool {
    match e {
        ModelsError::Network(_) => true,
        ModelsError::Http { status, .. } => *status >= 500 || matches!(*status, 408 | 429),
        _ => false,
    }
}

/// `bytes START-END/TOTAL` -> (START, Some(TOTAL)); `TOTAL` may be `*`.
fn parse_content_range(v: &str) -> Option<(u64, Option<u64>)> {
    let rest = v.trim().strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let (start, _end) = range.split_once('-')?;
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    Some((start.trim().parse().ok()?, total))
}

/// `scheme://host[:port]/path` without credentials, query or fragment: safe to put in an error message.
pub(crate) fn redact(url: &Url) -> String {
    let mut u = url.clone();
    u.set_query(None);
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.to_string()
}

/// The error and its causes on one line, without the URL (which may carry a signed query).
fn describe(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(c) = src {
        s.push_str(": ");
        s.push_str(&c.to_string());
        src = c.source();
    }
    s
}

#[cfg(test)]
mod unit {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn token_goes_only_to_https_huggingface_co_and_subdomains() {
        let cfg = HttpConfig::default();
        for ok in [
            "https://huggingface.co/Xenova/x/resolve/abc/f.onnx",
            "https://HuggingFace.co/x",
            "https://cdn.huggingface.co/x",
        ] {
            assert!(cfg.token_allowed(&url(ok)), "{ok}");
        }
        for no in [
            "http://huggingface.co/x",
            "https://evilhuggingface.co/x",
            "https://huggingface.co.evil.com/x",
            "https://huggingface.co@evil.com/x",
            "https://cdn-lfs.hf.co/x",
            "https://cas-bridge.xethub.hf.co/x",
            "https://github.com/KevinMayes22/vibecheck-models/releases/download/v1/a.onnx",
            "https://127.0.0.1/x",
        ] {
            assert!(!cfg.token_allowed(&url(no)), "{no}");
        }
    }

    #[test]
    fn content_range_parsing() {
        assert_eq!(
            parse_content_range("bytes 100-199/200"),
            Some((100, Some(200)))
        );
        assert_eq!(parse_content_range("bytes 5-9/*"), Some((5, None)));
        assert_eq!(parse_content_range("items 1-2/3"), None);
        assert_eq!(parse_content_range("bytes x-2/3"), None);
    }

    #[test]
    fn redact_drops_query_and_credentials() {
        let u = url("https://user:pw@cdn.example/a/b.bin?X-Signature=secret#frag");
        assert_eq!(redact(&u), "https://cdn.example/a/b.bin");
    }
}

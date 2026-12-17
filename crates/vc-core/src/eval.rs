//! Retrieval evaluation (PLAN section 7): the `queries.toml` format, matching of expected rows and the metrics.
//!
//! A query file lists text queries with the rows that should come back. Rows are identified by **pack + song /
//! take-group name** (not by file), so the same expectation holds for a zip and its extracted copy. Matching ignores
//! case and punctuation; the pack, when given, only has to appear as whole words in the row's pack ("Jazz Vol2" is in
//! "Ovani Jazz Vol2 Pack", not in "Jazz Vol20"). Metrics are recall@k (a query is a hit when any `expect` or `also` row
//! is within the first `k` rows), MRR@k (reciprocal rank of the first such row, 0 beyond `k`) and MRR over every
//! searched row, computed over all queries and per [`TrackKind`].
//!
//! ```toml
//! library = "E:/Ovani Music"          # optional; relative to this file; `--library` overrides
//!
//! [[query]]
//! text   = "rainy day jazz in a smoky bar"
//! kind   = "music"                    # music | sfx
//! expect = [{ name = "Jazz Vol2 Rainy Day" }]      # pack optional: { pack = "Jazz Music", name = ... }
//! also   = [{ name = "Jazz Vol2 In A Mood" }]     # optional: also counts as a hit
//! notes  = "free text"                # optional
//! ```

use std::fmt;

use serde::Deserialize;

use crate::audio::WindowConfig;
use crate::store::TrackKind;

/// Why a query file could not be used.
#[derive(Debug, thiserror::Error)]
pub enum EvalError {
    /// Not valid TOML for this format.
    #[error("invalid query file: {0}")]
    Parse(#[from] toml::de::Error),
    /// Valid TOML, unusable content.
    #[error("query {index} ({text:?}): {reason}")]
    Invalid {
        /// 1-based position in the file.
        index: usize,
        /// The query text.
        text: String,
        /// What is wrong.
        reason: &'static str,
    },
    /// No queries.
    #[error("the query file has no [[query]] entries")]
    Empty,
}

/// A row a query should return: pack (optional) + song / take-group name.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    /// Vendor pack; when set its words must appear, in order and adjacent, in the row's pack (case / punctuation
    /// ignored; letters and digits are separate words, so `Vol2` = `Vol. 2`).
    #[serde(default)]
    pub pack: Option<String>,
    /// Song or take-group name (case / punctuation ignored, otherwise exact).
    pub name: String,
}

/// Lower-cases and keeps letters and digits only.
fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Lower-cased words: runs of letters or of digits (`"Vol. 20"` and `"Vol20"` both give `vol`, `20`).
fn words(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut prev_digit = None;
    for c in s.chars() {
        if !c.is_alphanumeric() {
            prev_digit = None;
            continue;
        }
        let digit = c.is_numeric();
        match out.last_mut() {
            Some(w) if prev_digit == Some(digit) => w.extend(c.to_lowercase()),
            _ => out.push(c.to_lowercase().collect()),
        }
        prev_digit = Some(digit);
    }
    out
}

impl Expected {
    /// Whether a result row (`pack`, `name`) is this expectation.
    pub fn matches(&self, pack: &str, name: &str) -> bool {
        norm(name) == norm(&self.name)
            && self.pack.as_deref().is_none_or(|p| {
                let want = words(p);
                want.is_empty()
                    || words(pack)
                        .windows(want.len())
                        .any(|w| w == want.as_slice())
            })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawQuery {
    text: String,
    kind: String,
    #[serde(default)]
    expect: Vec<Expected>,
    #[serde(default)]
    also: Vec<Expected>,
    #[serde(default)]
    notes: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    library: Option<String>,
    #[serde(default)]
    query: Vec<RawQuery>,
}

/// One evaluation query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalQuery {
    /// The query text as a user would type it.
    pub text: String,
    /// Music or SFX (decides the template and the report split).
    pub kind: TrackKind,
    /// The expected rows.
    pub expect: Vec<Expected>,
    /// Acceptable alternatives; count as hits.
    pub also: Vec<Expected>,
    /// Free text.
    pub notes: Option<String>,
}

impl EvalQuery {
    /// 1-based rank of the first row that matches any `expect` / `also` entry, over `rows` of `(pack, name)`.
    pub fn rank_in<'a>(&self, rows: impl IntoIterator<Item = (&'a str, &'a str)>) -> Option<usize> {
        rows.into_iter()
            .position(|(pack, name)| {
                self.expect
                    .iter()
                    .chain(&self.also)
                    .any(|e| e.matches(pack, name))
            })
            .map(|i| i + 1)
    }
}

/// A parsed query file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryFile {
    /// The library to scan, as written (relative paths are relative to the file).
    pub library: Option<String>,
    /// The queries, in file order.
    pub queries: Vec<EvalQuery>,
}

impl QueryFile {
    /// Parses and validates the TOML text.
    pub fn parse(text: &str) -> Result<Self, EvalError> {
        let raw: RawFile = toml::from_str(text)?;
        if raw.query.is_empty() {
            return Err(EvalError::Empty);
        }
        let mut queries = Vec::new();
        for (i, q) in raw.query.into_iter().enumerate() {
            let bad = |reason| EvalError::Invalid {
                index: i + 1,
                text: q.text.clone(),
                reason,
            };
            let kind = TrackKind::parse(&q.kind.to_lowercase())
                .ok_or_else(|| bad("kind must be \"music\" or \"sfx\""))?;
            if q.text.trim().is_empty() {
                return Err(bad("empty text"));
            }
            if q.expect.is_empty() {
                return Err(bad("needs at least one expect row"));
            }
            if q.expect
                .iter()
                .chain(&q.also)
                .any(|e| norm(&e.name).is_empty())
            {
                return Err(bad("an expected row has an empty name"));
            }
            queries.push(EvalQuery {
                text: q.text.trim().to_owned(),
                kind,
                expect: q.expect,
                also: q.also,
                notes: q.notes,
            });
        }
        Ok(Self {
            library: raw.library,
            queries,
        })
    }
}

/// Caption templates by kind; `None` embeds the query as typed (raw).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateSet {
    /// Label for tables.
    pub label: String,
    /// Template for music queries.
    pub music: Option<String>,
    /// Template for SFX queries.
    pub sfx: Option<String>,
}

impl TemplateSet {
    /// The template to use for a query of `kind`.
    pub fn for_kind(&self, kind: TrackKind) -> Option<&str> {
        match kind {
            TrackKind::Music => self.music.as_deref(),
            TrackKind::Sfx => self.sfx.as_deref(),
        }
    }
}

/// Aggregate scores of a set of ranks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Queries counted.
    pub queries: usize,
    /// Queries with a hit within the first `k` rows.
    pub hits: usize,
    /// `hits / queries` (0 for no queries).
    pub recall: f64,
    /// Mean reciprocal rank over every searched row (0 for a query whose rows were not returned).
    pub mrr: f64,
    /// Mean reciprocal rank counting only hits within the first `k` rows.
    pub mrr_at_k: f64,
}

impl Metrics {
    /// Scores `ranks` (1-based rank of the first hit, `None` = not returned) at cut-off `k`.
    pub fn from_ranks(ranks: &[Option<usize>], k: usize) -> Self {
        let queries = ranks.len();
        let hits = ranks.iter().flatten().filter(|&&r| r <= k).count();
        // A fold from +0.0: an empty `f64` sum is -0.0, which prints as "-0.000".
        let rr_sum = |at_most: usize| {
            ranks
                .iter()
                .flatten()
                .filter(|&&r| r <= at_most)
                .fold(0.0, |acc, &r| acc + 1.0 / r as f64)
        };
        let (rr, rr_k) = (rr_sum(usize::MAX), rr_sum(k));
        let div = |v: f64| {
            if queries == 0 {
                0.0
            } else {
                v / queries as f64
            }
        };
        Self {
            queries,
            hits,
            recall: div(hits as f64),
            mrr: div(rr),
            mrr_at_k: div(rr_k),
        }
    }
}

impl fmt::Display for Metrics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}/{} ({:.0}%) MRR {:.3}",
            self.hits,
            self.queries,
            self.recall * 100.0,
            self.mrr
        )
    }
}

/// Short key of a windowing (`s10c24`): embeddings depend on it, so databases are kept per key.
pub fn windowing_key(w: &WindowConfig) -> String {
    format!("s{}c{}", w.stride_secs, w.max_windows)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
library = "lib"
[[query]]
text = "rainy jazz"
kind = "Music"
expect = [{ pack = "Jazz Vol2", name = "Rainy Day" }]
also = [{ name = "In A Mood" }]
[[query]]
text = "lion roar"
kind = "sfx"
expect = [{ name = "Old Lion Roar" }]
"#;

    #[test]
    fn parses_and_matches_loosely() {
        let f = QueryFile::parse(FILE).unwrap();
        assert_eq!(f.library.as_deref(), Some("lib"));
        assert_eq!(f.queries.len(), 2);
        let q = &f.queries[0];
        assert_eq!(q.kind, TrackKind::Music);
        assert!(q.expect[0].matches("Ovani Jazz Vol2 Pack", "rainy-day"));
        assert!(!q.expect[0].matches("Lo-Fi", "Rainy Day"));
        assert!(!q.expect[0].matches("Jazz Vol2", "Rainy"));
        assert!(q.expect[0].matches("Jazz Vol. 2 Pack", "Rainy Day"));
        assert!(!q.expect[0].matches("Jazz Vol20", "Rainy Day"));
        assert!(!q.expect[0].matches("Jazz Vol. 20", "Rainy Day"));
        assert!(q.expect[0].matches("Acid Jazz Vol2", "Rainy Day"));
        assert!(!q.expect[0].matches("Jazzy Vol2", "Rainy Day"));
        assert!(!q.expect[0].matches("Vol2 Jazz", "Rainy Day"));
        let rows = [("x", "a"), ("y", "In a mood"), ("Jazz Vol2", "Rainy Day")];
        assert_eq!(q.rank_in(rows), Some(2));
        assert_eq!(q.rank_in([("x", "a")]), None);
    }

    #[test]
    fn rejects_bad_files() {
        assert!(matches!(QueryFile::parse(""), Err(EvalError::Empty)));
        let no_expect = "[[query]]\ntext='a'\nkind='music'\n";
        assert!(matches!(
            QueryFile::parse(no_expect),
            Err(EvalError::Invalid { .. })
        ));
        let bad_kind = "[[query]]\ntext='a'\nkind='foley'\nexpect=[{name='x'}]\n";
        assert!(QueryFile::parse(bad_kind).is_err());
        let unknown_key = "[[query]]\ntext='a'\nkind='sfx'\nexpect=[{name='x'}]\nbogus=1";
        assert!(QueryFile::parse(unknown_key).is_err());
    }

    #[test]
    fn metrics() {
        let m = Metrics::from_ranks(&[Some(1), Some(4), Some(12), None], 10);
        assert_eq!(m.hits, 2);
        assert!((m.recall - 0.5).abs() < 1e-9);
        assert!((m.mrr - (1.0 + 0.25 + 1.0 / 12.0) / 4.0).abs() < 1e-9);
        assert!((m.mrr_at_k - (1.0 + 0.25) / 4.0).abs() < 1e-9);
        assert_eq!(Metrics::from_ranks(&[], 10).recall, 0.0);
        let none = Metrics::from_ranks(&[None, Some(20)], 10);
        assert!(none.mrr_at_k.is_sign_positive() && none.mrr_at_k == 0.0);
    }

    #[test]
    fn windowing_key_is_stable() {
        assert_eq!(windowing_key(&WindowConfig::default()), "s10c24");
    }
}

//! The in-memory vector matrix: every window vector of one model as contiguous float16 rows, with each audio's
//! windows in one contiguous span (window order). Scoring converts blocks of rows to f32 and runs on all cores.
//!
//! Incremental updates (scans) never rebuild: [`Matrix::set`] appends a new span (tombstoning the old one) and
//! [`Matrix::remove`] tombstones a span. Dead rows are compacted in place once they make up a quarter of the matrix.

use std::collections::HashMap;

use half::f16;
use half::slice::HalfFloatSliceExt;

use crate::store::{AudioId, EmbeddingMatrix};

/// Rows converted to f32 at a time per thread (32 x 512 x 4 B = 64 KiB, stays in L2).
const BLOCK_ROWS: usize = 32;
/// Below this many rows per thread, extra threads cost more than they save.
const MIN_ROWS_PER_THREAD: usize = 16_384;
/// Compaction runs when dead rows exceed this many and a quarter of all rows.
const MIN_DEAD_FOR_COMPACTION: usize = 4096;

/// One audio's rows: `first..first + len`, window order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub first: usize,
    pub len: usize,
}

impl Span {
    pub fn range(self) -> std::ops::Range<usize> {
        self.first..self.first + self.len
    }
}

/// Per-audio aggregate of window cosines.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AudioScore {
    /// Max window cosine.
    pub max: f32,
    /// Mean window cosine (tie-breaker).
    pub mean: f32,
    /// Index of the best window within the audio (first one on ties).
    pub best_window: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Matrix {
    dim: usize,
    data: Vec<f16>,
    start_secs: Vec<f32>,
    spans: HashMap<AudioId, Span>,
    dead_rows: usize,
}

impl Matrix {
    pub fn new(dim: usize) -> Self {
        Self {
            dim,
            ..Self::default()
        }
    }

    /// Takes over a store matrix. Rows are kept in place when every audio's rows are already contiguous and in
    /// window order (the normal case: the store writes an audio's windows together); otherwise they are regrouped.
    pub fn from_embedding_matrix(m: EmbeddingMatrix) -> Self {
        let EmbeddingMatrix {
            dim,
            audio_ids,
            window_idx,
            start_secs,
            data,
        } = m;
        let rows = audio_ids.len();
        let mut spans: HashMap<AudioId, Span> = HashMap::new();
        let mut in_place = true;
        let mut i = 0;
        while i < rows {
            let audio = audio_ids[i];
            let first = i;
            while i < rows && audio_ids[i] == audio {
                if window_idx[i] as usize != i - first {
                    in_place = false;
                }
                i += 1;
            }
            if spans
                .insert(
                    audio,
                    Span {
                        first,
                        len: i - first,
                    },
                )
                .is_some()
            {
                in_place = false;
            }
        }
        if in_place {
            return Self {
                dim,
                data,
                start_secs,
                spans,
                dead_rows: 0,
            };
        }
        // Regroup: stable order by (audio, window).
        let mut order: Vec<usize> = (0..rows).collect();
        order.sort_by_key(|&r| (audio_ids[r], window_idx[r]));
        let mut out = Self::new(dim);
        out.data.reserve_exact(rows * dim);
        out.start_secs.reserve_exact(rows);
        let mut k = 0;
        while k < rows {
            let audio = audio_ids[order[k]];
            let first = out.start_secs.len();
            while k < rows && audio_ids[order[k]] == audio {
                let r = order[k];
                out.data.extend_from_slice(&data[r * dim..(r + 1) * dim]);
                out.start_secs.push(start_secs[r]);
                k += 1;
            }
            let len = out.start_secs.len() - first;
            out.spans.insert(audio, Span { first, len });
        }
        out
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    /// Stored rows including dead ones.
    pub fn rows(&self) -> usize {
        self.start_secs.len()
    }

    /// Rows that belong to a live audio.
    pub fn live_rows(&self) -> usize {
        self.rows() - self.dead_rows
    }

    pub fn audio_count(&self) -> usize {
        self.spans.len()
    }

    /// Approximate heap bytes held.
    pub fn heap_bytes(&self) -> usize {
        self.data.capacity() * 2
            + self.start_secs.capacity() * 4
            + self.spans.capacity() * (std::mem::size_of::<(AudioId, Span)>() + 8)
    }

    pub fn span(&self, audio: AudioId) -> Option<Span> {
        self.spans.get(&audio).copied()
    }

    pub fn start_sec(&self, row: usize) -> f32 {
        self.start_secs[row]
    }

    pub fn row(&self, row: usize) -> &[f16] {
        &self.data[row * self.dim..(row + 1) * self.dim]
    }

    /// Replace the windows of `audio` (empty `windows` removes it). Every vector must have `dim` values (checked by
    /// the caller).
    pub fn set(&mut self, audio: AudioId, windows: &[(f32, &[f16])]) {
        self.remove(audio);
        if windows.is_empty() {
            return;
        }
        let first = self.rows();
        for (start, vector) in windows {
            self.data.extend_from_slice(vector);
            self.start_secs.push(*start);
        }
        self.spans.insert(
            audio,
            Span {
                first,
                len: windows.len(),
            },
        );
    }

    /// Drop the windows of `audio`, if any.
    pub fn remove(&mut self, audio: AudioId) {
        if let Some(span) = self.spans.remove(&audio) {
            self.dead_rows += span.len;
            if self.dead_rows >= MIN_DEAD_FOR_COMPACTION && self.dead_rows * 4 >= self.rows() {
                self.compact();
            }
        }
    }

    /// Moves live spans down over dead rows, in place (no second copy of the matrix).
    pub fn compact(&mut self) {
        if self.dead_rows == 0 {
            return;
        }
        let mut spans: Vec<(AudioId, Span)> = self.spans.iter().map(|(a, s)| (*a, *s)).collect();
        spans.sort_by_key(|(_, s)| s.first);
        let dim = self.dim;
        let mut cursor = 0;
        for (audio, span) in spans {
            if span.first != cursor {
                self.data.copy_within(
                    span.first * dim..(span.first + span.len) * dim,
                    cursor * dim,
                );
                self.start_secs
                    .copy_within(span.first..span.first + span.len, cursor);
            }
            self.spans.insert(
                audio,
                Span {
                    first: cursor,
                    len: span.len,
                },
            );
            cursor += span.len;
        }
        self.data.truncate(cursor * dim);
        self.start_secs.truncate(cursor);
        self.data.shrink_to_fit();
        self.start_secs.shrink_to_fit();
        self.dead_rows = 0;
    }

    /// Cosine of every stored row with `query` (unit length, `dim` values); rows are unit length so this is the dot
    /// product. Dead rows get a meaningless value and must not be read.
    pub fn score_all(&self, query: &[f32]) -> Vec<f32> {
        let rows = self.rows();
        let mut out = vec![0.0f32; rows];
        if rows == 0 {
            return out;
        }
        let threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(rows.div_ceil(MIN_ROWS_PER_THREAD))
            .max(1);
        let per_thread = rows.div_ceil(threads);
        if threads == 1 {
            self.score_range(query, 0, &mut out);
            return out;
        }
        std::thread::scope(|scope| {
            for (i, chunk) in out.chunks_mut(per_thread).enumerate() {
                scope.spawn(move || self.score_range(query, i * per_thread, chunk));
            }
        });
        out
    }

    /// Cosines of rows `first..first + out.len()`.
    pub fn score_range(&self, query: &[f32], first: usize, out: &mut [f32]) {
        let dim = self.dim;
        let mut buf = vec![0.0f32; BLOCK_ROWS * dim];
        for (b, out_block) in out.chunks_mut(BLOCK_ROWS).enumerate() {
            let row0 = first + b * BLOCK_ROWS;
            let n = out_block.len();
            let src = &self.data[row0 * dim..(row0 + n) * dim];
            let dst = &mut buf[..n * dim];
            src.convert_to_f32_slice(dst);
            for (score, row) in out_block.iter_mut().zip(dst.chunks_exact(dim)) {
                *score = dot(row, query);
            }
        }
    }

    /// Max / mean / argmax of an audio's window cosines from a [`Matrix::score_all`] result.
    pub fn aggregate(scores: &[f32], span: Span) -> Option<AudioScore> {
        let window = scores.get(span.range())?;
        let (mut best_window, mut max, mut sum) = (0, f32::NEG_INFINITY, 0.0f64);
        for (i, &s) in window.iter().enumerate() {
            if s > max {
                max = s;
                best_window = i;
            }
            sum += f64::from(s);
        }
        if window.is_empty() {
            return None;
        }
        Some(AudioScore {
            max,
            mean: (sum / window.len() as f64) as f32,
            best_window,
        })
    }
}

/// f32 dot product; 16 independent accumulators so LLVM vectorises it.
pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    const LANES: usize = 16;
    let mut acc = [0.0f32; LANES];
    let (ca, cb) = (a.chunks_exact(LANES), b.chunks_exact(LANES));
    let tail: f32 = ca
        .remainder()
        .iter()
        .zip(cb.remainder())
        .map(|(x, y)| x * y)
        .sum();
    for (x, y) in ca.zip(cb) {
        for i in 0..LANES {
            acc[i] += x[i] * y[i];
        }
    }
    acc.iter().sum::<f32>() + tail
}

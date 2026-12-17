//! The in-memory vector matrix: every window vector of one model as float16 rows, with each audio's windows in one
//! contiguous span of row numbers (window order). Scoring converts blocks of rows to f32 and runs on up to
//! [`MAX_THREADS`] cores.
//!
//! # Storage
//! Rows live in segments: the first is the matrix loaded from the store, taken over without a copy; rows appended
//! later go into segments of at most [`SEGMENT_ROWS`] rows (smaller ones first, so a small index stays small). A
//! segment never grows past the capacity it was created with, so appending never reallocates or copies the matrix
//! and the spare capacity is bounded by one segment. Every segment but the last is full.
//!
//! Incremental updates (scans) never rebuild: [`Matrix::set`] appends a new span (tombstoning the old one) and
//! [`Matrix::remove`] tombstones a span. Dead rows are compacted in place once they make up a quarter of the matrix;
//! segments left empty are freed, the rest keep their capacity for later appends.

use std::collections::HashMap;

use half::f16;
use half::slice::HalfFloatSliceExt;

use crate::store::{AudioId, EmbeddingMatrix};

/// Rows converted to f32 at a time per thread (32 x 512 x 4 B = 64 KiB, stays in L2).
const BLOCK_ROWS: usize = 32;
/// Below this many rows per thread, extra threads cost more than they save.
const MIN_ROWS_PER_THREAD: usize = 16_384;
/// Scoring is memory-bandwidth bound: more threads than this only add spawn and contention cost (measured 56.7 ms
/// at 8 threads vs 86.7 ms at 32 on 1.2M windows).
pub(crate) const MAX_THREADS: usize = 8;
/// Compaction runs when dead rows exceed this many and a quarter of all rows.
const MIN_DEAD_FOR_COMPACTION: usize = 4096;
/// Largest appended segment (64k rows x 512 x 2 B = 64 MiB).
pub(crate) const SEGMENT_ROWS: usize = 65_536;
/// Smallest appended segment.
const MIN_SEGMENT_ROWS: usize = 1024;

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

/// Memory held by the matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatrixBytes {
    /// Bytes of the live rows (vectors and start times).
    pub live: usize,
    /// Bytes allocated (segment capacity, start times, span table).
    pub capacity: usize,
}

/// Rows `first..first + data.len() / dim`; never holds more than `cap_rows`.
#[derive(Debug)]
struct Segment {
    first: usize,
    cap_rows: usize,
    data: Vec<f16>,
}

#[derive(Debug)]
pub(crate) struct Matrix {
    dim: usize,
    segments: Vec<Segment>,
    start_secs: Vec<f32>,
    spans: HashMap<AudioId, Span>,
    dead_rows: usize,
    /// Rows dropped at load because they held non-finite values.
    invalid_rows: usize,
    threads: usize,
}

/// `min(available_parallelism, MAX_THREADS)`.
pub(crate) fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(MAX_THREADS)
}

fn row_is_finite(row: &[f16]) -> bool {
    // Exponent all ones = infinity or NaN.
    row.iter().all(|v| v.to_bits() & 0x7C00 != 0x7C00)
}

impl Matrix {
    pub fn new(dim: usize) -> Self {
        Self {
            dim,
            segments: Vec::new(),
            start_secs: Vec::new(),
            spans: HashMap::new(),
            dead_rows: 0,
            invalid_rows: 0,
            threads: default_threads(),
        }
    }

    /// Takes over a store matrix. Rows holding a non-finite value are dropped (counted in
    /// [`Matrix::invalid_rows`]). The rest are kept in place when every audio's rows are contiguous and in window
    /// order (the normal case: the store writes an audio's windows together); otherwise they are regrouped.
    pub fn from_embedding_matrix(m: EmbeddingMatrix) -> Self {
        let EmbeddingMatrix {
            dim,
            mut audio_ids,
            mut window_idx,
            mut start_secs,
            mut data,
        } = m;
        let mut out = Self::new(dim);
        if dim == 0 {
            return out;
        }
        // Drop non-finite rows in place.
        let mut kept = 0;
        for r in 0..audio_ids.len() {
            if !row_is_finite(&data[r * dim..(r + 1) * dim]) {
                out.invalid_rows += 1;
                continue;
            }
            if kept != r {
                data.copy_within(r * dim..(r + 1) * dim, kept * dim);
                audio_ids[kept] = audio_ids[r];
                window_idx[kept] = window_idx[r];
                start_secs[kept] = start_secs[r];
            }
            kept += 1;
        }
        audio_ids.truncate(kept);
        window_idx.truncate(kept);
        start_secs.truncate(kept);
        data.truncate(kept * dim);

        let rows = kept;
        let mut spans: HashMap<AudioId, Span> = HashMap::new();
        let mut in_place = true;
        let mut i = 0;
        while i < rows {
            let audio = audio_ids[i];
            let first = i;
            i += 1;
            while i < rows && audio_ids[i] == audio {
                if window_idx[i] <= window_idx[i - 1] {
                    in_place = false;
                }
                i += 1;
            }
            let span = Span {
                first,
                len: i - first,
            };
            if spans.insert(audio, span).is_some() {
                in_place = false;
            }
        }
        if in_place {
            if rows > 0 {
                out.segments.push(Segment {
                    first: 0,
                    cap_rows: data.capacity() / dim,
                    data,
                });
            }
            out.start_secs = start_secs;
            out.spans = spans;
            return out;
        }
        // Regroup: stable order by (audio, window).
        let mut order: Vec<usize> = (0..rows).collect();
        order.sort_by_key(|&r| (audio_ids[r], window_idx[r]));
        out.start_secs.reserve_exact(rows);
        let mut k = 0;
        while k < rows {
            let audio = audio_ids[order[k]];
            let first = out.rows();
            while k < rows && audio_ids[order[k]] == audio {
                let r = order[k];
                out.push_row(start_secs[r], &data[r * dim..(r + 1) * dim]);
                k += 1;
            }
            let len = out.rows() - first;
            out.spans.insert(audio, Span { first, len });
        }
        out
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    /// Scoring threads (at least 1).
    pub fn set_threads(&mut self, threads: usize) {
        self.threads = threads.max(1);
    }

    /// Stored rows including dead ones.
    pub fn rows(&self) -> usize {
        self.start_secs.len()
    }

    /// Rows that belong to a live audio.
    pub fn live_rows(&self) -> usize {
        self.rows() - self.dead_rows
    }

    /// Rows dropped at load for holding non-finite values.
    pub fn invalid_rows(&self) -> usize {
        self.invalid_rows
    }

    pub fn audio_count(&self) -> usize {
        self.spans.len()
    }

    /// Live vs allocated bytes.
    pub fn bytes(&self) -> MatrixBytes {
        let row_bytes = self.dim * 2 + 4;
        MatrixBytes {
            live: self.live_rows() * row_bytes,
            capacity: self
                .segments
                .iter()
                .map(|s| s.data.capacity() * 2)
                .sum::<usize>()
                + self.start_secs.capacity() * 4
                + self.spans.capacity() * (std::mem::size_of::<(AudioId, Span)>() + 8),
        }
    }

    pub fn span(&self, audio: AudioId) -> Option<Span> {
        self.spans.get(&audio).copied()
    }

    pub fn start_sec(&self, row: usize) -> f32 {
        self.start_secs[row]
    }

    fn segment_rows(&self, seg: &Segment) -> usize {
        seg.data.len() / self.dim
    }

    /// Index of the segment holding `row` (`row < rows()`).
    fn segment_of(&self, row: usize) -> usize {
        self.segments
            .partition_point(|s| s.first <= row)
            .saturating_sub(1)
    }

    pub fn row(&self, row: usize) -> &[f16] {
        let seg = &self.segments[self.segment_of(row)];
        let off = row - seg.first;
        &seg.data[off * self.dim..(off + 1) * self.dim]
    }

    /// Appends one row; opens a new segment when the last one is full.
    fn push_row(&mut self, start: f32, vector: &[f16]) {
        let rows = self.rows();
        let full = self
            .segments
            .last()
            .is_none_or(|s| self.segment_rows(s) >= s.cap_rows);
        if full {
            let cap_rows = rows.clamp(MIN_SEGMENT_ROWS, SEGMENT_ROWS);
            self.segments.push(Segment {
                first: rows,
                cap_rows,
                data: Vec::with_capacity(cap_rows * self.dim),
            });
        }
        if let Some(seg) = self.segments.last_mut() {
            seg.data.extend_from_slice(vector);
        }
        self.start_secs.push(start);
    }

    /// Replace the windows of `audio` (empty `windows` removes it). Every vector must have `dim` finite values
    /// (checked by the caller).
    pub fn set(&mut self, audio: AudioId, windows: &[(f32, &[f16])]) {
        self.remove(audio);
        if windows.is_empty() {
            return;
        }
        let first = self.rows();
        for (start, vector) in windows {
            self.push_row(*start, vector);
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

    /// Moves live spans down over dead rows, in place (no second copy of the matrix). Segments left empty are
    /// freed; the others keep their capacity (no shrink, so later appends do not reallocate).
    pub fn compact(&mut self) {
        if self.dead_rows == 0 {
            return;
        }
        let mut spans: Vec<(AudioId, Span)> = self.spans.iter().map(|(a, s)| (*a, *s)).collect();
        spans.sort_by_key(|(_, s)| s.first);
        let mut cursor = 0;
        for (audio, span) in spans {
            if span.first != cursor {
                self.move_rows(span.first, cursor, span.len);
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
        let dim = self.dim;
        self.segments.retain(|s| s.first < cursor);
        if let Some(last) = self.segments.last_mut() {
            last.data.truncate((cursor - last.first) * dim);
        }
        self.start_secs.truncate(cursor);
        self.dead_rows = 0;
    }

    /// Copies rows `src..src + n` to `dst..dst + n` (`dst < src`, both ranges stored).
    fn move_rows(&mut self, mut src: usize, mut dst: usize, mut n: usize) {
        let dim = self.dim;
        while n > 0 {
            let (ss, ds) = (self.segment_of(src), self.segment_of(dst));
            let so = src - self.segments[ss].first;
            let d_off = dst - self.segments[ds].first;
            let k = n
                .min(self.segment_rows(&self.segments[ss]) - so)
                .min(self.segment_rows(&self.segments[ds]) - d_off);
            if ss == ds {
                self.segments[ss]
                    .data
                    .copy_within(so * dim..(so + k) * dim, d_off * dim);
            } else {
                let (lo, hi) = self.segments.split_at_mut(ss);
                lo[ds].data[d_off * dim..(d_off + k) * dim]
                    .copy_from_slice(&hi[0].data[so * dim..(so + k) * dim]);
            }
            src += k;
            dst += k;
            n -= k;
        }
    }

    /// Cosine of every stored row with `query` (unit length, `dim` values); rows are unit length so this is the dot
    /// product. Dead rows get a meaningless value and must not be read.
    pub fn score_all(&self, query: &[f32]) -> Vec<f32> {
        let rows = self.rows();
        let mut out = vec![0.0f32; rows];
        if rows == 0 {
            return out;
        }
        let threads = self.threads.min(rows.div_ceil(MIN_ROWS_PER_THREAD)).max(1);
        if threads == 1 {
            self.score_range(query, 0, &mut out);
            return out;
        }
        let per_thread = rows.div_ceil(threads);
        std::thread::scope(|scope| {
            for (i, chunk) in out.chunks_mut(per_thread).enumerate() {
                scope.spawn(move || self.score_range(query, i * per_thread, chunk));
            }
        });
        out
    }

    /// Cosines of rows `first..first + out.len()` (may span segments).
    pub fn score_range(&self, query: &[f32], first: usize, out: &mut [f32]) {
        let dim = self.dim;
        let mut buf = vec![0.0f32; BLOCK_ROWS * dim];
        let mut done = 0;
        while done < out.len() {
            let row = first + done;
            let seg = &self.segments[self.segment_of(row)];
            let off = row - seg.first;
            let n = (self.segment_rows(seg) - off).min(out.len() - done);
            let data = &seg.data[off * dim..(off + n) * dim];
            for (out_block, src) in out[done..done + n]
                .chunks_mut(BLOCK_ROWS)
                .zip(data.chunks(BLOCK_ROWS * dim))
            {
                let dst = &mut buf[..src.len()];
                src.convert_to_f32_slice(dst);
                for (score, row) in out_block.iter_mut().zip(dst.chunks_exact(dim)) {
                    *score = dot(row, query);
                }
            }
            done += n;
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

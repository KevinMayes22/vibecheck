//! CLAP log-mel features in pure Rust, exactly as `tools/FEATURES.md` section 3 (HF `ClapFeatureExtractor` with the
//! models' `preprocessor_config.json`; `mel_reference` in `tools/golden.py`).
//!
//! For a fitted 480000-sample float32 window:
//! 1. reflect-pad 512 samples each side (edge sample not repeated) and widen to float64;
//! 2. 1001 frames of 1024 samples on a 480-sample hop, periodic Hann window (no dither, pre-emphasis or DC removal);
//! 3. 1024-point real FFT in float64, **rounded to complex64** (HF stores the STFT as complex64), power `|X|^2` in
//!    float64;
//! 4. slaney mel filterbank (64 filters, 50-14000 Hz, area-normalised, triangles linear in Hz), floor `1e-10`;
//! 5. `10 * log10`, no `top_db` clipping (floor exactly -100 dB), cast to float32; layout `[1001, 64]` time-major.
//!
//! The only differences from numpy are float64 rounding order in the FFT (rustfft vs pocketfft) and the mel matmul,
//! about 1e-16 relative before the float32 cast; see the parity tests for the measured error.

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use super::error::ModelError;
use super::fit::{MODEL_INPUT_SAMPLES, fit_window};

/// Sample rate the features are defined at.
pub const SAMPLE_RATE: u32 = 48_000;
/// FFT size and window length (`fft_window_size`).
pub const N_FFT: usize = 1024;
/// Hop between frames (`hop_length`).
pub const HOP: usize = 480;
/// Mel bands (`feature_size`).
pub const N_MELS: usize = 64;
/// Frequency bins of the real FFT.
pub const N_BINS: usize = N_FFT / 2 + 1;
/// Frames for one 10 s input: `1 + 480000 / 480`.
pub const N_FRAMES: usize = 1 + MODEL_INPUT_SAMPLES / HOP;
/// Floats in one feature matrix (`[1001, 64]`).
pub const FEATURE_LEN: usize = N_FRAMES * N_MELS;
/// Lowest filter edge in Hz (`frequency_min`).
pub const F_MIN: f64 = 50.0;
/// Highest filter edge in Hz (`frequency_max`).
pub const F_MAX: f64 = 14_000.0;

const PAD: usize = N_FFT / 2;
const FLOOR: f64 = 1e-10;

/// A reusable feature extractor (FFT plan, window and filterbank). `Send + Sync`: share one across decode threads.
pub struct MelExtractor {
    fft: Arc<dyn RealToComplex<f64>>,
    window: Vec<f64>,
    /// Per mel band: first FFT bin with a non-zero weight and the weights from there on.
    filters: Vec<(usize, Vec<f64>)>,
}

impl std::fmt::Debug for MelExtractor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MelExtractor").finish_non_exhaustive()
    }
}

impl Default for MelExtractor {
    fn default() -> Self {
        Self::new()
    }
}

impl MelExtractor {
    /// Plans the FFT and builds the window and the filterbank.
    pub fn new() -> Self {
        let fft = RealFftPlanner::<f64>::new().plan_fft_forward(N_FFT);
        let window = (0..N_FFT)
            .map(|n| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * n as f64 / N_FFT as f64).cos())
            .collect();
        let fb = slaney_filterbank();
        let filters = (0..N_MELS)
            .map(|m| {
                let col: Vec<f64> = (0..N_BINS).map(|k| fb[k * N_MELS + m]).collect();
                let first = col.iter().position(|&w| w != 0.0).unwrap_or(0);
                let last = col.iter().rposition(|&w| w != 0.0).unwrap_or(0);
                (first, col[first..=last.max(first)].to_vec())
            })
            .collect();
        Self {
            fft,
            window,
            filters,
        }
    }

    /// Features of one window of any accepted length (fitted first, see [`fit_window`]). Returns `[1001, 64]`.
    pub fn features(&self, window: &[f32]) -> Result<Vec<f32>, ModelError> {
        let (fitted, _) = fit_window(window)?;
        let mut out = vec![0.0f32; FEATURE_LEN];
        self.extract_into(&fitted, &mut out)?;
        Ok(out)
    }

    /// Features of an already fitted input of exactly 480000 samples, written to `out` (`[1001, 64]`).
    pub fn extract_into(&self, fitted: &[f32], out: &mut [f32]) -> Result<(), ModelError> {
        if fitted.len() != MODEL_INPUT_SAMPLES {
            return Err(ModelError::InvalidInput(format!(
                "feature input must be {MODEL_INPUT_SAMPLES} samples, got {}",
                fitted.len()
            )));
        }
        if out.len() != FEATURE_LEN {
            return Err(ModelError::InvalidInput(format!(
                "feature buffer must hold {FEATURE_LEN} floats, got {}",
                out.len()
            )));
        }
        let padded = reflect_pad(fitted);
        let mut frame = self.fft.make_input_vec();
        let mut spec: Vec<Complex<f64>> = self.fft.make_output_vec();
        let mut scratch = self.fft.make_scratch_vec();
        let mut power = vec![0.0f64; N_BINS];
        for (t, row) in out.chunks_exact_mut(N_MELS).enumerate() {
            let start = t * HOP;
            for ((dst, &x), &w) in frame
                .iter_mut()
                .zip(&padded[start..start + N_FFT])
                .zip(&self.window)
            {
                *dst = x * w;
            }
            self.fft
                .process_with_scratch(&mut frame, &mut spec, &mut scratch)
                .map_err(|e| ModelError::InvalidInput(e.to_string()))?;
            for (p, c) in power.iter_mut().zip(&spec) {
                // complex64 rounding of the STFT, then |X| in float64 and squared, like `np.abs(spec, float64) ** 2`.
                let re = f64::from(c.re as f32);
                let im = f64::from(c.im as f32);
                *p = re.hypot(im).powi(2);
            }
            for (dst, (first, weights)) in row.iter_mut().zip(&self.filters) {
                let mut acc = 0.0f64;
                for (p, w) in power[*first..].iter().zip(weights) {
                    acc += p * w;
                }
                *dst = (10.0 * acc.max(FLOOR).log10()) as f32;
            }
        }
        Ok(())
    }
}

/// `numpy.pad(x, 512, mode="reflect")`, widened to float64.
fn reflect_pad(x: &[f32]) -> Vec<f64> {
    let n = x.len();
    let mut p = Vec::with_capacity(n + 2 * PAD);
    p.extend((1..=PAD).rev().map(|i| f64::from(x[i])));
    p.extend(x.iter().map(|&v| f64::from(v)));
    p.extend((n - 1 - PAD..n - 1).rev().map(|i| f64::from(x[i])));
    p
}

fn hz_to_mel(f: f64) -> f64 {
    if f >= 1000.0 {
        15.0 + (f.max(1e-300) / 1000.0).ln() * (27.0 / 6.4f64.ln())
    } else {
        3.0 * f / 200.0
    }
}

fn mel_to_hz(m: f64) -> f64 {
    if m >= 15.0 {
        1000.0 * ((6.4f64.ln() / 27.0) * (m - 15.0)).exp()
    } else {
        200.0 * m / 3.0
    }
}

/// `numpy.linspace(start, stop, num)` (endpoint included, last value exactly `stop`).
fn linspace(start: f64, stop: f64, num: usize) -> Vec<f64> {
    let step = (stop - start) / (num - 1) as f64;
    let mut v: Vec<f64> = (0..num).map(|i| i as f64 * step + start).collect();
    if let Some(last) = v.last_mut() {
        *last = stop;
    }
    v
}

/// The slaney filterbank `[513, 64]` (row-major, bin-major), `slaney_filterbank` in `tools/golden.py`.
fn slaney_filterbank() -> Vec<f64> {
    let fft_freqs = linspace(0.0, f64::from(SAMPLE_RATE / 2), N_BINS);
    let ff: Vec<f64> = linspace(hz_to_mel(F_MIN), hz_to_mel(F_MAX), N_MELS + 2)
        .into_iter()
        .map(mel_to_hz)
        .collect();
    let mut fb = vec![0.0f64; N_BINS * N_MELS];
    for m in 0..N_MELS {
        let (lo, c, hi) = (ff[m], ff[m + 1], ff[m + 2]);
        let norm = 2.0 / (hi - lo);
        for (k, &f) in fft_freqs.iter().enumerate() {
            let down = (f - lo) / (c - lo);
            let up = (hi - f) / (hi - c);
            fb[k * N_MELS + m] = 0.0f64.max(down.min(up)) * norm;
        }
    }
    fb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflect_pad_matches_numpy() {
        let x: Vec<f32> = (0..2000).map(|i| i as f32).collect();
        let p = reflect_pad(&x);
        assert_eq!(p.len(), 2000 + 1024);
        // [x512 .. x1 | x0 .. x1999 | x1998 .. x1487]
        assert_eq!(p[0], 512.0);
        assert_eq!(p[511], 1.0);
        assert_eq!(p[512], 0.0);
        assert_eq!(p[512 + 1999], 1999.0);
        assert_eq!(p[512 + 2000], 1998.0);
        assert_eq!(p[p.len() - 1], 1487.0);
    }

    #[test]
    fn frame_count() {
        assert_eq!(N_FRAMES, 1001);
        assert_eq!(N_FRAMES, 1 + (MODEL_INPUT_SAMPLES + 2 * PAD - N_FFT) / HOP);
    }

    #[test]
    fn filterbank_is_slaney_area_normalised() {
        let fb = slaney_filterbank();
        let ff: Vec<f64> = linspace(hz_to_mel(F_MIN), hz_to_mel(F_MAX), N_MELS + 2)
            .into_iter()
            .map(mel_to_hz)
            .collect();
        assert!((ff[0] - 50.0).abs() < 1e-9 && (ff[65] - 14_000.0).abs() < 1e-9);
        for m in 0..N_MELS {
            // Each filter has a peak of 2/(hi-lo) at most and is zero outside (lo, hi).
            let col: Vec<f64> = (0..N_BINS).map(|k| fb[k * N_MELS + m]).collect();
            let peak = col.iter().cloned().fold(0.0, f64::max);
            assert!(peak > 0.0, "filter {m} is empty");
            assert!(peak <= 2.0 / (ff[m + 2] - ff[m]) + 1e-15);
        }
        // Mel scale is linear below 1 kHz and logarithmic above, continuous at 1 kHz.
        assert!((hz_to_mel(1000.0) - 15.0).abs() < 1e-12);
        assert!((mel_to_hz(hz_to_mel(4321.0)) - 4321.0).abs() < 1e-9);
        assert!((mel_to_hz(hz_to_mel(321.0)) - 321.0).abs() < 1e-9);
    }

    #[test]
    fn silence_is_minus_100_db() {
        let mel = MelExtractor::new();
        let f = mel.features(&vec![0.0; 480_000]).unwrap();
        assert_eq!(f.len(), FEATURE_LEN);
        assert!(f.iter().all(|&v| v == -100.0));
    }

    #[test]
    fn sine_peaks_in_the_right_band() {
        let mel = MelExtractor::new();
        let x: Vec<f32> = (0..480_000)
            .map(|i| (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / 48_000.0).sin() as f32)
            .collect();
        let f = mel.features(&x).unwrap();
        let row = &f[500 * N_MELS..501 * N_MELS];
        let best = (0..N_MELS)
            .max_by(|&a, &b| row[a].total_cmp(&row[b]))
            .unwrap();
        // 1 kHz falls between edges ff[best] and ff[best + 2].
        let ff: Vec<f64> = linspace(hz_to_mel(F_MIN), hz_to_mel(F_MAX), N_MELS + 2)
            .into_iter()
            .map(mel_to_hz)
            .collect();
        assert!(ff[best] < 1000.0 && 1000.0 < ff[best + 2], "band {best}");
    }

    #[test]
    fn wrong_sizes_are_errors() {
        let mel = MelExtractor::new();
        let mut out = vec![0.0; FEATURE_LEN];
        assert!(mel.extract_into(&[0.0; 10], &mut out).is_err());
        assert!(
            mel.extract_into(&vec![0.0; 480_000], &mut out[1..])
                .is_err()
        );
        assert!(matches!(mel.features(&[]), Err(ModelError::EmptyWindow)));
    }

    #[test]
    fn extractor_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<MelExtractor>();
    }
}

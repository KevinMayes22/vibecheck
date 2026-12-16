//! Sample-rate conversion. **This file is the single swap point for the resampler** (VC-04 owns parity with
//! Python/librosa; if its golden fixtures need a different algorithm, replace [`resample`] / [`Resampler`] here and
//! nothing else in `vc-core::audio` changes).
//!
//! # Algorithm (current)
//!
//! Polyphase windowed-sinc interpolation, computed directly from the rational ratio `L/M = dst/src` (reduced by their
//! gcd):
//!
//! * Output sample `n` sits at input position `n * M / L`. Its integer part selects the input neighbourhood and
//!   `(n * M) mod L` selects one of `L` precomputed kernels (phases).
//! * Kernel: band-limited sinc with cut-off `fc = ROLLOFF * min(1, dst/src)` (fraction of the input Nyquist),
//!   multiplied by a Kaiser window (`KAISER_BETA`), `ZEROS` zero-crossings of the cut-off sinc on each side
//!   (so `2 * ceil(ZEROS / fc)` taps). Each phase is normalised to unity DC gain.
//! * Samples outside the input are treated as zero; there is no group delay (the filter is centred), so output sample
//!   `n` is aligned in time with `n / dst` seconds, exactly like the input is with `i / src`.
//! * Output length is `floor(in_len * dst / src)`.
//!
//! This is *not* bit-exact with `soxr`/`resampy`; it is a high-quality (~100 dB stop-band) linear-phase design.
//! [`Resampler::process_range`] renders any output range independently, so callers can resample only the windows
//! they need without materialising the whole track at 48 kHz.

use super::error::AudioError;

/// Zero crossings of the cut-off sinc kept on each side of the centre.
const ZEROS: f64 = 32.0;
/// Kaiser window shape; 10.0 gives roughly 100 dB stop-band attenuation.
const KAISER_BETA: f64 = 10.0;
/// Fraction of the lower of the two Nyquist frequencies kept in the pass band.
const ROLLOFF: f64 = 0.97;
/// Refuse kernel tables bigger than this many `f32` (64 MiB) for pathological rate pairs.
const MAX_TABLE_ENTRIES: usize = 16 * 1024 * 1024;

/// A prepared rational resampler for one `(src, dst)` rate pair. Cheap to reuse across many ranges.
#[derive(Debug)]
pub struct Resampler {
    src: u32,
    dst: u32,
    /// Up factor (`dst / gcd`).
    l: usize,
    /// Down factor (`src / gcd`).
    m: usize,
    taps: usize,
    table: Vec<f32>,
}

impl Resampler {
    /// Builds the kernel table. Fails on zero rates or absurd rate pairs.
    pub fn new(src: u32, dst: u32) -> Result<Self, AudioError> {
        if src == 0 || dst == 0 {
            return Err(AudioError::InvalidConfig(format!(
                "sample rate must be non-zero (src {src}, dst {dst})"
            )));
        }
        let g = gcd(src, dst);
        let l = (dst / g) as usize;
        let m = (src / g) as usize;
        let fc = ROLLOFF * (f64::from(dst) / f64::from(src)).min(1.0);
        let half = (ZEROS / fc).ceil() as usize;
        let taps = half * 2;
        let entries = l.saturating_mul(taps);
        if entries > MAX_TABLE_ENTRIES {
            return Err(AudioError::Unsupported(format!(
                "sample rate {src} Hz cannot be resampled to {dst} Hz"
            )));
        }
        let mut table = vec![0.0f32; entries];
        if src != dst {
            let i0_beta = bessel_i0(KAISER_BETA);
            let hw = half as f64;
            for p in 0..l {
                let frac = p as f64 / l as f64;
                let row = &mut table[p * taps..(p + 1) * taps];
                let mut sum = 0.0f64;
                let mut tmp = vec![0.0f64; taps];
                for (t, slot) in tmp.iter_mut().enumerate() {
                    // Input sample (i0 - half + 1 + t) relative to the fractional output position (i0 + frac).
                    let x = t as f64 - (half as f64 - 1.0) - frac;
                    let r = x / hw;
                    let w = if r.abs() >= 1.0 {
                        0.0
                    } else {
                        bessel_i0(KAISER_BETA * (1.0 - r * r).sqrt()) / i0_beta
                    };
                    let v = fc * sinc(fc * x) * w;
                    *slot = v;
                    sum += v;
                }
                let norm = if sum.abs() > 1e-12 { 1.0 / sum } else { 1.0 };
                for (dst_v, v) in row.iter_mut().zip(tmp) {
                    *dst_v = (v * norm) as f32;
                }
            }
        }
        Ok(Self {
            src,
            dst,
            l,
            m,
            taps,
            table,
        })
    }

    /// Number of output samples produced for `in_len` input samples.
    pub fn output_len(&self, in_len: usize) -> usize {
        (in_len as u128 * u128::from(self.dst) / u128::from(self.src)) as usize
    }

    /// Renders output samples `[out_start, out_start + out_len)` (clamped to the available output length),
    /// appending to `out`. Input beyond either end counts as silence.
    pub fn process_range(
        &self,
        input: &[f32],
        out_start: usize,
        out_len: usize,
        out: &mut Vec<f32>,
    ) {
        let total = self.output_len(input.len());
        let end = out_start.saturating_add(out_len).min(total);
        if out_start >= end {
            return;
        }
        if self.src == self.dst {
            out.extend_from_slice(&input[out_start..end]);
            return;
        }
        out.reserve(end - out_start);
        let half = self.taps / 2;
        let len = input.len() as isize;
        for n in out_start..end {
            let pos = n as u128 * self.m as u128;
            let i0 = (pos / self.l as u128) as isize;
            let p = (pos % self.l as u128) as usize;
            let kernel = &self.table[p * self.taps..(p + 1) * self.taps];
            let base = i0 - (half as isize - 1);
            let acc = if base >= 0 && base + self.taps as isize <= len {
                let slice = &input[base as usize..base as usize + self.taps];
                dot(slice, kernel)
            } else {
                let mut a = 0.0f32;
                for (t, k) in kernel.iter().enumerate() {
                    let idx = base + t as isize;
                    if (0..len).contains(&idx) {
                        a += input[idx as usize] * k;
                    }
                }
                a
            };
            out.push(acc);
        }
    }
}

/// Resamples a whole mono buffer from `src` Hz to `dst` Hz (see the module docs for the algorithm).
pub fn resample(input: &[f32], src: u32, dst: u32) -> Result<Vec<f32>, AudioError> {
    if src == dst {
        return Ok(input.to_vec());
    }
    let r = Resampler::new(src, dst)?;
    let mut out = Vec::new();
    r.process_range(input, 0, r.output_len(input.len()), &mut out);
    Ok(out)
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    // Four accumulators let the compiler vectorise without reordering surprises.
    let mut acc = [0.0f32; 4];
    for (ca, cb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        for i in 0..4 {
            acc[i] += ca[i] * cb[i];
        }
    }
    let tail: f32 = a
        .chunks_exact(4)
        .remainder()
        .iter()
        .zip(b.chunks_exact(4).remainder())
        .map(|(x, y)| x * y)
        .sum();
    acc[0] + acc[1] + acc[2] + acc[3] + tail
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        let px = std::f64::consts::PI * x;
        px.sin() / px
    }
}

/// Modified Bessel function of the first kind, order 0 (power series; converges fast for the arguments used here).
fn bessel_i0(x: f64) -> f64 {
    let q = x * x / 4.0;
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..64 {
        term *= q / (k as f64 * k as f64);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

fn gcd(a: u32, b: u32) -> u32 {
    let (mut a, mut b) = (a, b);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, rate: u32, secs: f64) -> Vec<f32> {
        let n = (f64::from(rate) * secs) as usize;
        (0..n)
            .map(|i| (2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(rate)).sin() as f32)
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    #[test]
    fn identity_rate_copies() {
        let x = sine(440.0, 48_000, 0.1);
        assert_eq!(resample(&x, 48_000, 48_000).unwrap(), x);
    }

    #[test]
    fn output_length_is_floor_of_ratio() {
        let x = vec![0.0f32; 44_100];
        assert_eq!(resample(&x, 44_100, 48_000).unwrap().len(), 48_000);
        let x = vec![0.0f32; 96_000];
        assert_eq!(resample(&x, 96_000, 48_000).unwrap().len(), 48_000);
        let x = vec![0.0f32; 22_050];
        assert_eq!(resample(&x, 22_050, 48_000).unwrap().len(), 48_000);
    }

    #[test]
    fn upsample_preserves_sine_amplitude_and_timing() {
        let src = sine(1000.0, 44_100, 1.0);
        let out = resample(&src, 44_100, 48_000).unwrap();
        let reference = sine(1000.0, 48_000, 1.0);
        // Compare away from the edges (zero padding affects the first/last kernel half-width).
        let a = 2_000..out.len() - 2_000;
        let err: f64 = out[a.clone()]
            .iter()
            .zip(&reference[a.clone()])
            .map(|(x, y)| f64::from(x - y).powi(2))
            .sum::<f64>()
            / a.len() as f64;
        assert!(err.sqrt() < 1e-3, "rms error {}", err.sqrt());
    }

    #[test]
    fn downsample_attenuates_above_new_nyquist() {
        // 30 kHz tone at 96 kHz is above the 24 kHz Nyquist of 48 kHz and must vanish; 5 kHz must stay.
        let hi = resample(&sine(30_000.0, 96_000, 0.5), 96_000, 48_000).unwrap();
        let lo = resample(&sine(5_000.0, 96_000, 0.5), 96_000, 48_000).unwrap();
        let mid = 2_000..hi.len() - 2_000;
        assert!(
            rms(&hi[mid.clone()]) < 1e-3,
            "aliasing rms {}",
            rms(&hi[mid.clone()])
        );
        assert!((rms(&lo[mid]) - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.01);
    }

    #[test]
    fn dc_gain_is_unity() {
        let x = vec![0.5f32; 22_050];
        let out = resample(&x, 22_050, 48_000).unwrap();
        for v in &out[2_000..out.len() - 2_000] {
            assert!((v - 0.5).abs() < 1e-4);
        }
    }

    #[test]
    fn range_rendering_matches_whole_rendering() {
        let x = sine(700.0, 44_100, 2.0);
        let r = Resampler::new(44_100, 48_000).unwrap();
        let whole = resample(&x, 44_100, 48_000).unwrap();
        let mut part = Vec::new();
        r.process_range(&x, 12_345, 20_000, &mut part);
        assert_eq!(part, whole[12_345..32_345]);
    }

    #[test]
    fn empty_and_out_of_range_inputs_do_not_panic() {
        assert!(resample(&[], 44_100, 48_000).unwrap().is_empty());
        let r = Resampler::new(44_100, 48_000).unwrap();
        let mut out = Vec::new();
        r.process_range(&[0.1, 0.2, 0.3], 1_000_000, 10, &mut out);
        assert!(out.is_empty());
        r.process_range(&[0.1], 0, usize::MAX, &mut out);
        assert!(out.len() <= 2);
    }

    #[test]
    fn bad_rates_are_errors() {
        assert!(matches!(
            Resampler::new(0, 48_000),
            Err(AudioError::InvalidConfig(_))
        ));
        assert!(matches!(
            Resampler::new(48_000, 0),
            Err(AudioError::InvalidConfig(_))
        ));
    }
}

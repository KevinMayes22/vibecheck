//! Sample-rate conversion. **This file is the single swap point for the resampler**: nothing else in `vc-core::audio`
//! knows the algorithm.
//!
//! # Algorithm (VC-04: the golden reference, `tools/FEATURES.md` section 1)
//!
//! A polyphase Kaiser-windowed sinc, identical to
//! `scipy.signal.resample_poly(x, up, down, window=('kaiser', 5.0), padtype='constant')` and to `resample_to_48k` in
//! `tools/golden.py`, which produced the golden 48 kHz samples. All arithmetic is float64; the output is cast to
//! float32 once.
//!
//! ```text
//! g = gcd(dst, src); up = dst / g; down = src / g          # 44100 -> 48000: up 160, down 147
//! max_rate = max(up, down); f_c = 1 / max_rate; half_len = 10 * max_rate; N = 2 * half_len + 1
//! h[k] = f_c * sinc(f_c * (k - half_len)) * kaiser(N, 5.0)[k];  h /= sum(h);  h *= up
//! n_out = ceil(n_in * up / down)
//! y[j] = sum over 0 <= i < n_in with |j*down - i*up| <= half_len of x[i] * h[j*down - i*up + half_len]
//! ```
//!
//! Samples outside the input count as zero (no edge padding); output sample `j` sits at `j / dst` seconds (the filter
//! is centred, zero group delay). Terms are accumulated in the same order as the reference (descending `i`), so the
//! float32 output normally equals the golden samples bit for bit and otherwise differs by one ulp (float64 rounding
//! of `sin`/`I0`/the tap sum).
//!
//! # Odd rates
//!
//! The filter has `20 * max(up, down) + 1` taps, which explodes for a rate that shares few factors with 48 kHz
//! (47999 Hz would need 960 001 taps). When `max(up, down)` exceeds [`MAX_RATIO_FACTOR`] the ratio is replaced by the
//! closest fraction whose terms are both within the cap ([`ResamplePath::Approximate`]); the audio is then played
//! back `ratio_error_ppm` too fast or slow (for example 47999 Hz -> 1/1, 21 ppm), which is inaudible and irrelevant
//! to the embedding. Every standard rate (8k, 11.025k, 16k, 22.05k, 24k, 32k, 44.1k, 48k, 88.2k, 96k, 176.4k, 192k,
//! 352.8k, 384k) is exact.
//!
//! Rates below [`MIN_SAMPLE_RATE`] (1 kHz) and odd rates whose best approximation is off by more than
//! [`MAX_RATIO_ERROR_PPM`] (1000 ppm, 0.1 %; no rate from 1 kHz to 5.6 MHz is, only absurd header values) are
//! rejected with [`AudioError::UnsupportedSampleRate`] instead of being silently sped up or slowed down.
//!
//! [`Resampler::process_range`] renders any output range independently, so callers can resample only the windows
//! they need without materialising the whole track at 48 kHz; the result equals the same range of a whole render.

use super::error::AudioError;

/// Largest `max(up, down)` resampled exactly (filter of 20 001 taps). Above it the ratio is approximated.
pub const MAX_RATIO_FACTOR: u32 = 1000;
/// Lowest accepted sample rate, source or destination (no real music file is below it; such a header is corrupt).
pub const MIN_SAMPLE_RATE: u32 = 1_000;
/// Largest accepted `|ratio_error_ppm|` of a [`ResamplePath::Approximate`] conversion.
pub const MAX_RATIO_ERROR_PPM: f64 = 1_000.0;
/// Kaiser window shape of the reference (`window=('kaiser', 5.0)`).
const KAISER_BETA: f64 = 5.0;
/// Filter half length in units of `max(up, down)` (scipy's `half_len = 10 * max_rate`).
const HALF_LEN_FACTOR: u64 = 10;

/// How a [`Resampler`] converts between its two rates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ResamplePath {
    /// Same rate: samples are copied.
    Identity,
    /// The exact rational ratio `up / down` (reduced).
    Exact {
        /// Upsampling factor.
        up: u32,
        /// Downsampling factor.
        down: u32,
    },
    /// The ratio's terms exceed [`MAX_RATIO_FACTOR`]; the nearest fraction within the cap is used instead.
    Approximate {
        /// Upsampling factor used.
        up: u32,
        /// Downsampling factor used.
        down: u32,
        /// Relative error of `up / down` against the true ratio, in parts per million (signed: positive means the
        /// output is slightly longer, i.e. slowed down).
        ratio_error_ppm: f64,
    },
}

/// A prepared rational resampler for one `(src, dst)` rate pair. Cheap to reuse across many ranges.
#[derive(Debug, Clone)]
pub struct Resampler {
    path: ResamplePath,
    up: u64,
    down: u64,
    half_len: u64,
    /// Filter taps, already scaled by `up` (`h * up` in the spec); empty for [`ResamplePath::Identity`].
    taps: Vec<f64>,
}

impl Resampler {
    /// Builds the filter. Fails on zero rates ([`AudioError::InvalidConfig`]), on rates below
    /// [`MIN_SAMPLE_RATE`] and on approximations worse than [`MAX_RATIO_ERROR_PPM`]
    /// ([`AudioError::UnsupportedSampleRate`], reported for `src`, the file's rate).
    pub fn new(src: u32, dst: u32) -> Result<Self, AudioError> {
        if src == 0 || dst == 0 {
            return Err(AudioError::InvalidConfig(format!(
                "sample rate must be non-zero (src {src}, dst {dst})"
            )));
        }
        if let Some(rate) = [src, dst].into_iter().find(|&r| r < MIN_SAMPLE_RATE) {
            return Err(AudioError::UnsupportedSampleRate {
                rate,
                reason: format!("below the {MIN_SAMPLE_RATE} Hz minimum"),
            });
        }
        if src == dst {
            return Ok(Self {
                path: ResamplePath::Identity,
                up: 1,
                down: 1,
                half_len: 0,
                taps: Vec::new(),
            });
        }
        let g = gcd(src, dst);
        let (up, down) = (dst / g, src / g);
        let path = if up.max(down) <= MAX_RATIO_FACTOR {
            ResamplePath::Exact { up, down }
        } else {
            let (up, down) = approximate_ratio(dst, src, MAX_RATIO_FACTOR);
            let exact = f64::from(dst) / f64::from(src);
            let used = f64::from(up) / f64::from(down);
            let ratio_error_ppm = (used / exact - 1.0) * 1e6;
            if ratio_error_ppm.abs() > MAX_RATIO_ERROR_PPM {
                return Err(AudioError::UnsupportedSampleRate {
                    rate: src,
                    reason: format!(
                        "converting to {dst} Hz would change the speed by {ratio_error_ppm:.0} ppm (limit {MAX_RATIO_ERROR_PPM:.0})"
                    ),
                });
            }
            ResamplePath::Approximate {
                up,
                down,
                ratio_error_ppm,
            }
        };
        let (up, down) = match path {
            ResamplePath::Exact { up, down } | ResamplePath::Approximate { up, down, .. } => {
                (u64::from(up), u64::from(down))
            }
            ResamplePath::Identity => (1, 1),
        };
        let (taps, half_len) = kaiser_sinc_filter(up, down);
        Ok(Self {
            path,
            up,
            down,
            half_len,
            taps,
        })
    }

    /// Which conversion this resampler performs (record it when it is [`ResamplePath::Approximate`]).
    pub fn path(&self) -> ResamplePath {
        self.path
    }

    /// Number of output samples produced for `in_len` input samples: `ceil(in_len * up / down)`.
    pub fn output_len(&self, in_len: usize) -> usize {
        let num = in_len as u128 * u128::from(self.up);
        num.div_ceil(u128::from(self.down)).min(usize::MAX as u128) as usize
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
        if self.path == ResamplePath::Identity {
            out.extend_from_slice(&input[out_start..end]);
            return;
        }
        out.reserve(end - out_start);
        let last = input.len() as u64 - 1; // input is non-empty: total > 0
        let (up, down, half) = (self.up, self.down, self.half_len);
        for j in out_start as u64..end as u64 {
            let t = j * down; // position on the upsampled grid
            // Inputs i with |t - i*up| <= half: ceil((t - half) / up) ..= floor((t + half) / up).
            let lo = t.saturating_sub(half).div_ceil(up);
            let hi = ((t + half) / up).min(last);
            let mut acc = 0.0f64;
            // Descending i, like the reference loop (k = -kmax..=kmax with i = i0 - k).
            for i in (lo..=hi).rev() {
                acc += f64::from(input[i as usize]) * self.taps[(t + half - i * up) as usize];
            }
            out.push(acc as f32);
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

/// `(h * up, half_len)` exactly as `kaiser_sinc_filter` in `tools/golden.py` (scipy `firwin` with a Kaiser window).
fn kaiser_sinc_filter(up: u64, down: u64) -> (Vec<f64>, u64) {
    let max_rate = up.max(down);
    let f_c = 1.0 / max_rate as f64;
    let half_len = HALF_LEN_FACTOR * max_rate;
    let n = (2 * half_len + 1) as usize;
    let alpha = (n - 1) as f64 / 2.0;
    let i0_beta = bessel_i0(KAISER_BETA);
    let mut h: Vec<f64> = (0..n)
        .map(|k| {
            let m = k as f64 - half_len as f64;
            let r = (k as f64 - alpha) / alpha;
            let w = bessel_i0(KAISER_BETA * (1.0 - r * r).max(0.0).sqrt()) / i0_beta;
            f_c * sinc(f_c * m) * w
        })
        .collect();
    let sum = pairwise_sum(&h);
    for v in &mut h {
        *v /= sum;
    }
    let upf = up as f64;
    for v in &mut h {
        *v *= upf;
    }
    (h, half_len)
}

/// `numpy.sinc`: `sin(pi x) / (pi x)`, with numpy's substitution of `1e-20` for `x == 0`.
fn sinc(x: f64) -> f64 {
    let y = std::f64::consts::PI * if x == 0.0 { 1.0e-20 } else { x };
    y.sin() / y
}

/// Sum in numpy's pairwise order (`pairwise_sum` in `loops_utils.h`), so the DC normalisation rounds like the
/// reference.
fn pairwise_sum(a: &[f64]) -> f64 {
    const BLOCK: usize = 128;
    let n = a.len();
    if n < 8 {
        return a.iter().fold(0.0, |s, v| s + v);
    }
    if n <= BLOCK {
        let mut r = [0.0f64; 8];
        r.copy_from_slice(&a[..8]);
        let mut i = 8;
        while i + 8 <= n {
            for (k, rk) in r.iter_mut().enumerate() {
                *rk += a[i + k];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        for v in &a[i..] {
            res += v;
        }
        return res;
    }
    let mut n2 = n / 2;
    n2 -= n2 % 8;
    pairwise_sum(&a[..n2]) + pairwise_sum(&a[n2..])
}

/// Modified Bessel function of the first kind, order 0 (power series; converges fast for the arguments used here).
fn bessel_i0(x: f64) -> f64 {
    let q = x * x / 4.0;
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..200 {
        term *= q / (k as f64 * k as f64);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// The fraction `up / down` closest to `num / den` with `1 <= up, down <= cap`, reduced. Ties go to the smaller
/// denominator.
fn approximate_ratio(num: u32, den: u32, cap: u32) -> (u32, u32) {
    let target = f64::from(num) / f64::from(den);
    let mut best = (1u32, 1u32);
    let mut best_err = f64::INFINITY;
    for down in 1..=cap {
        let up = (target * f64::from(down))
            .round()
            .clamp(1.0, f64::from(cap)) as u32;
        let err = (f64::from(up) / f64::from(down) - target).abs();
        if err < best_err {
            best = (up, down);
            best_err = err;
        }
    }
    let g = gcd(best.0, best.1);
    (best.0 / g, best.1 / g)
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
        assert_eq!(
            Resampler::new(48_000, 48_000).unwrap().path(),
            ResamplePath::Identity
        );
    }

    #[test]
    fn output_length_is_ceil_of_ratio() {
        let x = vec![0.0f32; 44_100];
        assert_eq!(resample(&x, 44_100, 48_000).unwrap().len(), 48_000);
        let x = vec![0.0f32; 96_000];
        assert_eq!(resample(&x, 96_000, 48_000).unwrap().len(), 48_000);
        let x = vec![0.0f32; 22_050];
        assert_eq!(resample(&x, 22_050, 48_000).unwrap().len(), 48_000);
        // ceil, like scipy: 1 sample at 44.1 kHz -> ceil(160 / 147) = 2; 3 samples at 96 kHz -> 2.
        assert_eq!(resample(&[0.5], 44_100, 48_000).unwrap().len(), 2);
        assert_eq!(resample(&[0.1, 0.2, 0.3], 96_000, 48_000).unwrap().len(), 2);
        let r = Resampler::new(44_100, 48_000).unwrap();
        assert_eq!(r.output_len(882_000), 960_000);
        assert_eq!(r.output_len(3_307_500), 3_600_000);
        assert_eq!(r.output_len(882_001), 960_002);
    }

    #[test]
    fn filter_matches_reference_shape() {
        // 44.1 kHz: up 160, down 147 -> 3201 taps, half_len 1600, symmetric, sum == up.
        let (h, half) = kaiser_sinc_filter(160, 147);
        assert_eq!(half, 1600);
        assert_eq!(h.len(), 3201);
        for k in 0..h.len() {
            assert!((h[k] - h[h.len() - 1 - k]).abs() <= 1e-15 * h[half as usize].abs());
        }
        assert!((h.iter().sum::<f64>() - 160.0).abs() < 1e-9);
        // Centre tap: f_c * kaiser(centre) = 1/160 * 1, normalised then * up -> close to 1.0.
        assert!(
            (h[half as usize] - 1.0).abs() < 0.01,
            "{}",
            h[half as usize]
        );
    }

    #[test]
    fn bessel_i0_known_values() {
        // Abramowitz & Stegun table 9.8: I0(1) = 1.266065878, I0(5) = 27.23987182.
        assert!((bessel_i0(0.0) - 1.0).abs() < 1e-15);
        assert!((bessel_i0(1.0) - 1.266_065_877_752_008_4).abs() < 1e-14);
        assert!((bessel_i0(5.0) - 27.239_871_823_604_442).abs() < 1e-12);
    }

    #[test]
    fn pairwise_sum_matches_plain_sum() {
        let v: Vec<f64> = (0..3201).map(|i| (i as f64 * 0.37).sin()).collect();
        let plain: f64 = v.iter().sum();
        assert!((pairwise_sum(&v) - plain).abs() < 1e-12);
        assert_eq!(pairwise_sum(&[1.0, 2.0, 3.0]), 6.0);
        assert_eq!(pairwise_sum(&[]), 0.0);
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
        // Kaiser beta 5 gives about 50 dB of stop-band attenuation (the reference design, not a hi-fi one).
        let hi = resample(&sine(30_000.0, 96_000, 0.5), 96_000, 48_000).unwrap();
        let lo = resample(&sine(5_000.0, 96_000, 0.5), 96_000, 48_000).unwrap();
        let mid = 2_000..hi.len() - 2_000;
        assert!(
            rms(&hi[mid.clone()]) < 1e-2,
            "aliasing rms {}",
            rms(&hi[mid.clone()])
        );
        assert!((rms(&lo[mid]) - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.01);
    }

    #[test]
    fn dc_gain_is_unity_within_the_reference_ripple() {
        // The taps sum to `up` overall but each polyphase branch only approximately: scipy's resample_poly gives a
        // maximum deviation of 3.3757e-4 for this exact input (measured), so this checks the same ripple.
        let x = vec![0.5f32; 22_050];
        let out = resample(&x, 22_050, 48_000).unwrap();
        let worst = out[2_000..out.len() - 2_000]
            .iter()
            .map(|v| (v - 0.5).abs())
            .fold(0.0f32, f32::max);
        assert!((worst - 3.3757e-4).abs() < 1e-6, "{worst}");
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
        r.process_range(&[], 0, 10, &mut out);
        assert!(out.is_empty());
        r.process_range(&[0.1, 0.2, 0.3], 1_000_000, 10, &mut out);
        assert!(out.is_empty());
        r.process_range(&[0.1], 0, usize::MAX, &mut out);
        assert_eq!(out.len(), 2);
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
        for (src, dst) in [(999, 48_000), (1, 48_000), (48_000, 999)] {
            assert!(
                matches!(
                    Resampler::new(src, dst),
                    Err(AudioError::UnsupportedSampleRate { rate: 999 | 1, .. })
                ),
                "{src} -> {dst}"
            );
        }
        assert!(Resampler::new(MIN_SAMPLE_RATE, 48_000).is_ok());
        // 100 MHz -> 48 kHz needs 0.00048; the smallest fraction within the cap is 1/1000, +108 %. (A scan of
        // 1 kHz..5.6 MHz found no rate over 1000 ppm: the guard only catches absurd header values.)
        assert!(matches!(
            Resampler::new(100_000_000, 48_000),
            Err(AudioError::UnsupportedSampleRate {
                rate: 100_000_000,
                ..
            })
        ));
    }

    #[test]
    fn standard_rates_are_exact_and_small() {
        for src in [
            8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 88_200, 96_000, 176_400,
            192_000, 352_800, 384_000,
        ] {
            let r = Resampler::new(src, 48_000).unwrap();
            assert!(
                matches!(r.path(), ResamplePath::Exact { .. }),
                "{src}: {:?}",
                r.path()
            );
            assert!(r.taps.len() <= 20 * MAX_RATIO_FACTOR as usize + 1, "{src}");
        }
        assert_eq!(
            Resampler::new(44_100, 48_000).unwrap().path(),
            ResamplePath::Exact { up: 160, down: 147 }
        );
    }

    #[test]
    fn odd_rates_are_approximated_with_a_bounded_filter() {
        // 47999 Hz would need 960 001 taps exactly; it becomes 1/1 (21 ppm).
        let r = Resampler::new(47_999, 48_000).unwrap();
        match r.path() {
            ResamplePath::Approximate {
                up,
                down,
                ratio_error_ppm,
            } => {
                assert_eq!((up, down), (1, 1));
                assert!((ratio_error_ppm + 20.83).abs() < 0.01, "{ratio_error_ppm}");
            }
            other => panic!("{other:?}"),
        }
        // A prime rate: the error stays tiny and the filter bounded.
        for src in [44_101, 7_919, 383_987, 96_001] {
            let r = Resampler::new(src, 48_000).unwrap();
            let ResamplePath::Approximate {
                up,
                down,
                ratio_error_ppm,
            } = r.path()
            else {
                panic!("{src}: {:?}", r.path());
            };
            assert!(up.max(down) <= MAX_RATIO_FACTOR, "{src}");
            assert!(
                ratio_error_ppm.abs() < 1000.0,
                "{src}: {ratio_error_ppm} ppm"
            );
            assert!(r.taps.len() <= 20 * MAX_RATIO_FACTOR as usize + 1);
            let out = resample(&sine(440.0, src, 0.2), src, 48_000).unwrap();
            assert!(out.iter().all(|v| v.is_finite()));
            assert_eq!(out.len(), r.output_len((f64::from(src) * 0.2) as usize));
        }
    }

    #[test]
    fn approximate_ratio_finds_nearest_fraction() {
        assert_eq!(approximate_ratio(48_000, 44_100, 1000), (160, 147));
        assert_eq!(approximate_ratio(48_000, 47_999, 1000), (1, 1));
        assert_eq!(approximate_ratio(3, 2, 1000), (3, 2));
    }
}

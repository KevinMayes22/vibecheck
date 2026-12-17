//! Fitting one window to the 10 s model input (`tools/FEATURES.md` section 2, the VC-04 half of the PLAN section 4
//! rule; `extractor_input` in `tools/golden.py`).
//!
//! | Window length `n` | Path | Result |
//! |---|---|---|
//! | `n == 480000` | [`FitPath::Exact`] | used as is (every window of a track longer than 15 s) |
//! | `0 < n < 480000` | [`FitPath::RepeatPad`] | `480000 / n` whole copies, then zeros up to 480000 (HF `repeatpad`) |
//! | `480000 < n <= 720000` | [`FitPath::HeadCrop`] | the first 480000 samples (replaces HF's *random* `rand_trunc`) |
//!
//! `n == 0` and `n > 720000` are errors: decoding turns empty audio into a decode error and windowing never produces
//! a window longer than the 15 s whole-clip limit.

use std::borrow::Cow;

use super::error::ModelError;

/// Samples the audio encoder takes: `nb_max_samples` = 10 s at 48 kHz.
pub const MODEL_INPUT_SAMPLES: usize = 480_000;
/// Longest window accepted: a whole clip of up to 15 s (PLAN section 4).
pub const MAX_WINDOW_SAMPLES: usize = 720_000;

/// How a window was fitted to [`MODEL_INPUT_SAMPLES`] (`extractor_path` in the golden index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitPath {
    /// Exactly 10 s, used as is.
    Exact,
    /// Shorter: tiled `480000 / n` times and right-padded with zeros.
    RepeatPad,
    /// A 10-15 s whole clip: the first 10 s.
    HeadCrop,
}

impl FitPath {
    /// The path a window of `len` samples takes.
    pub fn for_len(len: usize) -> Result<Self, ModelError> {
        match len {
            0 => Err(ModelError::EmptyWindow),
            MODEL_INPUT_SAMPLES => Ok(Self::Exact),
            n if n < MODEL_INPUT_SAMPLES => Ok(Self::RepeatPad),
            n if n <= MAX_WINDOW_SAMPLES => Ok(Self::HeadCrop),
            n => Err(ModelError::WindowTooLong {
                len: n,
                max: MAX_WINDOW_SAMPLES,
            }),
        }
    }

    /// The name used in `fixtures/golden/index.json` (`exact`, `repeatpad`, `head_crop`).
    pub fn golden_name(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::RepeatPad => "repeatpad",
            Self::HeadCrop => "head_crop",
        }
    }
}

/// Fits `window` to exactly [`MODEL_INPUT_SAMPLES`] samples. Borrows when no copy is needed.
pub fn fit_window(window: &[f32]) -> Result<(Cow<'_, [f32]>, FitPath), ModelError> {
    let path = FitPath::for_len(window.len())?;
    let fitted = match path {
        FitPath::Exact => Cow::Borrowed(window),
        FitPath::HeadCrop => Cow::Borrowed(&window[..MODEL_INPUT_SAMPLES]),
        FitPath::RepeatPad => {
            let mut out = Vec::with_capacity(MODEL_INPUT_SAMPLES);
            for _ in 0..MODEL_INPUT_SAMPLES / window.len() {
                out.extend_from_slice(window);
            }
            out.resize(MODEL_INPUT_SAMPLES, 0.0);
            Cow::Owned(out)
        }
    };
    Ok((fitted, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_by_length() {
        assert!(matches!(FitPath::for_len(0), Err(ModelError::EmptyWindow)));
        assert_eq!(FitPath::for_len(1).unwrap(), FitPath::RepeatPad);
        assert_eq!(FitPath::for_len(479_999).unwrap(), FitPath::RepeatPad);
        assert_eq!(FitPath::for_len(480_000).unwrap(), FitPath::Exact);
        assert_eq!(FitPath::for_len(480_001).unwrap(), FitPath::HeadCrop);
        assert_eq!(FitPath::for_len(720_000).unwrap(), FitPath::HeadCrop);
        assert!(matches!(
            FitPath::for_len(720_001),
            Err(ModelError::WindowTooLong { len: 720_001, .. })
        ));
    }

    #[test]
    fn exact_and_head_crop_borrow() {
        let w: Vec<f32> = (0..600_000).map(|i| i as f32).collect();
        let (f, p) = fit_window(&w[..480_000]).unwrap();
        assert_eq!(p, FitPath::Exact);
        assert!(matches!(f, Cow::Borrowed(_)));
        let (f, p) = fit_window(&w).unwrap();
        assert_eq!(p, FitPath::HeadCrop);
        assert!(matches!(f, Cow::Borrowed(_)));
        assert_eq!(f.len(), 480_000);
        assert_eq!(f[479_999], 479_999.0);
    }

    #[test]
    fn repeatpad_tiles_whole_copies_then_zeros() {
        // 6 s: one copy + 192000 zeros (no partial repeat).
        let w = vec![0.5f32; 288_000];
        let (f, p) = fit_window(&w).unwrap();
        assert_eq!(p, FitPath::RepeatPad);
        assert_eq!(f.len(), 480_000);
        assert!(f[..288_000].iter().all(|&v| v == 0.5));
        assert!(f[288_000..].iter().all(|&v| v == 0.0));
        // 0.7 s: 14 copies + 9600 zeros.
        let w: Vec<f32> = (0..33_600).map(|i| 1.0 + i as f32).collect();
        let (f, _) = fit_window(&w).unwrap();
        for c in 0..14 {
            assert_eq!(&f[c * 33_600..(c + 1) * 33_600], &w[..]);
        }
        assert!(f[14 * 33_600..].iter().all(|&v| v == 0.0));
        assert_eq!(480_000 - 14 * 33_600, 9_600);
        // 1 sample: 480000 copies, no zeros.
        let (f, _) = fit_window(&[0.25]).unwrap();
        assert!(f.iter().all(|&v| v == 0.25));
    }
}

//! Windowing per PLAN section 4. Pure arithmetic on sample counts at 48 kHz; no audio data is touched here.
//!
//! With `n` the 48 kHz length, `W` = `window_secs` (10 s) and the tail threshold `min_tail_secs` (5 s):
//!
//! 1. `n <= whole_clip_max_secs` (15 s): one window, the whole clip, starting at 0. It may be shorter than `W` and up to
//!    15 s long.
//! 2. Longer: full `W` windows on the `stride_secs` grid while they fit. If the uncovered remainder after the last one is
//!    at least `min_tail_secs`, one more full window aligned to the track end (`start = n - W`) is added; otherwise the
//!    remainder is dropped. Every window of a longer track is therefore exactly `W` long.
//! 3. More than `max_windows` (24) of those: exactly `max_windows` full windows at
//!    `start_i = floor((n - W) * i / (max_windows - 1))`, first at the start, last ending at the track end.
//!
//! Fitting a window to the model's 10 s input (repeat-pad short, head-crop long) is the preprocessor's job (VC-04).

use super::TARGET_SAMPLE_RATE;
use super::error::AudioError;

/// Windowing parameters. Defaults are the PLAN section 4 values.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowConfig {
    /// Clips up to this long are embedded as a single window.
    pub whole_clip_max_secs: f64,
    /// Window length in seconds.
    pub window_secs: f64,
    /// Distance between window starts in seconds.
    pub stride_secs: f64,
    /// Maximum windows per track.
    pub max_windows: usize,
    /// A trailing partial window shorter than this is dropped.
    pub min_tail_secs: f64,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            whole_clip_max_secs: 15.0,
            window_secs: 10.0,
            stride_secs: 10.0,
            max_windows: 24,
            min_tail_secs: 5.0,
        }
    }
}

impl WindowConfig {
    fn validate(&self) -> Result<(), AudioError> {
        let ok = |v: f64| v.is_finite() && v > 0.0;
        if !ok(self.window_secs) || !ok(self.stride_secs) {
            return Err(AudioError::InvalidConfig(
                "window and stride must be positive".into(),
            ));
        }
        if !self.whole_clip_max_secs.is_finite() || self.whole_clip_max_secs < 0.0 {
            return Err(AudioError::InvalidConfig(
                "whole_clip_max_secs must be >= 0".into(),
            ));
        }
        if !self.min_tail_secs.is_finite() || self.min_tail_secs < 0.0 {
            return Err(AudioError::InvalidConfig(
                "min_tail_secs must be >= 0".into(),
            ));
        }
        if self.max_windows == 0 {
            return Err(AudioError::InvalidConfig("max_windows must be >= 1".into()));
        }
        Ok(())
    }
}

/// One planned window, in 48 kHz sample units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSpec {
    /// First sample (48 kHz) of the window.
    pub start_sample: usize,
    /// Length in samples: the whole clip (<= 15 s) for a short track, otherwise exactly the window length.
    pub len: usize,
}

impl WindowSpec {
    /// Start time in seconds.
    pub fn start_sec(&self) -> f64 {
        self.start_sample as f64 / f64::from(TARGET_SAMPLE_RATE)
    }
}

fn secs_to_samples(secs: f64) -> usize {
    (secs * f64::from(TARGET_SAMPLE_RATE)).round() as usize
}

/// Plans the windows for a track of `total_samples` samples at 48 kHz.
pub fn plan_windows(
    total_samples: usize,
    cfg: &WindowConfig,
) -> Result<Vec<WindowSpec>, AudioError> {
    cfg.validate()?;
    if total_samples == 0 {
        return Ok(Vec::new());
    }
    if total_samples <= secs_to_samples(cfg.whole_clip_max_secs) {
        return Ok(vec![WindowSpec {
            start_sample: 0,
            len: total_samples,
        }]);
    }
    let win = secs_to_samples(cfg.window_secs).max(1);
    if total_samples < win {
        // Only reachable with a whole-clip limit below the window length.
        return Ok(vec![WindowSpec {
            start_sample: 0,
            len: total_samples,
        }]);
    }
    let stride = secs_to_samples(cfg.stride_secs).max(1);
    let min_tail = secs_to_samples(cfg.min_tail_secs).max(1);

    // Full windows on the stride grid while they fit, then maybe one end-aligned window for a long enough remainder.
    let full = (total_samples - win) / stride + 1;
    let covered_end = (full - 1) * stride + win;
    let has_tail = total_samples - covered_end >= min_tail;
    if full + usize::from(has_tail) <= cfg.max_windows {
        let mut specs: Vec<WindowSpec> = (0..full)
            .map(|i| WindowSpec {
                start_sample: i * stride,
                len: win,
            })
            .collect();
        if has_tail {
            specs.push(WindowSpec {
                start_sample: total_samples - win,
                len: win,
            });
        }
        return Ok(specs);
    }

    // Cap applies: evenly spread full-length windows across the track.
    let span = total_samples - win;
    let n = cfg.max_windows;
    let specs = (0..n)
        .map(|i| {
            let start = if n == 1 {
                span / 2
            } else {
                (span as u128 * i as u128 / (n as u128 - 1)) as usize
            };
            WindowSpec {
                start_sample: start,
                len: win,
            }
        })
        .collect();
    Ok(specs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: usize = TARGET_SAMPLE_RATE as usize;

    fn plan(secs: f64) -> Vec<WindowSpec> {
        plan_windows((secs * SR as f64) as usize, &WindowConfig::default()).unwrap()
    }

    #[test]
    fn empty_input_has_no_windows() {
        assert!(
            plan_windows(0, &WindowConfig::default())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn short_clips_are_one_whole_window() {
        for secs in [0.5, 4.0, 10.0, 14.9, 15.0] {
            let w = plan(secs);
            assert_eq!(w.len(), 1, "{secs}");
            assert_eq!(w[0].start_sample, 0);
            assert_eq!(w[0].len, (secs * SR as f64) as usize);
        }
    }

    #[test]
    fn medium_tracks_use_ten_second_stride() {
        let w = plan(35.0);
        let starts: Vec<f64> = w.iter().map(WindowSpec::start_sec).collect();
        assert_eq!(starts, vec![0.0, 10.0, 20.0, 25.0]);
        assert!(w.iter().all(|s| s.len == 10 * SR), "every window is 10 s");
        assert_eq!(w[3].start_sample + w[3].len, 35 * SR, "end-aligned tail");

        let w = plan(25.0);
        let starts: Vec<f64> = w.iter().map(WindowSpec::start_sec).collect();
        assert_eq!(starts, vec![0.0, 10.0, 15.0]);
        assert!(w.iter().all(|s| s.len == 10 * SR));

        // Just over the whole-clip limit: one full window plus an end-aligned one.
        let w = plan_windows(15 * SR + 1, &WindowConfig::default()).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!(w[1].start_sample, 5 * SR + 1);
    }

    #[test]
    fn tiny_tail_is_dropped() {
        let w = plan(34.0);
        assert_eq!(w.len(), 3);
        assert!(w.iter().all(|s| s.len == 10 * SR));
        let w = plan(20.5);
        assert_eq!(w.len(), 2);
        // Remainder of 4.999.. s is dropped, exactly 5 s is kept.
        assert_eq!(
            plan_windows(25 * SR - 1, &WindowConfig::default())
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            plan_windows(25 * SR, &WindowConfig::default())
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn exact_multiples() {
        assert_eq!(plan(30.0).len(), 3);
        assert_eq!(plan(240.0).len(), 24);
    }

    #[test]
    fn long_tracks_are_capped_and_spread_evenly() {
        let total = 600.0;
        let w = plan(total);
        assert_eq!(w.len(), 24);
        assert!(w.iter().all(|s| s.len == 10 * SR));
        assert_eq!(w[0].start_sample, 0);
        assert_eq!(
            w[23].start_sample + w[23].len,
            (total * SR as f64) as usize,
            "last window ends at the track end"
        );
        // Evenly spread: gaps differ by at most one sample, strictly increasing, no overlap.
        let gaps: Vec<usize> = w
            .windows(2)
            .map(|p| p[1].start_sample - p[0].start_sample)
            .collect();
        let (min, max) = (gaps.iter().min().unwrap(), gaps.iter().max().unwrap());
        assert!(max - min <= 1, "gaps {min}..{max}");
        assert!(*min >= 10 * SR);
    }

    #[test]
    fn just_over_cap_is_capped() {
        // 245 s -> 25 candidate windows (24 full + 5 s tail) -> capped to 24.
        let w = plan(245.0);
        assert_eq!(w.len(), 24);
        assert_eq!(w[23].start_sample + w[23].len, 245 * SR);
    }

    #[test]
    fn configurable_stride_and_cap() {
        let cfg = WindowConfig {
            max_windows: 3,
            stride_secs: 5.0,
            ..WindowConfig::default()
        };
        let w = plan_windows(60 * SR, &cfg).unwrap();
        assert_eq!(w.len(), 3);
        let cfg = WindowConfig {
            max_windows: 1,
            ..WindowConfig::default()
        };
        let w = plan_windows(60 * SR, &cfg).unwrap();
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].start_sample, 25 * SR);
        let cfg = WindowConfig {
            stride_secs: 5.0,
            ..WindowConfig::default()
        };
        let w = plan_windows(30 * SR, &cfg).unwrap();
        let starts: Vec<f64> = w.iter().map(WindowSpec::start_sec).collect();
        assert_eq!(starts, vec![0.0, 5.0, 10.0, 15.0, 20.0]);
        let cfg = WindowConfig {
            stride_secs: 5.0,
            min_tail_secs: 2.0,
            ..WindowConfig::default()
        };
        let w = plan_windows(33 * SR, &cfg).unwrap();
        let starts: Vec<f64> = w.iter().map(WindowSpec::start_sec).collect();
        assert_eq!(starts, vec![0.0, 5.0, 10.0, 15.0, 20.0, 23.0]);
    }

    #[test]
    fn invalid_config_is_an_error() {
        for cfg in [
            WindowConfig {
                window_secs: 0.0,
                ..WindowConfig::default()
            },
            WindowConfig {
                stride_secs: f64::NAN,
                ..WindowConfig::default()
            },
            WindowConfig {
                max_windows: 0,
                ..WindowConfig::default()
            },
            WindowConfig {
                whole_clip_max_secs: -1.0,
                ..WindowConfig::default()
            },
        ] {
            assert!(matches!(
                plan_windows(SR * 30, &cfg),
                Err(AudioError::InvalidConfig(_))
            ));
        }
    }

    #[test]
    fn windows_never_exceed_the_track() {
        for secs in [15.01, 16.0, 25.0, 241.0, 1000.0, 3599.0] {
            let total = (secs * SR as f64) as usize;
            for s in plan_windows(total, &WindowConfig::default()).unwrap() {
                assert!(s.start_sample + s.len <= total, "{secs}");
                assert_eq!(s.len, 10 * SR, "{secs}");
            }
        }
    }
}

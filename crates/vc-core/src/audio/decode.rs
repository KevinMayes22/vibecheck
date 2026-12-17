//! symphonia decoding of an in-memory buffer into mono `f32` at the file's native sample rate.
//!
//! Corrupt packets are skipped and counted (`skipped_packets`); a file that yields no audio at all is an error.
//! Panics inside the decoder (possible with hostile input) are caught and reported as [`AudioError::Corrupt`]; this
//! relies on `panic = "unwind"` (see the root `Cargo.toml`).
//!
//! Output is gapless: MP3 (LAME tag) and Vorbis are trimmed by symphonia; AAC/ALAC in MP4 is trimmed here from the edit
//! list / `iTunSMPB` (symphonia 0.6 does not apply them), see `mp4.rs`.

use std::io::Cursor;
use std::panic::catch_unwind;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use super::error::AudioError;
use super::mp4;

/// Decoded, downmixed audio at its native rate.
#[derive(Debug, Clone)]
pub struct DecodedAudio {
    /// Native sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count of the source (before downmix).
    pub channels: u16,
    /// Mono samples (mean of all channels), non-finite values replaced by 0.
    pub mono: Vec<f32>,
    /// Packets that failed to decode and were skipped.
    pub skipped_packets: u32,
}

impl DecodedAudio {
    /// Duration in seconds at the native rate.
    pub fn duration_secs(&self) -> f64 {
        self.mono.len() as f64 / f64::from(self.sample_rate)
    }
}

/// Decoded audio at its native rate and channel count, interleaved.
#[derive(Debug, Clone)]
pub struct DecodedPcm {
    /// Native sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u16,
    /// Interleaved samples (`frames * channels`), non-finite values replaced by 0.
    pub interleaved: Vec<f32>,
    /// Packets that failed to decode and were skipped.
    pub skipped_packets: u32,
}

impl DecodedPcm {
    /// Number of frames (samples per channel).
    pub fn frames(&self) -> usize {
        self.interleaved.len() / usize::from(self.channels.max(1))
    }
}

/// Hard ceiling on decoded mono samples, independent of the native rate: one hour at 48 kHz (~690 MB of `f32`).
pub const MAX_DECODED_SAMPLES: usize = 3600 * 48_000;

/// Decodes `bytes`. `ext_hint` (e.g. `"wav"`) only helps format detection; content decides.
/// `max_duration_secs` (finite, > 0) bounds memory: decoding stops with [`AudioError::TooLong`] beyond it, and never
/// holds more than [`MAX_DECODED_SAMPLES`] samples whatever the sample rate.
pub fn decode_bytes(
    bytes: &[u8],
    ext_hint: Option<&str>,
    max_duration_secs: f64,
) -> Result<DecodedAudio, AudioError> {
    if !max_duration_secs.is_finite() || max_duration_secs <= 0.0 {
        return Err(AudioError::InvalidConfig(
            "max_duration_secs must be finite and > 0".into(),
        ));
    }
    if bytes.is_empty() {
        return Err(AudioError::Empty);
    }
    match catch_unwind(|| decode_inner(bytes, ext_hint, max_duration_secs, false)) {
        Ok(r) => r.map(|(audio, _)| audio),
        Err(payload) => Err(panicked(payload.as_ref())),
    }
}

/// Like [`decode_bytes`], but keeps every channel at the native rate (for transcoding a file the player cannot read).
/// The same limits apply; `max_duration_secs` bounds the frames, so memory is at most that times the channel count.
pub fn decode_pcm_bytes(
    bytes: &[u8],
    ext_hint: Option<&str>,
    max_duration_secs: f64,
) -> Result<DecodedPcm, AudioError> {
    if !max_duration_secs.is_finite() || max_duration_secs <= 0.0 {
        return Err(AudioError::InvalidConfig(
            "max_duration_secs must be finite and > 0".into(),
        ));
    }
    if bytes.is_empty() {
        return Err(AudioError::Empty);
    }
    match catch_unwind(|| decode_inner(bytes, ext_hint, max_duration_secs, true)) {
        Ok(r) => r.map(|(audio, interleaved)| DecodedPcm {
            sample_rate: audio.sample_rate,
            channels: audio.channels,
            interleaved,
            skipped_packets: audio.skipped_packets,
        }),
        Err(payload) => Err(panicked(payload.as_ref())),
    }
}

fn panicked(payload: &(dyn std::any::Any + Send)) -> AudioError {
    AudioError::Corrupt(format!("decoder panicked: {}", panic_message(payload)))
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into())
}

/// Largest number of samples to hold for a stream at `rate` Hz.
fn sample_cap(rate: u32, max_duration_secs: f64) -> usize {
    let by_duration = (f64::from(rate) * max_duration_secs).min(usize::MAX as f64) as usize;
    by_duration.min(MAX_DECODED_SAMPLES)
}

/// Checks the frame count a container header declares against the cap. Returns how many samples to reserve: only a
/// hint, so a hostile header cannot reserve more than the input could plausibly decode to.
fn check_declared_frames(
    frames: u64,
    rate: u32,
    max_samples: usize,
    input_len: usize,
) -> Result<usize, AudioError> {
    if frames > max_samples as u64 {
        return Err(AudioError::TooLong {
            limit_secs: cap_secs(max_samples, rate),
        });
    }
    Ok((frames as usize).min(input_len.saturating_mul(64)))
}

/// The limit in seconds that `cap` samples at `rate` Hz correspond to (reported in [`AudioError::TooLong`]).
fn cap_secs(cap: usize, rate: u32) -> f64 {
    cap as f64 / f64::from(rate.max(1))
}

/// Decodes `bytes`. With `keep_all` the interleaved native-channel samples are returned (and `mono` stays empty);
/// otherwise only the mono downmix is built.
fn decode_inner(
    bytes: &[u8],
    ext_hint: Option<&str>,
    max_duration_secs: f64,
    keep_all: bool,
) -> Result<(DecodedAudio, Vec<f32>), AudioError> {
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = ext_hint {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| match e {
            SymError::Unsupported(m) => AudioError::Unsupported(m.to_string()),
            SymError::IoError(_) => AudioError::Corrupt("truncated or unreadable header".into()),
            other => AudioError::Corrupt(other.to_string()),
        })?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| AudioError::Unsupported("no audio track".into()))?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| AudioError::Unsupported("audio track has no codec parameters".into()))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| match e {
            SymError::Unsupported(m) => AudioError::Unsupported(m.to_string()),
            other => AudioError::Corrupt(other.to_string()),
        })?;

    let mut max_samples = usize::MAX;
    let mut mono: Vec<f32> = Vec::new();
    let mut all: Vec<f32> = Vec::new();
    let mut frames_done = 0usize;
    if let Some(rate) = params.sample_rate.filter(|&r| r > 0) {
        max_samples = sample_cap(rate, max_duration_secs);
        if let Some(frames) = track.num_frames {
            let reserve = check_declared_frames(frames, rate, max_samples, bytes.len())?;
            if keep_all {
                // A hint only, bounded by the input size.
                all.reserve(reserve.min(bytes.len()));
            } else {
                mono.reserve(reserve);
            }
        }
    }
    let mut sample_rate: Option<u32> = None;
    let mut channels: usize = 0;
    let mut interleaved: Vec<f32> = Vec::new();
    let mut skipped_packets = 0u32;

    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            // Truncated final packet / read past the end of a damaged file: keep what was decoded.
            Err(SymError::IoError(_)) => break,
            Err(SymError::ResetRequired) => break,
            Err(SymError::DecodeError(_)) => {
                skipped_packets += 1;
                if skipped_packets > 10_000 {
                    break;
                }
                continue;
            }
            Err(e) => {
                if frames_done == 0 {
                    return Err(AudioError::Corrupt(e.to_string()));
                }
                break;
            }
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buf) => {
                let spec = buf.spec();
                let rate = spec.rate();
                let ch = spec.channels().count();
                if rate == 0 || ch == 0 {
                    return Err(AudioError::Corrupt("invalid stream parameters".into()));
                }
                match sample_rate {
                    None => {
                        sample_rate = Some(rate);
                        channels = ch;
                        max_samples = sample_cap(rate, max_duration_secs);
                    }
                    Some(r) if r != rate || channels != ch => {
                        return Err(AudioError::Unsupported(
                            "stream changes sample rate or channel count".into(),
                        ));
                    }
                    Some(_) => {}
                }
                interleaved.clear();
                buf.copy_to_vec_interleaved(&mut interleaved);
                if keep_all {
                    // Whole frames only: a short last frame cannot be played.
                    let whole = interleaved.len() / channels * channels;
                    all.extend(interleaved[..whole].iter().map(|v| finite(*v)));
                    frames_done = all.len() / channels;
                } else if channels == 1 {
                    mono.extend(interleaved.iter().map(|v| finite(*v)));
                    frames_done = mono.len();
                } else {
                    let inv = 1.0 / channels as f32;
                    mono.extend(
                        interleaved
                            .chunks_exact(channels)
                            .map(|f| f.iter().map(|v| finite(*v)).sum::<f32>() * inv),
                    );
                    frames_done = mono.len();
                }
                if frames_done > max_samples {
                    return Err(AudioError::TooLong {
                        limit_secs: cap_secs(max_samples, rate),
                    });
                }
            }
            Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => skipped_packets += 1,
            Err(SymError::ResetRequired) => break,
            Err(e) => {
                if frames_done == 0 {
                    return Err(AudioError::Corrupt(e.to_string()));
                }
                break;
            }
        }
    }

    let Some(sample_rate) = sample_rate else {
        return Err(if skipped_packets > 0 {
            AudioError::Corrupt(format!(
                "all {skipped_packets} audio packets failed to decode"
            ))
        } else {
            AudioError::NoAudio
        });
    };
    if frames_done == 0 {
        return Err(AudioError::NoAudio);
    }
    if let Some(trim) = mp4::read_trim(bytes) {
        let (skip, keep) = trim.at_rate(sample_rate);
        // A trim that would leave nothing is bogus metadata: keep the untrimmed audio.
        if skip < frames_done {
            if keep_all {
                all.drain(..skip * channels);
                if let Some(keep) = keep.filter(|&k| k > 0) {
                    all.truncate(keep * channels);
                }
            } else {
                mono.drain(..skip);
                if let Some(keep) = keep.filter(|&k| k > 0) {
                    mono.truncate(keep);
                }
            }
        }
    }
    Ok((
        DecodedAudio {
            sample_rate,
            channels: channels.min(usize::from(u16::MAX)) as u16,
            mono,
            skipped_packets,
        },
        all,
    ))
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_cap_is_fixed_regardless_of_rate() {
        assert_eq!(sample_cap(48_000, 3600.0), MAX_DECODED_SAMPLES);
        assert_eq!(sample_cap(192_000, 3600.0), MAX_DECODED_SAMPLES);
        assert_eq!(sample_cap(384_000, 1e12), MAX_DECODED_SAMPLES);
        assert_eq!(sample_cap(8_000, 3600.0), 28_800_000);
        assert_eq!(sample_cap(44_100, 1.0), 44_100);
        assert!((cap_secs(MAX_DECODED_SAMPLES, 192_000) - 900.0).abs() < 1e-9);
    }

    #[test]
    fn declared_frames_are_checked_before_decoding() {
        let cap = sample_cap(8_000, 3600.0);
        assert!(matches!(
            check_declared_frames(1_000_000_000, 8_000, cap, 1_000),
            Err(AudioError::TooLong { limit_secs }) if (limit_secs - 3600.0).abs() < 1e-9
        ));
        // 192 kHz is held to the fixed sample ceiling: 900 s, not 3600 s.
        let cap = sample_cap(192_000, 3600.0);
        assert!(check_declared_frames(cap as u64, 192_000, cap, 1 << 30).is_ok());
        assert!(check_declared_frames(cap as u64 + 1, 192_000, cap, 1 << 30).is_err());
        // The reserve is bounded by the input size.
        assert_eq!(
            check_declared_frames(1_000_000, 8_000, cap, 100).ok(),
            Some(6_400)
        );
        assert_eq!(
            check_declared_frames(100, 8_000, cap, 1 << 20).ok(),
            Some(100)
        );
    }

    #[test]
    fn panic_payload_is_reported() {
        let payload =
            catch_unwind(|| -> u8 { std::panic::panic_any("static message") }).unwrap_err();
        assert_eq!(panic_message(payload.as_ref()), "static message");
        let payload =
            catch_unwind(|| -> u8 { std::panic::panic_any(String::from("owned")) }).unwrap_err();
        assert_eq!(panic_message(payload.as_ref()), "owned");
        let payload = catch_unwind(|| -> u8 { std::panic::panic_any(5u8) }).unwrap_err();
        assert_eq!(panic_message(payload.as_ref()), "unknown panic");
    }
}

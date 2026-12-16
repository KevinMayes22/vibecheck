//! symphonia decoding of an in-memory buffer into mono `f32` at the file's native sample rate.
//!
//! Corrupt packets are skipped and counted (`skipped_packets`); a file that yields no audio at all is an error.
//! Panics inside the decoder (possible with hostile input) are caught and reported as [`AudioError::Corrupt`].

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use super::error::AudioError;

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

/// Decodes `bytes`. `ext_hint` (e.g. `"wav"`) only helps format detection; content decides.
/// `max_duration_secs` bounds memory: decoding stops with [`AudioError::TooLong`] beyond it.
pub fn decode_bytes(
    bytes: &[u8],
    ext_hint: Option<&str>,
    max_duration_secs: f64,
) -> Result<DecodedAudio, AudioError> {
    if bytes.is_empty() {
        return Err(AudioError::Empty);
    }
    match catch_unwind(AssertUnwindSafe(|| {
        decode_inner(bytes, ext_hint, max_duration_secs)
    })) {
        Ok(r) => r,
        Err(_) => Err(AudioError::Corrupt(
            "decoder panicked on malformed input".into(),
        )),
    }
}

fn decode_inner(
    bytes: &[u8],
    ext_hint: Option<&str>,
    max_duration_secs: f64,
) -> Result<DecodedAudio, AudioError> {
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

    let mut sample_rate: Option<u32> = None;
    let mut channels: usize = 0;
    let mut mono: Vec<f32> = Vec::new();
    let mut interleaved: Vec<f32> = Vec::new();
    let mut skipped_packets = 0u32;
    let mut max_samples = usize::MAX;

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
                if mono.is_empty() {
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
                        max_samples =
                            (f64::from(rate) * max_duration_secs).min(usize::MAX as f64) as usize;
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
                if channels == 1 {
                    mono.extend(interleaved.iter().map(|v| finite(*v)));
                } else {
                    let inv = 1.0 / channels as f32;
                    mono.extend(
                        interleaved
                            .chunks_exact(channels)
                            .map(|f| f.iter().map(|v| finite(*v)).sum::<f32>() * inv),
                    );
                }
                if mono.len() > max_samples {
                    return Err(AudioError::TooLong {
                        limit_secs: max_duration_secs,
                    });
                }
            }
            Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => skipped_packets += 1,
            Err(SymError::ResetRequired) => break,
            Err(e) => {
                if mono.is_empty() {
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
    if mono.is_empty() {
        return Err(AudioError::NoAudio);
    }
    Ok(DecodedAudio {
        sample_rate,
        channels: channels.min(usize::from(u16::MAX)) as u16,
        mono,
        skipped_packets,
    })
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

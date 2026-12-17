//! Typed errors for the audio module. Nothing in `vc-core::audio` panics on bad input; every failure ends up here.

use std::io;

/// Why an audio input could not be read, decoded or analysed.
///
/// Callers (the scanner) record these per file; none of them is fatal to a scan.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    /// Reading the file or stream failed.
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    /// The input has zero bytes.
    #[error("input is empty")]
    Empty,
    /// The input is larger than the configured in-memory limit.
    #[error("input is too large: at least {size} bytes (limit {limit})")]
    TooLarge {
        /// Bytes seen so far (a lower bound when read from a stream).
        size: u64,
        /// Configured limit in bytes.
        limit: u64,
    },
    /// No supported container/codec recognised the data (includes e.g. Ogg Opus, which symphonia lacks).
    #[error("unsupported or unrecognised audio format: {0}")]
    Unsupported(String),
    /// The container was recognised but its data is malformed or truncated beyond use.
    #[error("corrupt audio: {0}")]
    Corrupt(String),
    /// The stream decoded without error but contained no audio frames.
    #[error("no decodable audio frames")]
    NoAudio,
    /// The decoded audio is longer than the configured limit.
    #[error("audio is too long: more than {limit_secs} s")]
    TooLong {
        /// Configured limit in seconds.
        limit_secs: f64,
    },
    /// The file's sample rate cannot be converted to the analysis rate: below 1 kHz, or so odd that the nearest
    /// usable ratio is off by more than 1000 ppm (see `audio::resample`).
    #[error("unsupported sample rate {rate} Hz: {reason}")]
    UnsupportedSampleRate {
        /// The rejected rate.
        rate: u32,
        /// Why it is rejected.
        reason: String,
    },
    /// A caller-supplied configuration value is unusable.
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
}

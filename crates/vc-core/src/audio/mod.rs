//! Audio: decode any supported input (loose file or zip-entry stream), downmix to mono, resample to 48 kHz, cut into
//! embedding windows, read tags, and compute the size + CRC32 identity used for dedupe (PLAN sections 2 and 4).
//!
//! Entry points:
//! * [`analyze_file`] - loose file on disk (never writes to it).
//! * [`analyze_reader`] - any `Read` (zip entries are deflate streams, not seekable): buffered then decoded.
//! * [`load_file`] / [`load_reader`] + [`analyze_loaded`] - when the caller wants the identity (size + CRC32) first,
//!   e.g. to skip an already-embedded duplicate before spending decode time.
//! * [`should_index`] and friends - the shared junk filter (`__MACOSX/`, `._*`, `.DS_Store`, non-audio).
//!
//! The resampler lives behind [`resample`]/[`Resampler`] in `resample.rs` (the single swap point); since VC-04 it is
//! the golden reference's `resample_poly` (Kaiser beta 5), see its docs.

mod decode;
mod error;
mod junk;
mod mp4;
mod resample;
mod source;
mod tags;
mod wav;
mod window;

use std::io::Read;
use std::path::Path;

pub use decode::{DecodedAudio, DecodedPcm, MAX_DECODED_SAMPLES, decode_bytes, decode_pcm_bytes};
pub use error::AudioError;
pub use junk::{
    SUPPORTED_EXTENSIONS, extension_of, has_supported_extension, is_junk_path,
    is_supported_extension, should_index, should_index_path,
};
pub use resample::{
    MAX_RATIO_ERROR_PPM, MAX_RATIO_FACTOR, MIN_SAMPLE_RATE, ResamplePath, Resampler, resample,
};
pub use source::{
    DEFAULT_MAX_INPUT_BYTES, LoadedSource, crc32_of, load_file, load_reader, load_reader_with_hint,
};
pub use tags::{Tags, read_tags};
pub use wav::{wav_header_len, write_wav_pcm16};
pub use window::{WindowConfig, WindowSpec, plan_windows};

/// Version of what the decoders accept. Bump it whenever a decoder or format is added, fixed or removed (or the
/// window/feature step changes what counts as undecodable): the store then forgets its remembered decode failures
/// (see `Store::sync_decoder_version`), so content that used to fail is tried again.
pub const DECODER_VERSION: u32 = 1;

/// The sample rate every window is delivered at.
pub const TARGET_SAMPLE_RATE: u32 = 48_000;

/// Default ceiling on decoded duration (memory guard): one hour.
pub const DEFAULT_MAX_DURATION_SECS: f64 = 3600.0;

/// Options for analysis.
#[derive(Debug, Clone)]
pub struct AudioOptions {
    /// Windowing parameters.
    pub windows: WindowConfig,
    /// Largest input accepted, in bytes.
    pub max_input_bytes: u64,
    /// Longest audio accepted, in seconds.
    pub max_duration_secs: f64,
}

impl Default for AudioOptions {
    fn default() -> Self {
        Self {
            windows: WindowConfig::default(),
            max_input_bytes: DEFAULT_MAX_INPUT_BYTES,
            max_duration_secs: DEFAULT_MAX_DURATION_SECS,
        }
    }
}

/// Facts about the source audio.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioInfo {
    /// Duration in seconds, from the decoded frame count at the native rate.
    pub duration_secs: f64,
    /// Native sample rate in Hz.
    pub sample_rate: u32,
    /// Native channel count.
    pub channels: u16,
    /// Input size in bytes (dedupe key part 1).
    pub size: u64,
    /// CRC32 of the input bytes (dedupe key part 2; equals the zip central-directory CRC for zip entries).
    pub crc32: u32,
    /// Packets skipped because they were corrupt (0 for a clean file).
    pub skipped_packets: u32,
}

/// One 48 kHz mono window ready for feature extraction.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioWindow {
    /// Start of the window within the track, seconds.
    pub start_sec: f64,
    /// Mono samples at [`TARGET_SAMPLE_RATE`]. A clip of up to 15 s is one window of its own length (any length up to
    /// 15 s); every window of a longer track is exactly 10 s. Fitting to the model input is the preprocessor's job.
    pub samples: Vec<f32>,
}

/// Everything the scanner needs from one audio input.
#[derive(Debug, Clone)]
pub struct AnalyzedAudio {
    /// Source facts and identity.
    pub info: AudioInfo,
    /// Tag metadata (empty if none).
    pub tags: Tags,
    /// Embedding windows.
    pub windows: Vec<AudioWindow>,
}

/// Analyses a loose file. `ext_hint` is taken from the path.
pub fn analyze_file(path: &Path, opts: &AudioOptions) -> Result<AnalyzedAudio, AudioError> {
    let loaded = load_file(path, opts.max_input_bytes)?;
    let ext = path.extension().and_then(|e| e.to_str());
    analyze_loaded(&loaded, ext, opts)
}

/// Analyses a stream (e.g. a zip entry). `ext_hint` is the entry name's extension, if known.
pub fn analyze_reader<R: Read>(
    reader: R,
    ext_hint: Option<&str>,
    opts: &AudioOptions,
) -> Result<AnalyzedAudio, AudioError> {
    let loaded = load_reader(reader, opts.max_input_bytes)?;
    analyze_loaded(&loaded, ext_hint, opts)
}

/// Decodes, resamples, windows and tags an already loaded input.
pub fn analyze_loaded(
    loaded: &LoadedSource,
    ext_hint: Option<&str>,
    opts: &AudioOptions,
) -> Result<AnalyzedAudio, AudioError> {
    let decoded = decode_bytes(&loaded.bytes, ext_hint, opts.max_duration_secs)?;
    let resampler = Resampler::new(decoded.sample_rate, TARGET_SAMPLE_RATE)?;
    let total_48k = resampler.output_len(decoded.mono.len());
    let specs = plan_windows(total_48k, &opts.windows)?;
    if specs.is_empty() {
        return Err(AudioError::NoAudio);
    }
    let windows = specs
        .iter()
        .map(|s| {
            let mut samples = Vec::new();
            resampler.process_range(&decoded.mono, s.start_sample, s.len, &mut samples);
            AudioWindow {
                start_sec: s.start_sec(),
                samples,
            }
        })
        .collect();
    Ok(AnalyzedAudio {
        info: AudioInfo {
            duration_secs: decoded.duration_secs(),
            sample_rate: decoded.sample_rate,
            channels: decoded.channels,
            size: loaded.size(),
            crc32: loaded.crc32,
            skipped_packets: decoded.skipped_packets,
        },
        tags: read_tags(&loaded.bytes),
        windows,
    })
}

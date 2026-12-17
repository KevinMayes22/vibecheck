//! Writing decoded audio as a 16-bit PCM WAV, so the player (WebView2 cannot play AIFF) can read files it does not
//! understand. Only used for playback copies: the original file is what drag-out and "Extract to..." hand over.

use std::io::Write;

use super::decode::DecodedPcm;
use super::error::AudioError;

/// Largest data chunk a RIFF/WAVE file can hold (sizes are `u32`, and the RIFF header adds 36 bytes).
const MAX_DATA_BYTES: u64 = u32::MAX as u64 - 64;

/// Size of the header [`write_wav_pcm16`] writes before the samples.
pub fn wav_header_len(channels: u16) -> usize {
    if channels > 2 { 68 } else { 44 }
}

/// Writes `pcm` to `out` as a 16-bit PCM WAV at its own sample rate and channel count (round to nearest, clamped).
/// More than two channels use the `WAVE_FORMAT_EXTENSIBLE` header (no speaker mask). Fails with
/// [`AudioError::TooLarge`] if the data would not fit a WAV file.
pub fn write_wav_pcm16<W: Write>(out: &mut W, pcm: &DecodedPcm) -> Result<(), AudioError> {
    let channels = pcm.channels.max(1);
    let data_bytes = pcm.interleaved.len() as u64 * 2;
    if data_bytes > MAX_DATA_BYTES {
        return Err(AudioError::TooLarge {
            size: data_bytes,
            limit: MAX_DATA_BYTES,
        });
    }
    let data_len = data_bytes as u32;
    let block_align = channels * 2;
    let header = wav_header_len(channels) as u32;
    let mut head = Vec::with_capacity(header as usize);
    head.extend_from_slice(b"RIFF");
    head.extend_from_slice(&(header - 8 + data_len).to_le_bytes());
    head.extend_from_slice(b"WAVEfmt ");
    if channels > 2 {
        head.extend_from_slice(&40u32.to_le_bytes());
        head.extend_from_slice(&0xFFFEu16.to_le_bytes());
    } else {
        head.extend_from_slice(&16u32.to_le_bytes());
        head.extend_from_slice(&1u16.to_le_bytes());
    }
    head.extend_from_slice(&channels.to_le_bytes());
    head.extend_from_slice(&pcm.sample_rate.to_le_bytes());
    head.extend_from_slice(&(pcm.sample_rate * u32::from(block_align)).to_le_bytes());
    head.extend_from_slice(&block_align.to_le_bytes());
    head.extend_from_slice(&16u16.to_le_bytes());
    if channels > 2 {
        head.extend_from_slice(&22u16.to_le_bytes()); // cbSize
        head.extend_from_slice(&16u16.to_le_bytes()); // valid bits
        head.extend_from_slice(&0u32.to_le_bytes()); // channel mask: unspecified
        // KSDATAFORMAT_SUBTYPE_PCM
        head.extend_from_slice(&[
            0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38,
            0x9B, 0x71,
        ]);
    }
    head.extend_from_slice(b"data");
    head.extend_from_slice(&data_len.to_le_bytes());
    out.write_all(&head)?;

    let mut chunk = Vec::with_capacity(64 * 1024);
    for block in pcm.interleaved.chunks(32 * 1024) {
        chunk.clear();
        chunk.extend(block.iter().flat_map(|&v| to_i16(v).to_le_bytes()));
        out.write_all(&chunk)?;
    }
    Ok(())
}

fn to_i16(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm(channels: u16, rate: u32, samples: Vec<f32>) -> DecodedPcm {
        DecodedPcm {
            sample_rate: rate,
            channels,
            interleaved: samples,
            skipped_packets: 0,
        }
    }

    #[test]
    fn stereo_header_and_samples() {
        let mut out = Vec::new();
        write_wav_pcm16(
            &mut out,
            &pcm(2, 44_100, vec![0.0, 1.0, -1.0, 0.5, 2.0, -2.0]),
        )
        .unwrap();
        assert_eq!(out.len(), 44 + 12);
        assert_eq!(&out[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(out[4..8].try_into().unwrap()), 36 + 12);
        assert_eq!(&out[8..16], b"WAVEfmt ");
        assert_eq!(u16::from_le_bytes(out[20..22].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(out[22..24].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(out[24..28].try_into().unwrap()), 44_100);
        assert_eq!(
            u32::from_le_bytes(out[28..32].try_into().unwrap()),
            44_100 * 4
        );
        assert_eq!(u16::from_le_bytes(out[32..34].try_into().unwrap()), 4);
        assert_eq!(&out[36..40], b"data");
        assert_eq!(u32::from_le_bytes(out[40..44].try_into().unwrap()), 12);
        let samples: Vec<i16> = out[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        // Out-of-range values are clamped, not wrapped.
        assert_eq!(samples, vec![0, 32767, -32767, 16384, 32767, -32767]);
    }

    #[test]
    fn more_than_two_channels_use_the_extensible_header() {
        let mut out = Vec::new();
        write_wav_pcm16(&mut out, &pcm(6, 48_000, vec![0.25; 12])).unwrap();
        assert_eq!(out.len(), wav_header_len(6) + 24);
        assert_eq!(u16::from_le_bytes(out[20..22].try_into().unwrap()), 0xFFFE);
        assert_eq!(u16::from_le_bytes(out[22..24].try_into().unwrap()), 6);
        assert_eq!(&out[wav_header_len(6) - 8..wav_header_len(6) - 4], b"data");
    }
}

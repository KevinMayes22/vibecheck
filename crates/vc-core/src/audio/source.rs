//! Loading a whole input into memory while computing its size and CRC32 in a single pass.
//!
//! Zip entries are deflate streams (not seekable) and symphonia needs random access for most containers, so every
//! input is buffered. Library WAVs are up to ~35 MB; the default limit is far above that. Reading the bytes once also
//! gives the CRC32 for free (it is the dedupe key together with the size: PLAN section 4).

use std::fs::File;
use std::io::Read;
use std::path::Path;

use super::error::AudioError;

/// Default in-memory limit for one input: 1 GiB.
pub const DEFAULT_MAX_INPUT_BYTES: u64 = 1 << 30;

const CHUNK: usize = 1 << 20;

/// An input fully read into memory, with its identity (`size` + `crc32`).
#[derive(Debug, Clone)]
pub struct LoadedSource {
    /// The raw bytes.
    pub bytes: Vec<u8>,
    /// CRC32 (IEEE, same polynomial as zip) of `bytes`.
    pub crc32: u32,
}

impl LoadedSource {
    /// Size in bytes.
    pub fn size(&self) -> u64 {
        self.bytes.len() as u64
    }
}

/// Reads a file fully, hashing as it goes. Never writes to the path.
pub fn load_file(path: &Path, max_bytes: u64) -> Result<LoadedSource, AudioError> {
    let file = File::open(path)?;
    if let Ok(meta) = file.metadata()
        && meta.len() > max_bytes
    {
        return Err(AudioError::TooLarge {
            size: meta.len(),
            limit: max_bytes,
        });
    }
    let hint = file.metadata().map_or(0, |m| m.len());
    load_reader_with_hint(file, max_bytes, hint)
}

/// Reads any (possibly non-seekable) stream fully, hashing as it goes.
pub fn load_reader<R: Read>(reader: R, max_bytes: u64) -> Result<LoadedSource, AudioError> {
    load_reader_with_hint(reader, max_bytes, 0)
}

/// Like [`load_reader`], with the expected size in bytes (e.g. a zip entry's uncompressed size) used to reserve the
/// buffer up front. The hint is never trusted beyond `max_bytes`; a wrong hint only costs capacity.
pub fn load_reader_with_hint<R: Read>(
    mut reader: R,
    max_bytes: u64,
    size_hint: u64,
) -> Result<LoadedSource, AudioError> {
    let mut hasher = crc32fast::Hasher::new();
    let mut bytes: Vec<u8> =
        Vec::with_capacity(usize::try_from(size_hint.min(max_bytes).min(1 << 28)).unwrap_or(0));
    let mut chunk = vec![0u8; CHUNK];
    loop {
        let n = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        let total = bytes.len() as u64 + n as u64;
        if total > max_bytes {
            return Err(AudioError::TooLarge {
                size: total,
                limit: max_bytes,
            });
        }
        hasher.update(&chunk[..n]);
        bytes.extend_from_slice(&chunk[..n]);
    }
    if bytes.is_empty() {
        return Err(AudioError::Empty);
    }
    Ok(LoadedSource {
        bytes,
        crc32: hasher.finalize(),
    })
}

/// CRC32 of an in-memory buffer (convenience for callers that already hold the bytes).
pub fn crc32_of(bytes: &[u8]) -> u32 {
    crc32fast::hash(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn crc_matches_known_vector() {
        // CRC-32/ISO-HDLC check value.
        assert_eq!(crc32_of(b"123456789"), 0xCBF4_3926);
        let s = load_reader(Cursor::new(b"123456789".to_vec()), 1024).unwrap();
        assert_eq!(s.crc32, 0xCBF4_3926);
        assert_eq!(s.size(), 9);
    }

    #[test]
    fn empty_and_oversize_are_errors() {
        assert!(matches!(
            load_reader(Cursor::new(Vec::new()), 10),
            Err(AudioError::Empty)
        ));
        assert!(matches!(
            load_reader(Cursor::new(vec![0u8; 100]), 10),
            Err(AudioError::TooLarge { limit: 10, .. })
        ));
    }

    #[test]
    fn missing_file_is_io_error() {
        let r = load_file(Path::new("definitely/not/here.wav"), 10);
        assert!(matches!(r, Err(AudioError::Io(_))));
    }

    #[test]
    fn size_hints_never_change_the_result() {
        let data = vec![7u8; 5000];
        for hint in [0, 10, 5000, 1 << 40, u64::MAX] {
            let s = load_reader_with_hint(Cursor::new(data.clone()), 1 << 20, hint).unwrap();
            assert_eq!(s.bytes, data, "hint {hint}");
            assert_eq!(s.crc32, crc32_of(&data));
        }
        // The limit still applies whatever the hint says.
        assert!(matches!(
            load_reader_with_hint(Cursor::new(data), 100, 5000),
            Err(AudioError::TooLarge { .. })
        ));
    }

    #[test]
    fn multi_chunk_streams_hash_correctly() {
        let data: Vec<u8> = (0..(CHUNK * 2 + 123)).map(|i| (i % 251) as u8).collect();
        let s = load_reader(Cursor::new(data.clone()), u64::MAX).unwrap();
        assert_eq!(s.crc32, crc32_of(&data));
        assert_eq!(s.bytes, data);
    }
}

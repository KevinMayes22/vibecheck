//! Gapless trim information for ISO-MP4 (`.m4a`) audio.
//!
//! symphonia 0.6 parses the `elst` edit list but neither applies it nor reports a delay/padding for isomp4, so AAC
//! priming samples (and the padding of the last packet) would stay in the decoded audio and shift every window by
//! ~23 ms. This module reads the same information straight from the box structure of the in-memory file:
//!
//! 1. `moov/trak[mdia/hdlr = soun]/edts/elst` with the `mdhd` (media) and `mvhd` (movie) timescales: skip the first
//!    `media_time` frames, keep `segment_duration` (movie timescale) worth of frames.
//! 2. Fallback: the iTunes `iTunSMPB` tag (`moov/udta/meta/ilst/----`): priming, padding and original length.
//!
//! Everything is bounds-checked and returns `None` on any malformed box; the caller then decodes untrimmed.

/// Frames to drop from the start and the number of frames to keep afterwards, in units of the track's media timescale
/// (`media_time`/`mdhd` for the edit list, native sample frames for `iTunSMPB`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mp4Trim {
    /// Leading frames to discard.
    pub skip: u64,
    /// Frames to keep after the skip, if known.
    pub keep: Option<u64>,
    /// Timescale `skip` is expressed in (`mdhd` timescale); 0 means already native sample frames (`iTunSMPB`).
    pub skip_scale: u32,
    /// Timescale `keep` is expressed in (`mvhd` timescale for an edit list); 0 means native sample frames.
    pub keep_scale: u32,
}

impl Mp4Trim {
    /// Converts to native-rate frames: `(skip, keep)`.
    pub fn at_rate(&self, rate: u32) -> (usize, Option<usize>) {
        let conv = |v: u64, scale: u32| -> usize {
            let r = if scale == 0 {
                u128::from(v)
            } else {
                u128::from(v) * u128::from(rate) / u128::from(scale)
            };
            usize::try_from(r).unwrap_or(usize::MAX)
        };
        (
            conv(self.skip, self.skip_scale),
            self.keep.map(|k| conv(k, self.keep_scale)),
        )
    }
}

/// `true` if the buffer starts like an ISO base media file (`ftyp` box).
pub fn is_mp4(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[4..8] == b"ftyp"
}

/// Reads the trim for the first audio track, if the file is an MP4 that carries one.
pub fn read_trim(bytes: &[u8]) -> Option<Mp4Trim> {
    if !is_mp4(bytes) {
        return None;
    }
    let moov = boxes(bytes).find(|b| &b.kind == b"moov")?.payload;
    from_edit_list(moov).or_else(|| from_itunsmpb(moov))
}

struct BoxRef<'a> {
    kind: [u8; 4],
    payload: &'a [u8],
}

/// Iterates the sibling boxes in `data`; stops at the first malformed header.
fn boxes(data: &[u8]) -> impl Iterator<Item = BoxRef<'_>> {
    let mut pos = 0usize;
    std::iter::from_fn(move || {
        let rest = data.get(pos..)?;
        let size32 = u32::from_be_bytes(rest.get(0..4)?.try_into().ok()?);
        let kind: [u8; 4] = rest.get(4..8)?.try_into().ok()?;
        let (header, size) = match size32 {
            0 => (8usize, rest.len() as u64),
            1 => (
                16usize,
                u64::from_be_bytes(rest.get(8..16)?.try_into().ok()?),
            ),
            n => (8usize, u64::from(n)),
        };
        let size = usize::try_from(size).ok()?;
        if size < header || size > rest.len() {
            return None;
        }
        pos += size;
        Some(BoxRef {
            kind,
            payload: &rest[header..size],
        })
    })
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).find(|b| &b.kind == kind).map(|b| b.payload)
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        d.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn be64(d: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(
        d.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

/// Timescale of an `mdhd` / `mvhd` payload (same layout up to the timescale).
fn header_timescale(payload: &[u8]) -> Option<u32> {
    let at = match *payload.first()? {
        0 => 12, // version/flags, creation, modification
        1 => 20,
        _ => return None,
    };
    be32(payload, at).filter(|&t| t > 0)
}

fn from_edit_list(moov: &[u8]) -> Option<Mp4Trim> {
    let movie_scale = header_timescale(child(moov, b"mvhd")?)?;
    let trak = boxes(moov)
        .filter(|b| &b.kind == b"trak")
        .map(|b| b.payload)
        .find(|trak| is_sound_track(trak))?;
    let mdia = child(trak, b"mdia")?;
    let media_scale = header_timescale(child(mdia, b"mdhd")?)?;
    let elst = child(child(trak, b"edts")?, b"elst")?;

    let version = *elst.first()?;
    let count = be32(elst, 4)? as usize;
    let entry_len = match version {
        0 => 12,
        1 => 20,
        _ => return None,
    };
    // (segment_duration, media_time) of the non-empty edits; empty edits (media_time = -1) are a start delay.
    let mut edits = Vec::new();
    for i in 0..count.min(64) {
        let at = 8 + i * entry_len;
        let (dur, time) = if version == 0 {
            (
                u64::from(be32(elst, at)?),
                i64::from(be32(elst, at + 4)? as i32),
            )
        } else {
            (be64(elst, at)?, be64(elst, at + 8)? as i64)
        };
        if time >= 0 {
            edits.push((dur, time as u64));
        }
    }
    // Only the common single-edit layout is applied; anything fancier is left untouched.
    let &[(dur, time)] = edits.as_slice() else {
        return None;
    };
    Some(Mp4Trim {
        skip: time,
        keep: (dur > 0).then_some(dur),
        skip_scale: media_scale,
        keep_scale: movie_scale,
    })
}

fn is_sound_track(trak: &[u8]) -> bool {
    child(trak, b"mdia")
        .and_then(|mdia| child(mdia, b"hdlr"))
        // version/flags (4), pre_defined (4), handler_type (4)
        .and_then(|h| h.get(8..12))
        .is_some_and(|t| t == b"soun")
}

/// iTunes gapless info: `" 00000000 <delay> <padding> <original length> ..."`, all hex.
fn from_itunsmpb(moov: &[u8]) -> Option<Mp4Trim> {
    let udta = child(moov, b"udta")?;
    let meta = child(udta, b"meta")?;
    // `meta` is a full box (4 version/flags bytes) in ISO files but a plain container in some QuickTime files.
    let meta = if meta.get(4..8) == Some(b"hdlr") {
        meta
    } else {
        meta.get(4..)?
    };
    let ilst = child(meta, b"ilst")?;
    for item in boxes(ilst).filter(|b| &b.kind == b"----") {
        let name = child(item.payload, b"name")?;
        // name: version/flags (4) then the text.
        if name.get(4..)? != b"iTunSMPB" {
            continue;
        }
        let data = child(item.payload, b"data")?;
        // data: type (4), locale (4), text.
        let text = std::str::from_utf8(data.get(8..)?).ok()?;
        let mut fields = text.split_whitespace();
        let _zero = fields.next()?;
        let delay = u64::from_str_radix(fields.next()?, 16).ok()?;
        let _padding = fields.next()?;
        let length = u64::from_str_radix(fields.next()?, 16).ok()?;
        return Some(Mp4Trim {
            skip: delay,
            keep: (length > 0).then_some(length),
            skip_scale: 0,
            keep_scale: 0,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(payload);
        v
    }

    fn header(scale: u32, version: u8) -> Vec<u8> {
        let mut p = vec![version, 0, 0, 0];
        p.extend(std::iter::repeat_n(
            0u8,
            8 * if version == 1 { 2 } else { 1 },
        ));
        p.extend_from_slice(&scale.to_be_bytes());
        p.extend_from_slice(&[0u8; 12]);
        p
    }

    fn elst_v0(entries: &[(u32, i32)]) -> Vec<u8> {
        let mut p = vec![0, 0, 0, 0];
        p.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        for (d, t) in entries {
            p.extend_from_slice(&d.to_be_bytes());
            p.extend_from_slice(&t.to_be_bytes());
            p.extend_from_slice(&[0, 1, 0, 0]);
        }
        bx(b"elst", &p)
    }

    fn file(elst: &[u8], extra_moov: &[u8]) -> Vec<u8> {
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(b"soun");
        let mdia = [bx(b"mdhd", &header(44_100, 0)), bx(b"hdlr", &hdlr)].concat();
        let trak = [bx(b"mdia", &mdia), bx(b"edts", elst)].concat();
        let moov = [
            bx(b"mvhd", &header(1000, 0)),
            bx(b"trak", &trak),
            extra_moov.to_vec(),
        ]
        .concat();
        [bx(b"ftyp", b"M4A \0\0\0\0"), bx(b"moov", &moov)].concat()
    }

    #[test]
    fn edit_list_is_read_and_converted() {
        // Skip 1105 frames at 44.1 kHz; keep 2000 ms of movie time.
        let f = file(&elst_v0(&[(2000, 1105)]), &[]);
        let t = read_trim(&f).unwrap();
        assert_eq!((t.skip, t.keep), (1105, Some(2000)));
        assert_eq!(t.at_rate(44_100), (1105, Some(88_200)));
    }

    #[test]
    fn unsupported_edit_layouts_are_left_alone() {
        assert!(read_trim(&file(&elst_v0(&[]), &[])).is_none());
        assert!(read_trim(&file(&elst_v0(&[(10, 0), (10, 5)]), &[])).is_none());
        // A leading empty edit does not count as an edit with media.
        assert!(read_trim(&file(&elst_v0(&[(10, -1), (2000, 1105)]), &[])).is_some());
    }

    #[test]
    fn itunsmpb_is_the_fallback() {
        let text = b" 00000000 00000840 000001B0 00000000000A6B00 00000000";
        let mut data = vec![0, 0, 0, 1, 0, 0, 0, 0];
        data.extend_from_slice(text);
        let mut name = vec![0u8; 4];
        name.extend_from_slice(b"iTunSMPB");
        let item = bx(b"----", &[bx(b"name", &name), bx(b"data", &data)].concat());
        let meta = [vec![0u8; 4], bx(b"ilst", &item)].concat();
        let udta = bx(b"udta", &bx(b"meta", &meta));
        // An empty (zero-length-media) edit list is not usable, so the tag is used.
        let f = file(&elst_v0(&[]), &udta);
        let t = read_trim(&f).unwrap();
        assert_eq!(t.at_rate(44_100), (0x840, Some(0xA6B00)));
    }

    #[test]
    fn malformed_input_never_panics() {
        let f = file(&elst_v0(&[(2000, 1105)]), &[]);
        for cut in 0..f.len() {
            let _ = read_trim(&f[..cut]);
        }
        for i in 0..f.len() {
            for bit in 0..8 {
                let mut m = f.clone();
                m[i] ^= 1 << bit;
                let _ = read_trim(&m);
            }
        }
        assert!(read_trim(&[]).is_none());
        assert!(read_trim(b"\0\0\0\x10ftypM4A \0\0\0\0\xff\xff\xff\xff").is_none());
    }
}

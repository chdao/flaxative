//! The shape of a WebP file, read before any decoder runs (cosmetics re-check, finding 1).
//!
//! A WebP declares its size in several places: the VP8X canvas, each ANMF frame, and each
//! bitstream (a VP8 key frame header, a VP8L header). The decoder, image-webp 0.2.4 vendored
//! under `third_party/image-webp`, is patched to allocate only within a budget derived from the
//! canvas and to refuse a bitstream whose size is not its frame's before allocating anything
//! (its `PATCHES.md`); this walk is the second layer. [`checked`] walks the RIFF chunks with
//! bounds-checked reads, refuses a file whose sizes disagree, and returns the bytes it walked:
//! the caller decodes only those, so the walk and the decoder see the same chunks.
//!
//! The walk follows the patched decoder's rules, so the two agree by construction about which
//! chunks and frames exist:
//! - a VP8X file's chunks are read within the RIFF size (which must fit in the file); bytes
//!   after the RIFF end are not part of the file and are not handed to the decoder; each chunk
//!   is followed by its pad byte to an even size; fewer than 8 bytes left end the walk;
//! - a chunk that runs past the RIFF end is refused if it is an image chunk (VP8X, VP8, VP8L,
//!   ALPH, ANIM, ANMF); a metadata or unknown one ends the walk (a last EXIF or XMP chunk whose
//!   size overruns, which the decoder keeps up to the RIFF end);
//! - a simple file (its first chunk VP8 or VP8L) is its first chunk, whatever the RIFF size
//!   says (the decoder ignores it, and some streaming writers leave it wrong); that chunk must
//!   fit in the file;
//! - each ANMF chunk is a frame (the decoder reads frames where this walk finds them).
//!
//! What [`checked`] requires of the chunks:
//! - a VP8 chunk is a key frame with the `9d 01 2a` start code, its first partition fits in the
//!   chunk, and its size is the frame's (an ANMF's), or the canvas's for a still;
//! - a VP8L chunk has the `0x2f` signature and version 0, and its size is the frame's, or the
//!   canvas's for a still;
//! - an ANMF frame lies within the canvas, and holds a bitstream (ALPH then VP8, VP8, or VP8L)
//!   first, as the decoder reads it; a sub-chunk after the bitstream that runs past the ANMF
//!   ends the frame's walk (the decoder never reads it).
//!
//! These are the format's own rules (RFC 9649); `tests/webp_shapes.rs` checks the files of
//! libwebp, ffmpeg and the `image` crate against them. A writer that breaks them (sizes that
//! disagree, a chunk that overruns its parent) is refused.

use std::fmt;

/// Why [`check`] refused a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Malformed {
    /// Not `RIFF`, size, `WEBP`, or the RIFF size runs past the end of the file.
    Riff,
    /// A chunk runs past the end of its parent.
    ChunkBounds,
    /// The first chunk is not VP8, VP8L or VP8X.
    FirstChunk,
    /// A VP8X header too short.
    Extended,
    /// A VP8 chunk that is not a key frame, lacks its start code or whose first partition runs
    /// past it.
    Vp8Header,
    /// A VP8L chunk without its signature or of another version.
    Vp8lHeader,
    /// A bitstream whose own size is not its frame's or the canvas's.
    SizeMismatch {
        declared: (u32, u32),
        expected: (u32, u32),
    },
    /// An ANMF frame too short, outside the canvas, or without a bitstream first.
    Frame,
}

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Riff => f.write_str("not a RIFF WebP, or its size runs past the file"),
            Self::ChunkBounds => f.write_str("a chunk runs past its parent"),
            Self::FirstChunk => f.write_str("the first chunk is not VP8, VP8L or VP8X"),
            Self::Extended => f.write_str("the VP8X header is too short"),
            Self::Vp8Header => f.write_str("a VP8 chunk is not a whole key frame header"),
            Self::Vp8lHeader => f.write_str("a VP8L chunk has a bad header"),
            Self::SizeMismatch { declared, expected } => write!(
                f,
                "a bitstream declares {} x {} in a {} x {} frame",
                declared.0, declared.1, expected.0, expected.1
            ),
            Self::Frame => f.write_str("an animation frame is malformed or outside the canvas"),
        }
    }
}

/// Whether `bytes` start like a WebP file (what [`check`] applies to).
#[must_use]
pub fn is_webp(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP"
}

/// A WebP file once every size in it agrees: its canvas and the bytes the walk read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checked<'a> {
    /// The canvas (width, height); the caller bounds it.
    pub canvas: (u32, u32),
    /// The file as walked: up to the RIFF end for a VP8X file, the first chunk for a simple
    /// one. Decode these bytes, not the whole body.
    pub body: &'a [u8],
}

/// The canvas of the WebP `bytes` (width, height) once every size in it agrees (see the
/// module's documentation); the caller bounds the canvas. Reads only: allocates nothing.
///
/// # Errors
///
/// What disagrees, as a [`Malformed`].
#[cfg(test)]
pub fn check(bytes: &[u8]) -> Result<(u32, u32), Malformed> {
    checked(bytes).map(|checked| checked.canvas)
}

/// The WebP `bytes` once every size in them agrees, and the part of them to decode (see the
/// module's documentation). Reads only: allocates nothing.
///
/// # Errors
///
/// What disagrees, as a [`Malformed`].
pub fn checked(bytes: &[u8]) -> Result<Checked<'_>, Malformed> {
    if !is_webp(bytes) {
        return Err(Malformed::Riff);
    }
    let riff_size =
        usize::try_from(le32(bytes, 4).ok_or(Malformed::Riff)?).map_err(|_| Malformed::Riff)?;
    if matches!(bytes.get(12..16), Some(b"VP8 " | b"VP8L")) {
        // A simple file: its one chunk, whatever the RIFF size says.
        let first = Chunks::new(bytes, 12)
            .next()
            .ok_or(Malformed::FirstChunk)??;
        if !first.whole {
            return Err(Malformed::ChunkBounds);
        }
        let canvas = if &first.tag == b"VP8 " {
            vp8_size(first.payload)?
        } else {
            vp8l_size(first.payload)?
        };
        return Ok(Checked {
            canvas,
            body: &bytes[..20 + first.payload.len()],
        });
    }
    // The RIFF size counts from `WEBP`; bytes after it are not part of the file.
    let riff_end = riff_size.checked_add(8).ok_or(Malformed::Riff)?;
    if riff_size < 4 || riff_end > bytes.len() {
        return Err(Malformed::Riff);
    }
    let body = &bytes[..riff_end];
    let mut chunks = Chunks::new(body, 12);
    let first = chunks.next().ok_or(Malformed::FirstChunk)??;
    if &first.tag != b"VP8X" {
        return Err(Malformed::FirstChunk);
    }
    let header = first.payload;
    if !first.whole {
        return Err(Malformed::ChunkBounds);
    }
    if header.len() < 10 {
        return Err(Malformed::Extended);
    }
    let canvas = (le24(header, 4) + 1, le24(header, 7) + 1);
    for chunk in chunks {
        let chunk = chunk?;
        if !chunk.whole {
            // Past the RIFF end: an image chunk is refused (as the decoder refuses it), the
            // rest ends the walk.
            if is_image_tag(&chunk.tag) {
                return Err(Malformed::ChunkBounds);
            }
            break;
        }
        match &chunk.tag {
            b"VP8 " => expect(vp8_size(chunk.payload)?, canvas)?,
            b"VP8L" => expect(vp8l_size(chunk.payload)?, canvas)?,
            b"ANMF" => frame(chunk.payload, canvas)?,
            _ => {}
        }
    }
    Ok(Checked { canvas, body })
}

/// The tags of the chunks that hold or place image data.
fn is_image_tag(tag: &[u8; 4]) -> bool {
    matches!(
        tag,
        b"VP8X" | b"VP8 " | b"VP8L" | b"ALPH" | b"ANIM" | b"ANMF"
    )
}

/// An ANMF payload in a `canvas`: its rectangle within the canvas, then ALPH and VP8, VP8, or
/// VP8L of the frame's size; any later VP8 or VP8L of that size too. A sub-chunk after the
/// bitstream that runs past the ANMF ends the walk (the decoder never reads it).
fn frame(payload: &[u8], canvas: (u32, u32)) -> Result<(), Malformed> {
    if payload.len() < 16 {
        return Err(Malformed::Frame);
    }
    let (x, y) = (le24(payload, 0) * 2, le24(payload, 3) * 2);
    let size = (le24(payload, 6) + 1, le24(payload, 9) + 1);
    // 24-bit fields: these sums fit in a u32.
    if x + size.0 > canvas.0 || y + size.1 > canvas.1 {
        return Err(Malformed::Frame);
    }
    // What the decoder decodes: the first sub-chunk, or the second after an ALPH.
    let mut chunks = Chunks::new(payload, 16);
    let first = chunks.next().transpose()?.ok_or(Malformed::Frame)?;
    if !first.whole {
        return Err(Malformed::ChunkBounds);
    }
    let bitstream = match &first.tag {
        b"VP8 " | b"VP8L" => first,
        b"ALPH" => {
            let second = chunks.next().transpose()?.ok_or(Malformed::Frame)?;
            if &second.tag != b"VP8 " {
                return Err(Malformed::Frame);
            }
            if !second.whole {
                return Err(Malformed::ChunkBounds);
            }
            second
        }
        _ => return Err(Malformed::Frame),
    };
    for chunk in std::iter::once(Ok(bitstream)).chain(chunks) {
        let chunk = chunk?;
        if !chunk.whole {
            break;
        }
        match &chunk.tag {
            b"VP8 " => expect(vp8_size(chunk.payload)?, size)?,
            b"VP8L" => expect(vp8l_size(chunk.payload)?, size)?,
            _ => {}
        }
    }
    Ok(())
}

fn expect(declared: (u32, u32), expected: (u32, u32)) -> Result<(), Malformed> {
    if declared == expected {
        Ok(())
    } else {
        Err(Malformed::SizeMismatch { declared, expected })
    }
}

/// The size a VP8 key frame header declares (RFC 6386 §9.1): a 3-byte frame tag (key frame
/// when bit 0 is clear; the first partition's size in bits 5 to 23), the start code, then two
/// 16-bit sizes whose top two bits are a scale the decoder ignores.
fn vp8_size(payload: &[u8]) -> Result<(u32, u32), Malformed> {
    if payload.len() < 10 {
        return Err(Malformed::Vp8Header);
    }
    let tag = le24(payload, 0);
    let first_partition = usize::try_from(tag >> 5).map_err(|_| Malformed::Vp8Header)?;
    if tag & 1 != 0 || payload[3..6] != [0x9d, 0x01, 0x2a] || first_partition > payload.len() - 10 {
        return Err(Malformed::Vp8Header);
    }
    let width = u32::from(u16::from_le_bytes([payload[6], payload[7]]) & 0x3FFF);
    let height = u32::from(u16::from_le_bytes([payload[8], payload[9]]) & 0x3FFF);
    if width == 0 || height == 0 {
        return Err(Malformed::Vp8Header);
    }
    Ok((width, height))
}

/// The size a VP8L header declares: the `0x2f` signature, then 14 bits of width - 1, 14 of
/// height - 1, one of alpha and three of version (0).
fn vp8l_size(payload: &[u8]) -> Result<(u32, u32), Malformed> {
    if payload.len() < 5 || payload[0] != 0x2f {
        return Err(Malformed::Vp8lHeader);
    }
    let header = le32(payload, 1).ok_or(Malformed::Vp8lHeader)?;
    if header >> 29 != 0 {
        return Err(Malformed::Vp8lHeader);
    }
    Ok(((header & 0x3FFF) + 1, ((header >> 14) & 0x3FFF) + 1))
}

/// One chunk: its tag and payload (without the pad byte).
struct Chunk<'a> {
    tag: [u8; 4],
    payload: &'a [u8],
    /// Whether the payload fits in its parent; when not, `payload` is the rest of the parent
    /// and the walk ends after it.
    whole: bool,
}

/// The chunks of `bytes` from `at`, each followed by its pad byte to an even size. Fewer than 8
/// bytes left over at the end (a missing pad byte, trailing zeros) end the walk; a chunk that
/// runs past the end is the last one, not `whole`. A size that does not fit in a `usize` is
/// [`Malformed::ChunkBounds`].
struct Chunks<'a> {
    bytes: &'a [u8],
    at: usize,
    done: bool,
}

impl<'a> Chunks<'a> {
    fn new(bytes: &'a [u8], at: usize) -> Self {
        Self {
            bytes,
            at,
            done: false,
        }
    }
}

impl<'a> Iterator for Chunks<'a> {
    type Item = Result<Chunk<'a>, Malformed>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done || self.at.checked_add(8)? > self.bytes.len() {
            return None;
        }
        let at = self.at;
        let tag: [u8; 4] = self.bytes[at..at + 4].try_into().ok()?;
        let size = le32(self.bytes, at + 4).and_then(|size| usize::try_from(size).ok());
        let Some(end) = size.and_then(|size| (at + 8).checked_add(size)) else {
            self.done = true;
            return Some(Err(Malformed::ChunkBounds));
        };
        if end > self.bytes.len() {
            self.done = true;
            return Some(Ok(Chunk {
                tag,
                payload: &self.bytes[at + 8..],
                whole: false,
            }));
        }
        // The pad byte to an even size; past the end, the walk ends.
        self.at = end + (end - at) % 2;
        Some(Ok(Chunk {
            tag,
            payload: &self.bytes[at + 8..end],
            whole: true,
        }))
    }
}

fn le24(bytes: &[u8], at: usize) -> u32 {
    u32::from(bytes[at]) | u32::from(bytes[at + 1]) << 8 | u32::from(bytes[at + 2]) << 16
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(tag);
        out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        out.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            out.push(0);
        }
    }

    fn u24(value: u32) -> [u8; 3] {
        let [a, b, c, _] = value.to_le_bytes();
        [a, b, c]
    }

    fn riff(chunks: &[u8]) -> Vec<u8> {
        let mut file = b"RIFF".to_vec();
        file.extend_from_slice(&u32::try_from(chunks.len() + 4).unwrap().to_le_bytes());
        file.extend_from_slice(b"WEBP");
        file.extend_from_slice(chunks);
        file
    }

    fn vp8(width: u16, height: u16, partition: u32, room: usize) -> Vec<u8> {
        let mut payload = u24((partition << 5) | 0x10).to_vec();
        payload.extend_from_slice(&[0x9d, 0x01, 0x2a]);
        payload.extend_from_slice(&width.to_le_bytes());
        payload.extend_from_slice(&height.to_le_bytes());
        payload.resize(10 + room, 0);
        payload
    }

    fn vp8l(width: u32, height: u32) -> Vec<u8> {
        let mut payload = vec![0x2f];
        payload.extend_from_slice(&((width - 1) | ((height - 1) << 14)).to_le_bytes());
        payload.extend_from_slice(&[0; 8]);
        payload
    }

    fn extended(width: u32, height: u32, rest: &[u8]) -> Vec<u8> {
        let mut chunks = Vec::new();
        let mut vp8x = vec![0x02, 0, 0, 0];
        vp8x.extend_from_slice(&u24(width - 1));
        vp8x.extend_from_slice(&u24(height - 1));
        chunk(&mut chunks, b"VP8X", &vp8x);
        chunks.extend_from_slice(rest);
        riff(&chunks)
    }

    fn anmf(x: u32, y: u32, width: u32, height: u32, sub: &[u8]) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&u24(x / 2));
        payload.extend_from_slice(&u24(y / 2));
        payload.extend_from_slice(&u24(width - 1));
        payload.extend_from_slice(&u24(height - 1));
        payload.extend_from_slice(&u24(100));
        payload.push(0);
        payload.extend_from_slice(sub);
        let mut out = Vec::new();
        chunk(&mut out, b"ANMF", &payload);
        out
    }

    fn framed(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        chunk(&mut out, tag, payload);
        out
    }

    #[test]
    fn simple_files_report_their_bitstream_size() {
        let lossy = riff(&framed(b"VP8 ", &vp8(64, 32, 4, 4)));
        assert_eq!(check(&lossy), Ok((64, 32)));
        let lossless = riff(&framed(b"VP8L", &vp8l(64, 32)));
        assert_eq!(check(&lossless), Ok((64, 32)));
    }

    #[test]
    fn a_frame_whose_bitstream_lies_is_refused() {
        let lying = extended(
            640,
            128,
            &anmf(0, 0, 64, 64, &framed(b"VP8 ", &vp8(16383, 16383, 4, 4))),
        );
        assert_eq!(
            check(&lying),
            Err(Malformed::SizeMismatch {
                declared: (16383, 16383),
                expected: (64, 64)
            })
        );
        let lying = extended(
            640,
            128,
            &anmf(0, 0, 64, 64, &framed(b"VP8L", &vp8l(16383, 16383))),
        );
        assert!(matches!(check(&lying), Err(Malformed::SizeMismatch { .. })));
        let mut alpha = framed(b"ALPH", &[0, 1, 2]);
        alpha.extend(framed(b"VP8 ", &vp8(16383, 16383, 4, 4)));
        let lying = extended(640, 128, &anmf(0, 0, 64, 64, &alpha));
        assert!(matches!(check(&lying), Err(Malformed::SizeMismatch { .. })));
        let honest = extended(
            640,
            128,
            &anmf(2, 4, 64, 64, &framed(b"VP8 ", &vp8(64, 64, 4, 4))),
        );
        assert_eq!(check(&honest), Ok((640, 128)));
    }

    #[test]
    fn a_still_whose_bitstream_is_not_the_canvas_is_refused() {
        let lying = extended(640, 128, &framed(b"VP8 ", &vp8(16383, 16383, 4, 4)));
        assert!(matches!(check(&lying), Err(Malformed::SizeMismatch { .. })));
        let lying = extended(640, 128, &framed(b"VP8L", &vp8l(16383, 16383)));
        assert!(matches!(check(&lying), Err(Malformed::SizeMismatch { .. })));
    }

    #[test]
    fn a_frame_outside_the_canvas_or_without_a_bitstream_is_refused() {
        let outside = extended(
            640,
            128,
            &anmf(600, 0, 64, 64, &framed(b"VP8 ", &vp8(64, 64, 4, 4))),
        );
        assert_eq!(check(&outside), Err(Malformed::Frame));
        let empty = extended(640, 128, &anmf(0, 0, 64, 64, &framed(b"XMP ", &[0; 4])));
        assert_eq!(check(&empty), Err(Malformed::Frame));
        let alpha_only = extended(640, 128, &anmf(0, 0, 64, 64, &framed(b"ALPH", &[0; 4])));
        assert_eq!(check(&alpha_only), Err(Malformed::Frame));
    }

    #[test]
    fn sizes_must_fit_the_file() {
        // The RIFF size of a VP8X file past the end of the file.
        let mut file = extended(640, 128, &[]);
        file[4..8].copy_from_slice(&1_000_000u32.to_le_bytes());
        assert_eq!(check(&file), Err(Malformed::Riff));
        // A chunk past the RIFF size.
        let mut file = riff(&framed(b"VP8 ", &vp8(64, 32, 4, 4)));
        file[16..20].copy_from_slice(&1_000_000u32.to_le_bytes());
        assert_eq!(check(&file), Err(Malformed::ChunkBounds));
        // A first partition past its chunk.
        let file = riff(&framed(b"VP8 ", &vp8(64, 32, 400, 4)));
        assert_eq!(check(&file), Err(Malformed::Vp8Header));
        // A sub-chunk past its ANMF.
        let mut frame = anmf(0, 0, 64, 64, &framed(b"VP8 ", &vp8(64, 64, 4, 4)));
        let at = 8 + 16 + 4;
        frame[at..at + 4].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(
            check(&extended(640, 128, &frame)),
            Err(Malformed::ChunkBounds)
        );
        // Truncated.
        assert_eq!(check(b"RIFF\x04\0\0\0WEBP"), Err(Malformed::FirstChunk));
        assert_eq!(check(b"RIFF"), Err(Malformed::Riff));
    }

    #[test]
    fn a_simple_file_is_its_first_chunk_whatever_the_riff_size() {
        let honest = riff(&framed(b"VP8 ", &vp8(64, 32, 4, 4)));
        for riff_size in [0u32, 3, 12, 1_000_000] {
            let mut file = honest.clone();
            file[4..8].copy_from_slice(&riff_size.to_le_bytes());
            file.extend_from_slice(b"trailing");
            let checked = checked(&file).expect("a simple file");
            assert_eq!(checked.canvas, (64, 32));
            assert_eq!(checked.body[8..], honest[8..]);
        }
    }

    #[test]
    fn the_body_ends_at_the_riff_end() {
        let file = extended(
            640,
            128,
            &anmf(0, 0, 64, 64, &framed(b"VP8 ", &vp8(64, 64, 4, 4))),
        );
        let mut longer = file.clone();
        longer.extend(framed(b"VP8 ", &vp8(16383, 16383, 4, 4)));
        assert_eq!(checked(&longer).expect("checked").body, &file[..]);
    }

    #[test]
    fn a_last_metadata_chunk_may_overrun_the_riff_but_not_an_image_chunk() {
        let mut rest = anmf(0, 0, 64, 64, &framed(b"VP8 ", &vp8(64, 64, 4, 4)));
        let mut exif = framed(b"EXIF", &[1; 8]);
        exif[4..8].copy_from_slice(&1000u32.to_le_bytes());
        rest.extend_from_slice(&exif);
        assert_eq!(check(&extended(640, 128, &rest)), Ok((640, 128)));
        let mut frame = anmf(0, 0, 64, 64, &framed(b"VP8 ", &vp8(64, 64, 4, 4)));
        frame[4..8].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(
            check(&extended(640, 128, &frame)),
            Err(Malformed::ChunkBounds)
        );
    }

    #[test]
    fn a_sub_chunk_after_the_bitstream_may_overrun_its_frame() {
        let mut sub = framed(b"VP8 ", &vp8(64, 64, 4, 4));
        let mut extra = framed(b"XMP ", &[0; 4]);
        extra[4..8].copy_from_slice(&1000u32.to_le_bytes());
        sub.extend_from_slice(&extra);
        assert_eq!(
            check(&extended(640, 128, &anmf(0, 0, 64, 64, &sub))),
            Ok((640, 128))
        );
    }

    #[test]
    fn a_non_key_frame_is_refused() {
        let mut payload = vp8(64, 32, 4, 4);
        payload[0] |= 1;
        assert_eq!(
            check(&riff(&framed(b"VP8 ", &payload))),
            Err(Malformed::Vp8Header)
        );
    }
}

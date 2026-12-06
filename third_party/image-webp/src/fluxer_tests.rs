//! fluxer-native patch (PATCHES.md): tests of the patches, with files built byte by byte from
//! the layouts of the cosmetics re-check 2 (findings 1, 2, 3 and 7). Each fails with the
//! published 0.2.4. How much each layout made 0.2.4 allocate is measured by
//! `crates/flaxative-platform/tests/decode_peak_alloc.rs` (this crate forbids the unsafe code a
//! counting allocator needs).

use std::io::Cursor;

use crate::{ColorType, DecodingError, WebPDecoder, WebPEncoder};

fn u24(value: u32) -> [u8; 3] {
    let [a, b, c, _] = value.to_le_bytes();
    [a, b, c]
}

fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(tag);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
}

fn riff(chunks: &[u8]) -> Vec<u8> {
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&(chunks.len() as u32 + 4).to_le_bytes());
    file.extend_from_slice(b"WEBP");
    file.extend_from_slice(chunks);
    file
}

fn vp8x(flags: u8, width: u32, height: u32) -> Vec<u8> {
    let mut payload = vec![flags, 0, 0, 0];
    payload.extend_from_slice(&u24(width - 1));
    payload.extend_from_slice(&u24(height - 1));
    payload
}

fn anmf_header(width: u32, height: u32) -> Vec<u8> {
    let mut header = Vec::new();
    header.extend_from_slice(&u24(0));
    header.extend_from_slice(&u24(0));
    header.extend_from_slice(&u24(width - 1));
    header.extend_from_slice(&u24(height - 1));
    header.extend_from_slice(&u24(100));
    header.push(0x02);
    header
}

/// A VP8 key frame of `width` x `height` with a 64-byte first partition of zeros.
fn vp8(width: u16, height: u16) -> Vec<u8> {
    let mut payload = u24((64 << 5) | 0x10).to_vec();
    payload.extend_from_slice(&[0x9d, 0x01, 0x2a]);
    payload.extend_from_slice(&width.to_le_bytes());
    payload.extend_from_slice(&height.to_le_bytes());
    payload.extend_from_slice(&[0; 128]);
    payload
}

/// The VP8L payload of a `width` x `height` lossless picture from this crate's encoder.
fn honest_vp8l(width: u32, height: u32) -> Vec<u8> {
    let pixels = vec![90u8; width as usize * height as usize * 4];
    let mut file = Vec::new();
    WebPEncoder::new(&mut file)
        .encode(&pixels, width, height, ColorType::Rgba8)
        .unwrap();
    assert_eq!(&file[12..16], b"VP8L");
    let size = u32::from_le_bytes(file[16..20].try_into().unwrap()) as usize;
    file[20..20 + size].to_vec()
}

fn frames(file: Vec<u8>) -> Result<usize, DecodingError> {
    let mut decoder = WebPDecoder::new(Cursor::new(file))?;
    let mut buf = vec![0; decoder.output_buffer_size().unwrap()];
    let mut count = 0;
    while count < decoder.num_frames() {
        decoder.read_frame(&mut buf)?;
        count += 1;
    }
    Ok(count as usize)
}

#[test]
fn a_still_bitstream_after_the_riff_end_is_not_decoded() {
    // RIFF size 22: the RIFF ends at 30, right after the VP8X chunk.
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&22u32.to_le_bytes());
    file.extend_from_slice(b"WEBP");
    chunk(&mut file, b"VP8X", &vp8x(0, 640, 128));
    chunk(&mut file, b"VP8 ", &vp8(16383, 16383));
    assert!(matches!(
        WebPDecoder::new(Cursor::new(file)),
        Err(DecodingError::ChunkMissing)
    ));
}

#[test]
fn a_frame_after_the_riff_end_is_not_decoded() {
    let mut inside = Vec::new();
    chunk(&mut inside, b"VP8X", &vp8x(0x02, 640, 128));
    chunk(&mut inside, b"ANIM", &[0; 6]);
    let mut file = riff(&inside);
    let mut anmf = anmf_header(64, 64);
    chunk(&mut anmf, b"VP8 ", &vp8(16383, 16383));
    chunk(&mut file, b"ANMF", &anmf);
    assert!(matches!(
        WebPDecoder::new(Cursor::new(file)),
        Err(DecodingError::ChunkMissing)
    ));
}

#[test]
fn an_image_chunk_overrunning_the_riff_is_refused_and_metadata_is_cut() {
    let mut chunks = Vec::new();
    chunk(&mut chunks, b"VP8X", &vp8x(0x08, 4, 4));
    chunk(&mut chunks, b"VP8L", &honest_vp8l(4, 4));
    let mut exif = Vec::new();
    chunk(&mut exif, b"EXIF", &[7; 6]);
    chunks.extend_from_slice(&exif);
    // The EXIF chunk claims 100 bytes, past the RIFF end: kept up to the end.
    let mut file = riff(&chunks);
    let at = file.len() - exif.len() + 4;
    file[at..at + 4].copy_from_slice(&100u32.to_le_bytes());
    let mut decoder = WebPDecoder::new(Cursor::new(file)).unwrap();
    assert_eq!(decoder.exif_metadata().unwrap(), Some(vec![7; 6]));
    let mut buf = vec![0; decoder.output_buffer_size().unwrap()];
    decoder.read_image(&mut buf).unwrap();
    // A VP8L chunk past the RIFF end is not.
    let mut chunks = Vec::new();
    chunk(&mut chunks, b"VP8X", &vp8x(0, 4, 4));
    let mut file = riff(&chunks);
    chunk(&mut file, b"VP8L", &honest_vp8l(4, 4));
    let end = file.len() as u32;
    file[4..8].copy_from_slice(&(end - 8 - 4).to_le_bytes());
    assert!(matches!(
        WebPDecoder::new(Cursor::new(file)),
        Err(DecodingError::InvalidChunkSize)
    ));
}

#[test]
fn frames_are_read_where_the_chunk_walk_found_them() {
    let mut chunks = Vec::new();
    chunk(&mut chunks, b"VP8X", &vp8x(0x02 | 0x10, 640, 128));
    chunk(&mut chunks, b"ANIM", &[0; 6]);
    // ANMF #1, odd-sized: an honest frame and one byte more, without the pad byte after it.
    let mut first = anmf_header(64, 64);
    chunk(&mut first, b"VP8L", &honest_vp8l(64, 64));
    first.push(0);
    assert_eq!(first.len() % 2, 1);
    chunks.extend_from_slice(b"ANMF");
    chunks.extend_from_slice(&(first.len() as u32).to_le_bytes());
    chunks.extend_from_slice(&first);
    // Where 0.2.4 read the second frame: a lying one. The walk reads `NMF\0`, 512 KiB.
    let e = chunks.len();
    chunks.extend_from_slice(b"ANMF");
    chunks.extend_from_slice(&0x0800_0000u32.to_le_bytes());
    chunks.extend_from_slice(&anmf_header(64, 64));
    chunk(&mut chunks, b"VP8 ", &vp8(16383, 16383));
    chunks.resize(e + 9 + 0x8_0000, 0);
    let mut third = anmf_header(64, 64);
    chunk(&mut third, b"VP8L", &honest_vp8l(64, 64));
    chunk(&mut chunks, b"ANMF", &third);
    assert_eq!(frames(riff(&chunks)).unwrap(), 2);
}

#[test]
fn a_frame_bitstream_of_another_size_is_refused_within_a_small_budget() {
    let mut chunks = Vec::new();
    chunk(&mut chunks, b"VP8X", &vp8x(0x02, 640, 128));
    chunk(&mut chunks, b"ANIM", &[0; 6]);
    let mut anmf = anmf_header(64, 64);
    chunk(&mut anmf, b"VP8 ", &vp8(16383, 16383));
    chunk(&mut chunks, b"ANMF", &anmf);
    let mut decoder = WebPDecoder::new(Cursor::new(riff(&chunks))).unwrap();
    // The size is compared before anything is charged.
    decoder.set_memory_limit(64 * 1024);
    let mut buf = vec![0; decoder.output_buffer_size().unwrap()];
    assert!(matches!(
        decoder.read_frame(&mut buf),
        Err(DecodingError::InconsistentImageSizes)
    ));
}

/// The VP8 boolean encoder (RFC 6386 §7.3).
struct BoolEncoder {
    out: Vec<u8>,
    range: u32,
    bottom: u32,
    bit_count: i32,
}

impl BoolEncoder {
    fn put(&mut self, probability: u32, bit: bool) {
        let split = 1 + (((self.range - 1) * probability) >> 8);
        if bit {
            self.bottom = self.bottom.wrapping_add(split);
            self.range -= split;
        } else {
            self.range = split;
        }
        while self.range < 128 {
            self.range <<= 1;
            if self.bottom & (1 << 31) != 0 {
                for byte in self.out.iter_mut().rev() {
                    if *byte == 255 {
                        *byte = 0;
                    } else {
                        *byte += 1;
                        break;
                    }
                }
            }
            self.bottom <<= 1;
            self.bit_count -= 1;
            if self.bit_count == 0 {
                self.out.push((self.bottom >> 24) as u8);
                self.bottom &= (1 << 24) - 1;
                self.bit_count = 8;
            }
        }
    }

    fn literal(&mut self, value: u32, bits: u32) {
        for bit in (0..bits).rev() {
            self.put(128, value >> bit & 1 == 1);
        }
    }
}

#[test]
fn a_partition_larger_than_the_chunk_is_refused() {
    let mut header = BoolEncoder {
        out: Vec::new(),
        range: 255,
        bottom: 0,
        bit_count: 24,
    };
    // Colour space, clamping, no segments, filter type, level, sharpness, no deltas.
    for (value, bits) in [(0, 1), (0, 1), (0, 1), (0, 1), (0, 6), (0, 3), (0, 1)] {
        header.literal(value, bits);
    }
    header.literal(3, 2); // 8 partitions
    for _ in 0..32 {
        header.put(128, false);
    }
    let first = header.out;
    let mut payload = u24(((first.len() as u32) << 5) | 0x10).to_vec();
    payload.extend_from_slice(&[0x9d, 0x01, 0x2a]);
    payload.extend_from_slice(&64u16.to_le_bytes());
    payload.extend_from_slice(&64u16.to_le_bytes());
    payload.extend_from_slice(&first);
    payload.extend_from_slice(&[0xFF; 21]);
    payload.extend_from_slice(&[0; 64]);
    let mut chunks = Vec::new();
    chunk(&mut chunks, b"VP8 ", &payload);
    let mut decoder = WebPDecoder::new(Cursor::new(riff(&chunks))).unwrap();
    let mut buf = vec![0; decoder.output_buffer_size().unwrap()];
    assert!(matches!(
        decoder.read_image(&mut buf),
        Err(DecodingError::InvalidChunkSize)
    ));
}

#[test]
fn a_decode_past_its_budget_is_refused() {
    let pixels = vec![0u8; 1024 * 1024 * 3];
    let mut file = Vec::new();
    WebPEncoder::new(&mut file)
        .encode(&pixels, 1024, 1024, ColorType::Rgb8)
        .unwrap();
    // A lossless picture without alpha decodes to a 4-byte buffer first: 4 MiB.
    let mut decoder = WebPDecoder::new(Cursor::new(file.clone())).unwrap();
    decoder.set_memory_limit(1024 * 1024);
    let mut buf = vec![0; decoder.output_buffer_size().unwrap()];
    assert!(matches!(
        decoder.read_image(&mut buf),
        Err(DecodingError::MemoryLimitExceeded)
    ));
    let mut decoder = WebPDecoder::new(Cursor::new(file)).unwrap();
    decoder.read_image(&mut buf).unwrap();
    assert!(buf.iter().all(|&byte| byte == 0));
}

/// A little-endian bit writer, as VP8L reads.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    byte: u8,
    used: u32,
}

impl Bits {
    fn put(&mut self, value: u32, count: u32) {
        for bit in 0..count {
            if value >> bit & 1 == 1 {
                self.byte |= 1 << self.used;
            }
            self.used += 1;
            if self.used == 8 {
                self.out.push(self.byte);
                self.byte = 0;
                self.used = 0;
            }
        }
    }

    fn single(&mut self, symbol: u32) {
        self.put(1, 1);
        self.put(0, 1);
        self.put(1, 1);
        self.put(symbol, 8);
    }
}

/// A 64 x 64 VP8L picture whose meta image names group 0xFFFF (65,536 groups of codes) and
/// every group's codes are single symbols: decodes to transparent black.
fn many_groups() -> Vec<u8> {
    let mut bits = Bits::default();
    bits.put(0x2f, 8);
    bits.put(63, 14);
    bits.put(63, 14);
    bits.put(1, 1);
    bits.put(0, 3);
    bits.put(0, 1); // no transform
    bits.put(0, 1); // no colour cache
    bits.put(1, 1); // meta codes
    bits.put(9 - 2, 3);
    bits.put(0, 1); // the meta image: no colour cache, red and green 0xFF
    for symbol in [0xFF, 0xFF, 0, 0, 0] {
        bits.single(symbol);
    }
    for _ in 0..=0xFFFF {
        for _ in 0..5 {
            bits.single(0);
        }
    }
    bits.put(0, 8);
    bits.out.push(bits.byte);
    bits.out.extend_from_slice(&[0; 8]);
    bits.out
}

#[test]
fn groups_the_meta_image_does_not_name_are_not_kept() {
    let mut chunks = Vec::new();
    chunk(&mut chunks, b"VP8L", &many_groups());
    let mut decoder = WebPDecoder::new(Cursor::new(riff(&chunks))).unwrap();
    let mut buf = vec![1; decoder.output_buffer_size().unwrap()];
    decoder.read_image(&mut buf).unwrap();
    assert!(buf.iter().all(|&byte| byte == 0));
}

/// FNV-1a 64 over `frames` in order, each frame's length first (little-endian u64): the digest
/// `tools/webp-published-digests` prints for the published decoder.
fn pixel_digest(frames: &[Vec<u8>]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut add = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for frame in frames {
        add(&(frame.len() as u64).to_le_bytes());
        add(frame);
    }
    hash
}

/// The honest corpus (`fixtures/media/webp/honest`, libwebp's bitstreams through ffmpeg; see
/// its `generate.sh`) decodes to exactly the pixels the published 0.2.4 decodes it to: every
/// frame's digest is the one `digests.txt` recorded with `tools/webp-published-digests`, which
/// links the published crate from crates.io (cosmetics re-check 3 compared 108 such files).
#[test]
fn honest_files_decode_as_the_published_decoder() {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/media/webp/honest");
    let recorded = std::fs::read_to_string(dir.join("digests.txt")).expect("digests.txt");
    let mut checked = 0;
    for line in recorded.lines() {
        let mut fields = line.split(' ');
        let (Some(name), Some(count), Some(digest)) = (fields.next(), fields.next(), fields.next())
        else {
            panic!("a malformed line in digests.txt: {line}");
        };
        let bytes = std::fs::read(dir.join(name)).expect("a fixture");
        let mut decoder = WebPDecoder::new(Cursor::new(&bytes)).expect("a WebP");
        let size = decoder.output_buffer_size().expect("a sane size");
        let mut frames = Vec::new();
        if decoder.is_animated() {
            for _ in 0..decoder.num_frames() {
                let mut buf = vec![0; size];
                decoder.read_frame(&mut buf).expect("a frame");
                frames.push(buf);
            }
        } else {
            let mut buf = vec![0; size];
            decoder.read_image(&mut buf).expect("a picture");
            frames.push(buf);
        }
        assert_eq!(frames.len().to_string(), count, "{name}: frames");
        assert_eq!(
            format!("{:016x}", pixel_digest(&frames)),
            digest,
            "{name}: pixels"
        );
        checked += 1;
    }
    assert!(checked >= 30, "the corpus is all there ({checked} files)");
}

/// A simple VP8L 16384 pixels wide (or high) is that size: 0.2.4 computed `(1 + header) &
/// 0x3FFF`, 0 for 16384, and refused it (`InconsistentImageSizes`; cosmetics re-check 3, nit).
#[test]
fn a_simple_lossless_picture_of_16384_pixels_is_that_wide() {
    for (width, height) in [(16384, 1), (1, 16384), (16383, 2)] {
        let pixels = vec![0x7f_u8; width as usize * height as usize * 3];
        let mut file = Vec::new();
        WebPEncoder::new(&mut file)
            .encode(&pixels, width, height, ColorType::Rgb8)
            .unwrap();
        let mut decoder = WebPDecoder::new(Cursor::new(file)).unwrap();
        assert_eq!(decoder.dimensions(), (width, height));
        let mut buf = vec![0; decoder.output_buffer_size().unwrap()];
        decoder.read_image(&mut buf).unwrap();
        assert!(buf.iter().all(|&byte| byte == 0x7f), "{width} x {height}");
    }
}

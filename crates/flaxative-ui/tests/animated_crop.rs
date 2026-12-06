//! The crop of an animated picture (#1096): every frame turned, cut and scaled, written as
//! a GIF; the original's budgets and the size limit.

use std::sync::Arc;

use ::image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use ::image::{AnimationDecoder, Delay, Frame, Rgba, RgbaImage};
use flaxative_ui::screens::main::dms::animated_crop::{self, CropError, Job};

/// A GIF of `frames` frames of `width` × `height`, the left half red and the right blue.
fn gif(width: u32, height: u32, frames: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        encoder.set_repeat(Repeat::Infinite).expect("repeat");
        for index in 0..frames {
            let picture = RgbaImage::from_fn(width, height, |x, _| {
                if x < width / 2 {
                    Rgba([255, 0, 0, 255])
                } else {
                    Rgba([0, 0, 255, 255])
                }
            });
            let delay = Delay::from_numer_denom_ms(100 + 10 * index, 1);
            encoder
                .encode_frame(Frame::from_parts(picture, 0, 0, delay))
                .expect("frame");
        }
    }
    bytes
}

fn frames(bytes: &[u8]) -> Vec<Frame> {
    GifDecoder::new(std::io::Cursor::new(bytes))
        .expect("a GIF")
        .into_frames()
        .collect_frames()
        .expect("its frames")
}

fn job(bytes: Vec<u8>, source: (u32, u32, u32, u32), output: (u32, u32)) -> Job {
    Job {
        bytes: Arc::new(bytes),
        rotation: 0,
        source,
        output,
        max_bytes: 10 * 1024 * 1024,
    }
}

#[test]
fn every_frame_is_cut_and_scaled() {
    let source = gif(64, 32, 3);
    // The right half (blue), scaled to 16 × 16.
    let mut shares = Vec::new();
    let out = animated_crop::crop(&job(source, (32, 0, 32, 32), (16, 16)), |share| {
        shares.push(share);
    })
    .expect("the crop");
    let frames = frames(&out);
    assert_eq!(frames.len(), 3, "every frame");
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame.buffer().dimensions(), (16, 16));
        let pixel = frame.buffer().get_pixel(8, 8);
        assert!(pixel[2] > 200 && pixel[0] < 50, "blue: {pixel:?}");
        let (numer, denom) = frame.delay().numer_denom_ms();
        assert_eq!(numer / denom, 100 + 10 * u32::try_from(index).unwrap_or(0));
    }
    assert_eq!(shares.last().copied(), Some(1.0), "{shares:?}");
}

#[test]
fn quarter_turns_come_before_the_cut() {
    let source = gif(64, 32, 2);
    // Turned a quarter clockwise: 32 × 64, red on top. Its top half.
    let mut turned = job(source, (0, 0, 32, 32), (32, 32));
    turned.rotation = 1;
    let out = animated_crop::crop(&turned, |_| {}).expect("the crop");
    let frames = frames(&out);
    assert_eq!(frames[0].buffer().dimensions(), (32, 32));
    let pixel = frames[0].buffer().get_pixel(16, 16);
    assert!(pixel[0] > 200 && pixel[2] < 50, "red: {pixel:?}");
}

#[test]
fn over_the_size_limit_is_too_large() {
    let source = gif(64, 64, 4);
    let mut small = job(source, (0, 0, 64, 64), (64, 64));
    small.max_bytes = 64;
    assert_eq!(
        animated_crop::crop(&small, |_| {}),
        Err(CropError::TooLarge(64))
    );
    assert!(
        CropError::TooLarge(64)
            .message("")
            .starts_with("Cropped image is too large.")
    );
}

#[test]
fn what_does_not_decode_is_refused() {
    let mut truncated = gif(8, 8, 2);
    truncated.truncate(30);
    let broken = job(truncated, (0, 0, 1, 1), (1, 1));
    assert_eq!(animated_crop::crop(&broken, |_| {}), Err(CropError::Decode));
    let unknown = job(b"hello".to_vec(), (0, 0, 1, 1), (1, 1));
    assert_eq!(
        animated_crop::crop(&unknown, |_| {}),
        Err(CropError::Decode)
    );
}

#[test]
fn budgets_are_the_originals() {
    assert_eq!(animated_crop::assert_source_budget((512, 512), 10), Ok(()));
    assert_eq!(
        animated_crop::assert_source_budget((4097, 4096), 1),
        Err(CropError::Budget),
        "the canvas"
    );
    assert_eq!(
        animated_crop::assert_source_budget((1, 1), 20_001),
        Err(CropError::Budget),
        "the frames"
    );
    assert_eq!(
        animated_crop::assert_source_budget((1024, 1024), 1025),
        Err(CropError::Budget),
        "the pixels to decode"
    );
    assert_eq!(
        animated_crop::assert_source_budget((0, 10), 1),
        Err(CropError::Decode)
    );
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(0).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

/// The zlib stream of `data` in one stored block.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let len = u16::try_from(data.len()).unwrap_or(0);
    let mut out = vec![0x78, 0x01, 0x01];
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&(!len).to_le_bytes());
    out.extend_from_slice(data);
    let (mut a, mut b) = (1_u32, 0_u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

/// A two-frame 4 × 4 APNG: red, then green.
fn apng() -> Vec<u8> {
    let frame = |rgb: [u8; 3]| {
        // Four rows: the filter byte (none), then four pixels.
        let row: Vec<u8> = std::iter::once(0).chain(rgb.repeat(4)).collect();
        let raw = row.repeat(4);
        zlib_stored(&raw)
    };
    let fctl = |sequence: u32| {
        let mut data = sequence.to_be_bytes().to_vec();
        for value in [4_u32, 4, 0, 0] {
            data.extend_from_slice(&value.to_be_bytes());
        }
        data.extend_from_slice(&100_u16.to_be_bytes());
        data.extend_from_slice(&1000_u16.to_be_bytes());
        data.extend_from_slice(&[0, 0]);
        data
    };
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&4_u32.to_be_bytes());
    ihdr.extend_from_slice(&4_u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    let mut actl = 2_u32.to_be_bytes().to_vec();
    actl.extend_from_slice(&0_u32.to_be_bytes());
    chunk(&mut out, b"acTL", &actl);
    chunk(&mut out, b"fcTL", &fctl(0));
    chunk(&mut out, b"IDAT", &frame([255, 0, 0]));
    chunk(&mut out, b"fcTL", &fctl(1));
    let mut fdat = 2_u32.to_be_bytes().to_vec();
    fdat.extend_from_slice(&frame([0, 255, 0]));
    chunk(&mut out, b"fdAT", &fdat);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[test]
fn an_animated_png_comes_out_as_a_gif() {
    let source = apng();
    assert!(flaxative_ui::screens::settings::profile::keeps_its_bytes(
        &source
    ));
    let out = animated_crop::crop(&job(source, (0, 0, 2, 2), (2, 2)), |_| {}).expect("crop");
    assert!(out.starts_with(b"GIF89a"), "a GIF");
    let frames = frames(&out);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].buffer().dimensions(), (2, 2));
    let (first, second) = (
        frames[0].buffer().get_pixel(0, 0),
        frames[1].buffer().get_pixel(0, 0),
    );
    assert!(first[0] > 200 && first[1] < 50, "red: {first:?}");
    assert!(second[1] > 200 && second[0] < 50, "green: {second:?}");
}

#[test]
fn progress_labels_are_the_originals() {
    use animated_crop::Progress;
    assert_eq!(
        animated_crop::progress_label(&Progress::Preparing),
        "Preparing"
    );
    assert_eq!(
        animated_crop::progress_label(&Progress::Cropping(42)),
        "Cropping 42%"
    );
}

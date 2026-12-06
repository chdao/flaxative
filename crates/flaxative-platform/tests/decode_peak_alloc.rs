//! How much memory a hostile picture makes the loader allocate (hostile-server review of
//! member cosmetics, finding 1): a few hundred bytes declaring a huge canvas must not allocate
//! the canvas. A counting allocator records the peak of live heap bytes while one load runs;
//! this binary has one test, so nothing else allocates meanwhile (but the local server).
//!
//! The lying bitstreams (cosmetics re-check, finding 1): a small canvas and frame whose VP8 or
//! VP8L header declares 16383 x 16383. image-webp 0.2.4 allocated the VP8 planes from that
//! header before it compared it with the frame; the vendored, patched decoder
//! (`third_party/image-webp/PATCHES.md`) refuses it first, and the loader's walk too.
//!
//! The disagreements between the walk and the decoder (cosmetics re-check 2) are in
//! `decoder_disagreements_stay_bounded`, with the peaks measured against the published decoder.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};

use flaxative_platform::images::{DEFAULT_MAX_MEM_BYTES, ImageCache};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::RestrictedKind;
use fluxer_devserver::images::animated_webp;
use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, Rgba, RgbaImage};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards to the system allocator, only counting.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let moved = unsafe { System.realloc(pointer, layout, new_size) };
        if !moved.is_null() {
            if new_size >= layout.size() {
                let live = LIVE.fetch_add(new_size - layout.size(), Ordering::Relaxed)
                    + (new_size - layout.size());
                PEAK.fetch_max(live, Ordering::Relaxed);
            } else {
                LIVE.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Bytes allocated at the peak of `work` beyond what was live when it started.
async fn peak_of<T>(work: impl Future<Output = T>) -> (usize, T) {
    let start = LIVE.load(Ordering::Relaxed);
    PEAK.store(start, Ordering::Relaxed);
    let result = work.await;
    (PEAK.load(Ordering::Relaxed).saturating_sub(start), result)
}

/// An animated WebP of two 1 x 1 frames declaring a `width` x `height` canvas.
fn webp_canvas(width: u32, height: u32) -> Vec<u8> {
    let frames = vec![RgbaImage::from_pixel(1, 1, Rgba([1, 2, 3, 255])); 2];
    let mut file = animated_webp(&frames, 100).expect("webp");
    let [w0, w1, w2, _] = (width - 1).to_le_bytes();
    let [h0, h1, h2, _] = (height - 1).to_le_bytes();
    file[24..30].copy_from_slice(&[w0, w1, w2, h0, h1, h2]);
    file
}

/// An animated GIF of two 1 x 1 frames declaring a `width` x `height` logical screen.
fn gif_screen(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        encoder.set_repeat(Repeat::Infinite).expect("repeat");
        for shade in [10, 200] {
            let frame = Frame::from_parts(
                RgbaImage::from_pixel(1, 1, Rgba([shade, 0, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            );
            encoder.encode_frame(frame).expect("frame");
        }
    }
    let mut file = bytes.into_inner();
    file[6..8].copy_from_slice(&width.to_le_bytes());
    file[8..10].copy_from_slice(&height.to_le_bytes());
    file
}

/// A RIFF chunk: tag, little-endian size, payload, a pad byte to an even size.
fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(tag);
    out.extend_from_slice(&u32::try_from(payload.len()).expect("size").to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
}

fn u24(value: u32) -> [u8; 3] {
    let [a, b, c, _] = value.to_le_bytes();
    [a, b, c]
}

/// A WebP file of `chunks` (already framed).
fn riff(chunks: &[u8]) -> Vec<u8> {
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&u32::try_from(chunks.len() + 4).expect("size").to_le_bytes());
    file.extend_from_slice(b"WEBP");
    file.extend_from_slice(chunks);
    file
}

/// A VP8 key frame declaring `width` x `height`, with a 64-byte first partition of zeros.
fn vp8(width: u16, height: u16) -> Vec<u8> {
    let partition = 64u32;
    let mut payload = u24((partition << 5) | 0x10).to_vec();
    payload.extend_from_slice(&[0x9d, 0x01, 0x2a]);
    payload.extend_from_slice(&width.to_le_bytes());
    payload.extend_from_slice(&height.to_le_bytes());
    payload.extend_from_slice(&[0; 64 + 64]);
    payload
}

/// A VP8L bitstream declaring `width` x `height`, then zeros.
fn vp8l(width: u32, height: u32) -> Vec<u8> {
    let mut payload = vec![0x2f];
    payload.extend_from_slice(&((width - 1) | ((height - 1) << 14)).to_le_bytes());
    payload.extend_from_slice(&[0; 64]);
    payload
}

/// A VP8X file of `width` x `height` (animated when `animated`), with `rest` after it.
fn extended(width: u32, height: u32, animated: bool, rest: &[u8]) -> Vec<u8> {
    let mut chunks = Vec::new();
    let mut vp8x = vec![if animated { 0x02 } else { 0 }, 0, 0, 0];
    vp8x.extend_from_slice(&u24(width - 1));
    vp8x.extend_from_slice(&u24(height - 1));
    chunk(&mut chunks, b"VP8X", &vp8x);
    if animated {
        chunk(&mut chunks, b"ANIM", &[0, 0, 0, 0, 0, 0]);
    }
    chunks.extend_from_slice(rest);
    riff(&chunks)
}

/// A 640 x 128 animation of one 64 x 64 frame at the origin whose `tag` bitstream is
/// `bitstream`.
fn lying_frame(tag: &[u8; 4], bitstream: &[u8]) -> Vec<u8> {
    let mut anmf = Vec::new();
    anmf.extend_from_slice(&u24(0));
    anmf.extend_from_slice(&u24(0));
    anmf.extend_from_slice(&u24(63));
    anmf.extend_from_slice(&u24(63));
    anmf.extend_from_slice(&u24(100));
    anmf.push(0x02);
    chunk(&mut anmf, tag, bitstream);
    let mut rest = Vec::new();
    chunk(&mut rest, b"ANMF", &anmf);
    extended(640, 128, true, &rest)
}

/// A 640 x 128 still (VP8X, not animated) whose `tag` bitstream is `bitstream`.
fn lying_still(tag: &[u8; 4], bitstream: &[u8]) -> Vec<u8> {
    let mut rest = Vec::new();
    chunk(&mut rest, tag, bitstream);
    extended(640, 128, false, &rest)
}

/// A simple-format lossy file (RIFF, then one VP8 chunk) declaring 16383 x 16383.
fn simple_lying_vp8() -> Vec<u8> {
    let mut chunks = Vec::new();
    chunk(&mut chunks, b"VP8 ", &vp8(16383, 16383));
    riff(&chunks)
}

const LIMIT: usize = 64 * 1024 * 1024;
/// A banner is at most 640 x 128 (its body at most 5 MiB, but these layouts are small): a
/// few MiB at the peak.
const BANNER_LIMIT: usize = 8 * 1024 * 1024;

/// How a case is loaded.
#[derive(Clone, Copy, Debug)]
enum Load {
    Ordinary,
    Still,
    Animated,
}

/// The tests of this binary run one at a time: the counting allocator sees the whole process.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test(flavor = "current_thread")]
async fn hostile_canvases_are_not_allocated() {
    let _serial = SERIAL.lock().await;
    let media = MockServer::start().await;
    let huge_vp8 = vp8(16383, 16383);
    let huge_vp8l = vp8l(16383, 16383);
    let mut cases = vec![
        (
            "/media/nameplates/1/a_huge.webp".to_owned(),
            webp_canvas(16384, 16384),
            Load::Animated,
        ),
        (
            "/media/nameplates/1/a_wide.webp".to_owned(),
            webp_canvas(16384, 1024),
            Load::Animated,
        ),
        (
            "/media/avatars/1/a_huge.webp".to_owned(),
            webp_canvas(16000, 16000),
            Load::Ordinary,
        ),
        (
            "/media/avatars/1/a_huge.gif".to_owned(),
            gif_screen(16000, 16000),
            Load::Ordinary,
        ),
    ];
    // The lying bitstreams, on every path: the banner's still and animated loads and the
    // ordinary loader (avatars, emoji, stickers).
    let lying = [
        ("frame_vp8", lying_frame(b"VP8 ", &huge_vp8)),
        ("frame_vp8l", lying_frame(b"VP8L", &huge_vp8l)),
        ("still_vp8", lying_still(b"VP8 ", &huge_vp8)),
        ("still_vp8l", lying_still(b"VP8L", &huge_vp8l)),
        ("simple_vp8", simple_lying_vp8()),
    ];
    cases.extend(lying.iter().flat_map(|(name, body)| {
        [
            (format!("/media/nameplates/2/{name}.webp"), Load::Still),
            (format!("/media/nameplates/3/a_{name}.webp"), Load::Animated),
            (format!("/media/emojis/{name}.webp"), Load::Ordinary),
        ]
        .map(|(route, load)| (route, body.clone(), load))
    }));
    for (route, body, _) in &cases {
        Mock::given(method("GET"))
            .and(path(route.as_str()))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body.clone(), "image/webp"))
            .mount(&media)
            .await;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let http = MediaHttp::new();
    http.set_media_hosts([&Url::parse(&format!("{}/media/", media.uri())).expect("url")]);
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    let mut over = Vec::new();
    for (route, _, load) in &cases {
        let target = Url::parse(&format!("{}{route}", media.uri())).expect("url");
        let (peak, result, limit) = match load {
            Load::Still | Load::Animated => {
                let kind = if matches!(load, Load::Still) {
                    RestrictedKind::NameplateStill
                } else {
                    RestrictedKind::NameplateAnimated
                };
                let (peak, result) = peak_of(cache.get_restricted(&target, kind)).await;
                (peak, result.map(|_| ()), BANNER_LIMIT)
            }
            Load::Ordinary => {
                let (peak, result) = peak_of(cache.get(&target)).await;
                (peak, result.map(|_| ()), LIMIT)
            }
        };
        println!(
            "{route} ({load:?}): peak {peak} B, {}",
            if result.is_err() {
                "refused"
            } else {
                "decoded"
            }
        );
        if result.is_ok() || peak >= limit {
            over.push(format!(
                "{route} ({load:?}): {} at a peak of {} KiB",
                if result.is_err() {
                    "refused"
                } else {
                    "decoded"
                },
                peak / 1024
            ));
        }
    }
    assert!(over.is_empty(), "not refused within the limit: {over:#?}");
}

// ---------------------------------------------------------------------------------------------
// Where the walk and image-webp 0.2.4 disagreed (cosmetics re-check 2, findings 1, 2, 3 and 7).
// Each layout is built byte by byte from the review's, and each made the unpatched decoder
// allocate far past the bound (the peak measured with image-webp 0.2.4 as published is in each
// case's comment). With the patched decoder (third_party/image-webp/PATCHES.md) each stays
// within its bound, refused or decoded.
// ---------------------------------------------------------------------------------------------

/// The VP8X header of a `width` x `height` canvas with `flags`.
fn vp8x(flags: u8, width: u32, height: u32) -> Vec<u8> {
    let mut payload = vec![flags, 0, 0, 0];
    payload.extend_from_slice(&u24(width - 1));
    payload.extend_from_slice(&u24(height - 1));
    payload
}

/// An ANMF payload's 16-byte header: a `width` x `height` frame at the origin, 100 ms, no
/// blending.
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

/// The VP8L payload of an honest `width` x `height` lossless still (the `image` crate's
/// encoder), with one junk byte appended when `odd` so its chunk has an odd size (the decoder
/// ignores bytes after the bitstream).
fn honest_vp8l(width: u32, height: u32, odd: bool) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    RgbaImage::from_pixel(width, height, Rgba([200, 30, 60, 255]))
        .write_to(&mut bytes, image::ImageFormat::WebP)
        .expect("encode");
    let file = bytes.into_inner();
    assert_eq!(&file[12..16], b"VP8L");
    let size = u32::from_le_bytes(file[16..20].try_into().expect("size")) as usize;
    let mut payload = file[20..20 + size].to_vec();
    if payload.len() % 2 == 0 && odd {
        payload.push(0);
    }
    payload
}

/// Finding 1, a still: a 640 x 128 VP8X whose RIFF ends right after the VP8X chunk (RIFF size
/// 22, so it ends at 30), then a VP8 chunk declaring 16383 x 16383 at offset 30. The walk sees
/// the VP8X only; image-webp 0.2.4 read chunk headers up to `riff_end + 10` and decoded it.
/// Measured with 0.2.4 (still banner / animated banner / ordinary): 393,587 / 393,528 /
/// 393,586 KiB, the 16383 x 16383 planes.
fn past_riff_end_still() -> Vec<u8> {
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&22u32.to_le_bytes());
    file.extend_from_slice(b"WEBP");
    chunk(&mut file, b"VP8X", &vp8x(0, 640, 128));
    assert_eq!(file.len(), 30);
    chunk(&mut file, b"VP8 ", &vp8(16383, 16383));
    file
}

/// Finding 1, animated: VP8X (animation) and ANIM inside the RIFF, then at the RIFF end an
/// ANMF of a 64 x 64 frame whose VP8 declares 16383 x 16383. image-webp 0.2.4 counted it as
/// the first frame; the walk never saw it. Measured with 0.2.4: 393,528 / 393,529 /
/// 393,528 KiB.
fn past_riff_end_frame() -> Vec<u8> {
    let mut inside = Vec::new();
    chunk(&mut inside, b"VP8X", &vp8x(0x02, 640, 128));
    chunk(&mut inside, b"ANIM", &[0, 0, 0, 0, 0, 0]);
    let mut file = riff(&inside);
    let mut anmf = anmf_header(64, 64);
    chunk(&mut anmf, b"VP8 ", &vp8(16383, 16383));
    chunk(&mut file, b"ANMF", &anmf);
    file
}

/// Finding 2: an odd-sized ANMF (no pad byte after it), after which image-webp 0.2.4's `read_frame`
/// read the next frame one byte earlier than the RIFF walk (which steps over the pad byte, as
/// `read_data` does). At that earlier offset E: an ANMF of size 0x08000000 with a 64 x 64
/// frame whose VP8 declares 16383 x 16383. The walk reads at E + 1 the tag `NMF\0` and a size
/// of 0x00080000 (the three size bytes 00 00 08 and the frame's x offset), an unknown chunk of
/// 512 KiB that covers the lying frame, then an honest third frame. Measured with 0.2.4:
/// 1,657 KiB as a still banner (only the first frame is read), 395,472 KiB as an animated
/// banner and 395,249 KiB on the ordinary path (the second frame's planes).
fn odd_anmf_step() -> Vec<u8> {
    let mut chunks = Vec::new();
    chunk(&mut chunks, b"VP8X", &vp8x(0x02, 640, 128));
    chunk(&mut chunks, b"ANIM", &[0, 0, 0, 0, 0, 0]);
    // ANMF #1: an honest 64 x 64 lossless frame, then one byte more, so the ANMF is odd (its
    // sub-chunk must keep its pad byte: 0.2.4 refuses a sub-chunk whose rounded size overruns
    // the ANMF).
    let mut first = anmf_header(64, 64);
    chunk(&mut first, b"VP8L", &honest_vp8l(64, 64, true));
    first.push(0);
    assert_eq!(first.len() % 2, 1);
    chunks.extend_from_slice(b"ANMF");
    chunks.extend_from_slice(&u32::try_from(first.len()).expect("size").to_le_bytes());
    chunks.extend_from_slice(&first);
    // E: no pad byte.
    let e = chunks.len();
    chunks.extend_from_slice(b"ANMF");
    chunks.extend_from_slice(&0x0800_0000u32.to_le_bytes());
    chunks.extend_from_slice(&anmf_header(64, 64));
    let mut lying = Vec::new();
    chunk(&mut lying, b"VP8 ", &vp8(16383, 16383));
    chunks.extend_from_slice(&lying);
    // The walk's unknown chunk at E + 1 ends at E + 9 + 0x80000.
    chunks.resize(e + 9 + 0x8_0000, 0);
    assert_eq!(&chunks[e + 1..e + 5], b"NMF\0");
    assert_eq!(chunks[e + 5..e + 9], [0, 0, 8, 0]);
    let mut third = anmf_header(64, 64);
    chunk(&mut third, b"VP8L", &honest_vp8l(64, 64, false));
    chunk(&mut chunks, b"ANMF", &third);
    riff(&chunks)
}

/// A little-endian bit writer, as VP8L reads (RFC 9649 §3.2: least significant bit first).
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

    /// A prefix code `code` of `length` bits: its first bit is the code's most significant.
    fn code(&mut self, code: u32, length: u32) {
        for bit in (0..length).rev() {
            self.put(code >> bit & 1, 1);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.used > 0 {
            self.out.push(self.byte);
        }
        self.out
    }
}

/// The canonical codes of `lengths` (0: unused), as VP8L assigns them (RFC 1951 §3.2.2).
fn canonical(lengths: &[u32]) -> Vec<u32> {
    let max = lengths.iter().copied().max().unwrap_or(0) as usize;
    let mut count = vec![0u32; max + 1];
    for &length in lengths.iter().filter(|&&length| length > 0) {
        count[length as usize] += 1;
    }
    let mut next = vec![0u32; max + 1];
    let mut code = 0;
    for length in 1..=max {
        code = (code + count[length - 1]) << 1;
        next[length] = code;
    }
    lengths
        .iter()
        .map(|&length| {
            if length == 0 {
                return 0;
            }
            let code = next[length as usize];
            next[length as usize] += 1;
            code
        })
        .collect()
}

/// A simple prefix code of one symbol `symbol` (RFC 9649 §3.7.2.1.1).
fn single_symbol(bits: &mut Bits, symbol: u32) {
    bits.put(1, 1);
    bits.put(0, 1);
    if symbol < 2 {
        bits.put(0, 1);
        bits.put(symbol, 1);
    } else {
        bits.put(1, 1);
        bits.put(symbol, 8);
    }
}

/// A normal prefix code over the symbols 0 to 10 with the lengths 1, 2, ..., 10, 10: the
/// decoder builds a 1024-entry table for it from about 12 bytes (cosmetics re-check 2,
/// finding 3).
fn deep_code(bits: &mut Bits) {
    // The code-length code: lengths 1 to 6 in 3 bits, 7 to 10 in 4 bits.
    const ORDER: [usize; 19] = [
        17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
    ];
    let mut code_length_lengths = [0u32; 19];
    for (symbol, length) in code_length_lengths.iter_mut().enumerate().take(11).skip(1) {
        *length = if symbol <= 6 { 3 } else { 4 };
    }
    let code_length_codes = canonical(&code_length_lengths);
    bits.put(0, 1);
    bits.put(14 - 4, 4);
    for &symbol in &ORDER[..14] {
        bits.put(code_length_lengths[symbol], 3);
    }
    // `max_symbol`: 11 code lengths, then the rest are 0.
    bits.put(1, 1);
    bits.put(1, 3);
    bits.put(11 - 2, 4);
    for length in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 10] {
        bits.code(code_length_codes[length], code_length_lengths[length]);
    }
}

/// The entropy-coded image of a VP8L ARGB image of `width` x `height` (after its header and
/// transforms): a meta prefix image whose every pixel names group 0xFFFF, so 65,536 groups of
/// five codes are read, each with a 1024-entry table, before any pixel. Every pixel then
/// costs one zero bit (green symbol 0 of the deep code). A valid bitstream.
fn many_groups_image(bits: &mut Bits, width: u32, height: u32) {
    bits.put(0, 1); // no colour cache
    bits.put(1, 1); // meta prefix codes
    bits.put(9 - 2, 3); // 512 x 512 blocks
    // The meta image: one group of single-symbol codes giving red 0xFF, green 0xFF.
    bits.put(0, 1);
    for symbol in [0xFF, 0xFF, 0, 0, 0] {
        single_symbol(bits, symbol);
    }
    for _ in 0..=0xFFFF {
        deep_code(bits);
        for _ in 0..4 {
            single_symbol(bits, 0);
        }
    }
    for _ in 0..width * height {
        bits.put(0, 1);
    }
}

/// A normal prefix code over the symbols 0 to `count - 1`, all of length 8 (`count` 256, or
/// fewer when `alphabet` is larger, ended with `max_symbol`): symbol `s` is then the 8 bits of
/// `s`, most significant first.
fn flat_code(bits: &mut Bits, alphabet: u32) {
    bits.put(0, 1);
    // The code-length code: only length 8 is used, so it is a single symbol of 0 bits.
    // Order 17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8: twelve code length code lengths.
    bits.put(12 - 4, 4);
    for index in 0..12 {
        bits.put(u32::from(index == 11), 3);
    }
    if alphabet > 256 {
        bits.put(1, 1);
        bits.put(3, 3); // 8 bits of max_symbol - 2
        bits.put(256 - 2, 8);
    } else {
        bits.put(0, 1);
    }
}

/// Finding 3 with the groups the meta image names all distinct: a 640 x 128 VP8L still whose
/// meta image (4 x 4 blocks, 160 x 32 pixels) names 5,120 different groups, each with a
/// 1024-entry table. libwebp's cap keeps them all (each is used); the decode budget is what
/// bounds them, and refuses this valid bitstream (no real encoder spends 20 KiB of tables per
/// 16 pixels). Measured with 0.2.4: 23,381 KiB on each path, and it decoded; patched it is
/// refused at the budget (5.25 MiB for 640 x 128).
fn distinct_groups_still() -> Vec<u8> {
    let (width, height) = (640u32, 128u32);
    let (meta_width, meta_height) = (width / 4, height / 4);
    let mut bits = Bits::default();
    bits.put(0x2f, 8);
    bits.put(width - 1, 14);
    bits.put(height - 1, 14);
    bits.put(1, 1);
    bits.put(0, 3);
    bits.put(0, 1); // no transform
    bits.put(0, 1); // no colour cache
    bits.put(1, 1); // meta prefix codes
    bits.put(0, 3); // 4 x 4 blocks
    // The meta image: green and red each one of 256 symbols of 8 bits.
    bits.put(0, 1);
    flat_code(&mut bits, 280);
    flat_code(&mut bits, 256);
    for symbol in [0, 0, 0] {
        single_symbol(&mut bits, symbol);
    }
    for index in 0..meta_width * meta_height {
        bits.code(index & 0xFF, 8); // green: the low byte of the group
        bits.code(index >> 8, 8); // red: the high byte
    }
    for _ in 0..meta_width * meta_height {
        deep_code(&mut bits);
        for _ in 0..4 {
            single_symbol(&mut bits, 0);
        }
    }
    for _ in 0..width * height {
        bits.put(0, 1);
    }
    lying_still(b"VP8L", &bits.finish())
}

/// A VP8L bitstream of `width` x `height` with 65,536 meta prefix groups.
fn many_groups_vp8l(width: u32, height: u32) -> Vec<u8> {
    let mut bits = Bits::default();
    bits.put(0x2f, 8);
    bits.put(width - 1, 14);
    bits.put(height - 1, 14);
    bits.put(1, 1);
    bits.put(0, 3);
    bits.put(0, 1); // no transform
    many_groups_image(&mut bits, width, height);
    bits.finish()
}

/// A lossless ALPH payload (no filter, no pre-processing) of a `width` x `height` frame with
/// 65,536 meta prefix groups.
fn many_groups_alph(width: u32, height: u32) -> Vec<u8> {
    let mut bits = Bits::default();
    bits.put(0, 1); // no transform
    many_groups_image(&mut bits, width, height);
    let mut payload = vec![0x01];
    payload.extend(bits.finish());
    payload
}

/// Finding 3 in a still: a 640 x 128 VP8X whose VP8L has 65,536 groups (an 0.9 MB file).
/// Measured with 0.2.4: 281,905 / 282,258 / 282,698 KiB, and it decoded.
fn many_groups_still() -> Vec<u8> {
    lying_still(b"VP8L", &many_groups_vp8l(640, 128))
}

/// Finding 3 in an ANMF: a 64 x 64 frame whose VP8L has 65,536 groups. Measured with 0.2.4:
/// 281,522 / 281,778 / 281,138 KiB.
fn many_groups_frame() -> Vec<u8> {
    lying_frame(b"VP8L", &many_groups_vp8l(64, 64))
}

/// Finding 3 in a lossless ALPH chunk: a 64 x 64 frame, ALPH (65,536 groups) then VP8.
/// Measured with 0.2.4: 281,474 / 281,861 / 281,602 KiB.
fn many_groups_alpha() -> Vec<u8> {
    let mut anmf = anmf_header(64, 64);
    chunk(&mut anmf, b"ALPH", &many_groups_alph(64, 64));
    chunk(&mut anmf, b"VP8 ", &vp8(64, 64));
    let mut rest = Vec::new();
    chunk(&mut rest, b"ANMF", &anmf);
    let mut chunks = Vec::new();
    chunk(&mut chunks, b"VP8X", &vp8x(0x02 | 0x10, 640, 128));
    chunk(&mut chunks, b"ANIM", &[0, 0, 0, 0, 0, 0]);
    chunks.extend(rest);
    riff(&chunks)
}

/// The boolean entropy encoder of VP8 (RFC 6386 §7.3).
struct BoolEncoder {
    out: Vec<u8>,
    range: u32,
    bottom: u32,
    bit_count: i32,
}

impl BoolEncoder {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            range: 255,
            bottom: 0,
            bit_count: 24,
        }
    }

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
                // Carry into the bytes already written.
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

    fn finish(mut self) -> Vec<u8> {
        for _ in 0..32 {
            self.put(128, false);
        }
        self.out
    }
}

/// Finding 7: a 640 x 128 VP8 key frame (its size honest) whose first partition asks for 8
/// partitions, each of the seven partition sizes 0xFFFFFF. image-webp 0.2.4 allocated each
/// partition's buffer (16 MiB) before reading it. Measured with 0.2.4: 16,753 KiB on each
/// path.
fn huge_partitions() -> Vec<u8> {
    let mut header = BoolEncoder::new();
    header.literal(0, 1); // colour space
    header.literal(0, 1); // clamping type
    header.literal(0, 1); // no segmentation
    header.literal(0, 1); // filter type
    header.literal(0, 6); // loop filter level
    header.literal(0, 3); // sharpness
    header.literal(0, 1); // no loop filter deltas
    header.literal(3, 2); // 8 DCT partitions
    let first = header.finish();
    let size = u32::try_from(first.len()).expect("size");
    let mut payload = u24((size << 5) | 0x10).to_vec();
    payload.extend_from_slice(&[0x9d, 0x01, 0x2a]);
    payload.extend_from_slice(&640u16.to_le_bytes());
    payload.extend_from_slice(&128u16.to_le_bytes());
    payload.extend_from_slice(&first);
    for _ in 0..7 {
        payload.extend_from_slice(&[0xFF, 0xFF, 0xFF]);
    }
    payload.extend_from_slice(&[0; 256]);
    lying_still(b"VP8 ", &payload)
}

/// The ordinary path's bound for these 640 x 128 canvases: the decoder's budget (16 bytes per
/// canvas pixel and 4 MiB, `third_party/image-webp/PATCHES.md`), the output buffers and the
/// loader's own.
const ORDINARY_SMALL_LIMIT: usize = 16 * 1024 * 1024;

#[tokio::test(flavor = "current_thread")]
async fn decoder_disagreements_stay_bounded() {
    let _serial = SERIAL.lock().await;
    let media = MockServer::start().await;
    let layouts = [
        ("past_riff_still", past_riff_end_still()),
        ("past_riff_frame", past_riff_end_frame()),
        ("odd_anmf_step", odd_anmf_step()),
        ("groups_still", many_groups_still()),
        ("groups_frame", many_groups_frame()),
        ("groups_alpha", many_groups_alpha()),
        ("groups_distinct", distinct_groups_still()),
        ("partitions", huge_partitions()),
    ];
    let mut cases = Vec::new();
    for (name, body) in &layouts {
        assert!(
            u64::try_from(body.len()).expect("len")
                <= flaxative_platform::images::NAMEPLATE_MAX_BYTES,
            "{name} fits a banner body"
        );
        for (route, load) in [
            (format!("/media/nameplates/4/{name}.webp"), Load::Still),
            (format!("/media/nameplates/5/a_{name}.webp"), Load::Animated),
            (format!("/media/emojis/d_{name}.webp"), Load::Ordinary),
        ] {
            Mock::given(method("GET"))
                .and(path(route.as_str()))
                .respond_with(ResponseTemplate::new(200).set_body_raw(body.clone(), "image/webp"))
                .mount(&media)
                .await;
            cases.push((route, load));
        }
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let http = MediaHttp::new();
    http.set_media_hosts([&Url::parse(&format!("{}/media/", media.uri())).expect("url")]);
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    let mut over = Vec::new();
    for (route, load) in &cases {
        let target = Url::parse(&format!("{}{route}", media.uri())).expect("url");
        let (peak, result, limit) = match load {
            Load::Still | Load::Animated => {
                let kind = if matches!(load, Load::Still) {
                    RestrictedKind::NameplateStill
                } else {
                    RestrictedKind::NameplateAnimated
                };
                let (peak, result) = peak_of(cache.get_restricted(&target, kind)).await;
                (peak, result.map(|_| ()), BANNER_LIMIT)
            }
            Load::Ordinary => {
                let (peak, result) = peak_of(cache.get(&target)).await;
                (peak, result.map(|_| ()), ORDINARY_SMALL_LIMIT)
            }
        };
        let outcome = match &result {
            Ok(()) => "decoded".to_owned(),
            Err(error) => format!("refused ({error})"),
        };
        println!("{route} ({load:?}): peak {} KiB, {outcome}", peak / 1024);
        if peak >= limit {
            over.push(format!(
                "{route} ({load:?}): {outcome} at a peak of {} KiB",
                peak / 1024
            ));
        }
    }
    assert!(over.is_empty(), "over the bound: {over:#?}");
}

//! What the server-image decode paths allocate for the files of cosmetics re-check 3: the
//! hostile layouts of re-checks 1 to 3 built by independent builders (`independent_webp/`,
//! from RFC 9649 and RFC 6386), the honest corpus (`fixtures/media/webp/honest`, libwebp's
//! bitstreams; see its `generate.sh`), and mutations of both. A counting allocator records the
//! peak of live heap bytes while one decode runs; the measuring tests take [`MEASURING`] so no
//! other test of this binary allocates meanwhile.
//!
//! The measured peaks before and after each fix are in `docs/acceptance/member-cosmetics.md`
//! ("The patched WebP decoder, measured").

#[path = "independent_webp/builders.rs"]
mod builders;
#[path = "independent_webp/cases.rs"]
mod cases;
#[path = "independent_webp/fuzz.rs"]
mod fuzz;

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use flaxative_platform::decode_pool::Cost;
use flaxative_platform::images::{
    DECODE_POOL_BYTES, DecodeKind, ImageCacheError, decode_server_bytes, decode_server_image,
};
use flaxative_ui::images::{LoadedImage, RestrictedKind};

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

/// The hostile layouts (`cases::hostile_cases`, 97 files and 112 MB), built once for the
/// three tests that decode them: building them unoptimised took about 2.7 s each time. Built
/// under [`MEASURING`] (every caller holds it), before the caller starts measuring; the peaks
/// are counted from what is live when a measurement starts, so the kept files are not in them.
fn hostile_cases() -> &'static [(String, Vec<u8>)] {
    static CASES: std::sync::OnceLock<Vec<(String, Vec<u8>)>> = std::sync::OnceLock::new();
    CASES.get_or_init(cases::hostile_cases)
}

/// Held by every test that measures, so the peaks are one test's own.
static MEASURING: Mutex<()> = Mutex::new(());

fn measuring() -> std::sync::MutexGuard<'static, ()> {
    MEASURING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Bytes allocated at the peak of `work` beyond what was live when it started.
fn peak_of<T>(work: impl FnOnce() -> T) -> (usize, T) {
    let start = LIVE.load(Ordering::Relaxed);
    PEAK.store(start, Ordering::Relaxed);
    let result = work();
    (PEAK.load(Ordering::Relaxed).saturating_sub(start), result)
}

const MIB: usize = 1 << 20;

#[expect(clippy::cast_precision_loss, reason = "a measurement printed")]
fn mib(bytes: usize) -> f64 {
    bytes as f64 / MIB as f64
}

fn describe(result: &Result<LoadedImage, ImageCacheError>) -> String {
    match result {
        Ok(LoadedImage::Still(image)) => format!("Still {}x{}", image.width(), image.height()),
        Ok(LoadedImage::Animated(frames)) => format!(
            "Animated {} frames {}x{}",
            frames.len(),
            frames[0].image.width(),
            frames[0].image.height()
        ),
        Ok(LoadedImage::Svg(_)) => "Svg".to_owned(),
        Err(error) => format!("Err {error}"),
    }
}

/// The decode paths of server images: the ordinary one as each kind of picture, and the
/// member banner's two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Path {
    Ordinary(DecodeKind),
    BannerStill,
    BannerAnimated,
}

impl Path {
    const ALL: [Self; 9] = [
        Self::Ordinary(DecodeKind::Icon),
        Self::Ordinary(DecodeKind::Banner),
        Self::Ordinary(DecodeKind::Emoji),
        Self::Ordinary(DecodeKind::Badge),
        Self::Ordinary(DecodeKind::Boxed),
        Self::Ordinary(DecodeKind::Unsized),
        Self::Ordinary(DecodeKind::Original),
        Self::BannerStill,
        Self::BannerAnimated,
    ];

    /// The ordinary path as the largest kind ([`DecodeKind::Original`]), what
    /// `decode_server_bytes(.., None)` decodes as.
    const ORDINARY: Self = Self::Ordinary(DecodeKind::Original);

    fn decode(self, bytes: &[u8]) -> Result<LoadedImage, ImageCacheError> {
        match self {
            Self::Ordinary(DecodeKind::Original) => decode_server_bytes(bytes, None),
            Self::Ordinary(kind) => decode_server_image(bytes, kind),
            Self::BannerStill => decode_server_bytes(bytes, Some(RestrictedKind::NameplateStill)),
            Self::BannerAnimated => {
                decode_server_bytes(bytes, Some(RestrictedKind::NameplateAnimated))
            }
        }
    }

    /// The most one decode on this path may allocate: a banner's frames are at most 48 MiB
    /// (and a still at most 1 MiB); an ordinary decode what a picture of its kind's largest
    /// canvas reserves at most (an animated one without alpha), never more than the decode
    /// pool (finding 1 of re-check 3), and 1 MiB for the decoder object and bookkeeping.
    fn bound(self) -> usize {
        match self {
            Self::Ordinary(kind) => {
                let edge = kind.max_edge();
                let reserved = Cost::webp(edge, edge, false, true)
                    .total
                    .max(Cost::webp(edge, edge, true, true).total)
                    .min(DECODE_POOL_BYTES);
                usize::try_from(reserved).expect("a size") + MIB
            }
            Self::BannerStill | Self::BannerAnimated => 49 * MIB,
        }
    }
}

/// Every hostile layout on every path: no panic, and no decode over its path's bound.
/// Before re-check 3's fixes the ordinary path allocated 1,624.67 MiB for the 4.8 MB file of
/// 65,536 deep groups at 16383 x 5461, 1,283.62 MiB at 8192 x 8192, and 597 MiB for the
/// 40-byte VP8L and the 150 KB all-skip VP8 at 16383 x 5461, whatever the picture was for.
#[test]
fn hostile_layouts_stay_within_their_paths_bounds() {
    let _measuring = measuring();
    let mut over = Vec::new();
    for (name, bytes) in hostile_cases() {
        for path in Path::ALL {
            let (peak, result) = peak_of(|| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| path.decode(bytes)))
            });
            let result = result.unwrap_or_else(|_| panic!("{name} panicked on {path:?}"));
            println!(
                "{name} [{} B] {path:?}: peak {:.2} MiB, {}",
                bytes.len(),
                mib(peak),
                describe(&result)
            );
            if peak > path.bound() {
                over.push(format!("{name} on {path:?}: {:.2} MiB", mib(peak)));
            }
        }
    }
    assert!(over.is_empty(), "over their path's bound: {over:#?}");
}

/// The 4.8 MB budget-filling file (65,536 deep groups, 16383 x 5461, no alpha).
fn budget_filling_file() -> Vec<u8> {
    builders::riff(&builders::chunk(b"VP8L", &{
        let mut bits = builders::many_groups(16383, 5461, 5, 65536, 1, true, false);
        // The alpha-used bit (bit 36 of the stream: 8 + 14 + 14).
        bits[4] &= !(1 << 4);
        bits
    }))
}

/// The most the process may allocate while eight threads decode the hostile set at once:
/// the decode pool's 512 MiB, its inputs and the bookkeeping. Before re-check 3's fixes, eight
/// threads decoding the budget-filling file on the ordinary path took 6,488 MiB (four decodes
/// at once of 1.6 GB each).
const CONCURRENT_BOUND: usize = 700 * MIB;

#[test]
fn eight_threads_of_hostile_files_stay_under_the_bound() {
    let _measuring = measuring();
    let files: std::sync::Arc<Vec<Vec<u8>>> = std::sync::Arc::new(
        hostile_cases()
            .iter()
            .filter(|(name, _)| name.starts_with("f:"))
            .map(|(_, bytes)| bytes.clone())
            .chain(std::iter::once(budget_filling_file()))
            .collect(),
    );
    let start = LIVE.load(Ordering::Relaxed);
    PEAK.store(start, Ordering::Relaxed);
    let threads: Vec<_> = (0..8)
        .map(|thread| {
            let files = std::sync::Arc::clone(&files);
            std::thread::spawn(move || {
                for index in 0..files.len() {
                    let file = &files[(index + thread) % files.len()];
                    let _ = Path::ORDINARY.decode(file);
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().expect("a decode thread");
    }
    let peak = PEAK.load(Ordering::Relaxed).saturating_sub(start);
    println!(
        "8 threads x {} hostile files, ordinary path: process peak {:.2} MiB",
        files.len(),
        mib(peak)
    );
    let reserved = flaxative_platform::images::peak_reserved_bytes();
    println!(
        "   most reserved at once: {:.2} MiB",
        mib(usize::try_from(reserved).expect("a size"))
    );
    assert!(reserved <= DECODE_POOL_BYTES);
    assert!(
        peak <= CONCURRENT_BOUND,
        "process peak {:.2} MiB",
        mib(peak)
    );
}

/// `fixtures/media/webp/honest`.
fn honest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/media/webp/honest")
}

fn honest_files() -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(honest_dir())
        .expect("the honest corpus")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "webp"))
        .map(|path| {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            (name, std::fs::read(&path).expect("a fixture"))
        })
        .collect();
    files.sort();
    files
}

/// Every honest file decodes on every path whose canvas it fits (the ordinary path as each
/// kind whose largest edge it is within, the banner paths when it is at most 640 x 128),
/// each within its path's bound.
#[test]
fn honest_files_decode_on_their_paths() {
    let _measuring = measuring();
    let files = honest_files();
    assert!(files.len() >= 30, "the honest corpus is there");
    for (name, bytes) in files {
        let (width, height) = image_webp::WebPDecoder::new(Cursor::new(&bytes))
            .expect("a WebP")
            .dimensions();
        for path in Path::ALL {
            let fits = match path {
                Path::Ordinary(kind) => width.max(height) <= kind.max_edge(),
                Path::BannerStill | Path::BannerAnimated => width <= 640 && height <= 128,
            };
            if !fits {
                continue;
            }
            let (peak, result) = peak_of(|| path.decode(&bytes));
            println!(
                "{name} {path:?}: peak {:.2} MiB, {}",
                mib(peak),
                describe(&result)
            );
            assert!(result.is_ok(), "{name} on {path:?}: {}", describe(&result));
            assert!(
                peak <= path.bound(),
                "{name} on {path:?}: {:.2} MiB",
                mib(peak)
            );
        }
    }
}

/// The prefix codes, transforms and colour cache have a budget of their own, 1 byte per canvas
/// pixel and 4 MiB (finding 1 of re-check 3): a 4096 x 4096 VP8L whose meta image keeps 16,384
/// groups of deep codes (about 20 KiB each, 320 MiB in all) could fill the whole pixel budget
/// of 16 bytes per pixel before, 260 MiB from a 1.2 MB file.
#[test]
fn prefix_codes_have_a_budget_of_their_own() {
    let _measuring = measuring();
    let file = builders::riff(&builders::chunk(
        b"VP8L",
        &builders::many_groups(4096, 4096, 5, 65536, 1, true, false),
    ));
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(&file)).expect("a WebP");
    let mut buf = vec![0; decoder.output_buffer_size().expect("a size")];
    let (peak, result) = peak_of(|| decoder.read_image(&mut buf));
    println!(
        "4096^2 VP8L of 16,384 kept deep groups ({} B): call peak {:.2} MiB, {result:?}",
        file.len(),
        mib(peak)
    );
    assert!(matches!(
        result,
        Err(image_webp::DecodingError::MemoryLimitExceeded)
    ));
    // The codes' budget, and the canvas's RGBA buffer it may have taken first.
    assert!(
        peak <= 4096 * 4096 + 4 * MIB + 4096 * 4096 * 4 + MIB,
        "{:.2} MiB",
        mib(peak)
    );
}

/// An animation frame of `edge` x `edge` the shape of finding 2 of re-check 3 (lossy colour
/// with a lossless alpha plane), built rather than encoded: an all-skip VP8 key frame with a
/// token partition of 1.5 bytes per pixel (libwebp's q100 noise is about 1.1) after a uniform
/// lossless ALPH chunk; then a small second frame. The published decoder decodes it; before
/// the fix the patched one charged the last partition twice and kept the alpha's 4-byte decode
/// buffer charged, about 17.6 bytes per canvas pixel against its 16 plus 4 MiB.
fn lossy_alpha_animation(edge: u16) -> Vec<u8> {
    let frame = |edge: u16, token_bytes: usize| {
        let mut alph = vec![0x01];
        alph.extend(builders::alph_lossless_uniform(200));
        let mut sub = builders::chunk(b"ALPH", &alph);
        let mut vp8 = builders::Vp8::new(edge, edge);
        vp8.token_bytes = token_bytes;
        sub.extend(builders::vp8_chunk(&vp8));
        let edge = u32::from(edge);
        builders::anmf(0, 0, edge, edge, 100, 0, &sub)
    };
    let pixels = usize::from(edge) * usize::from(edge);
    builders::animation(
        builders::ALPHA,
        u32::from(edge),
        u32::from(edge),
        0,
        &[frame(edge, pixels * 3 / 2), frame(16, 64)],
    )
}

/// Finding 2 of re-check 3, always on: a 2048 x 2048 lossy-with-alpha frame decodes.
#[test]
fn a_large_lossy_alpha_frame_decodes() {
    let _measuring = measuring();
    let file = lossy_alpha_animation(2048);
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(&file)).expect("a WebP");
    let size = decoder.output_buffer_size().expect("a size");
    let mut buf = vec![0; size];
    let (peak, result) = peak_of(|| decoder.read_frame(&mut buf));
    println!(
        "2048^2 lossy-alpha frame: decoder peak {:.2} MiB, {result:?}",
        mib(peak)
    );
    result.expect("the frame decodes");
    // The live peak of such a frame is about 8 bytes per canvas pixel (re-check 3 measured
    // 8.0 for libwebp's own files once the second charge was removed).
    assert!(peak <= 2048 * 2048 * 9, "{:.2} MiB", mib(peak));
    let (peak, result) = peak_of(|| Path::ORDINARY.decode(&file));
    println!(
        "2048^2 lossy-alpha animation, ordinary path: {:.2} MiB, {}",
        mib(peak),
        describe(&result)
    );
    assert!(
        matches!(result, Ok(LoadedImage::Animated(_))),
        "{}",
        describe(&result)
    );
}

/// Finding 3 of re-check 3: a 64 x 64 VP8 with 30 MiB of token partition. The decoder read the
/// whole partition into an uncharged buffer (32 MiB) before it charged it against its 4.06 MiB
/// budget; now nothing over the budget is allocated.
#[test]
fn the_last_partition_is_charged_before_it_is_read() {
    let _measuring = measuring();
    let file = builders::riff(&builders::chunk(b"VP8 ", &{
        let mut vp8 = builders::Vp8::new(64, 64);
        vp8.token_bytes = 30 << 20;
        vp8.build()
    }));
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(&file)).expect("a WebP");
    let mut buf = vec![0; decoder.output_buffer_size().expect("a size")];
    let (peak, result) = peak_of(|| decoder.read_image(&mut buf));
    let budget = 64 * 64 * 16 + 4 * MIB;
    println!(
        "64^2 VP8 with a 30 MiB partition: call peak {:.2} MiB, {result:?}",
        mib(peak)
    );
    assert!(
        peak <= budget,
        "call peak {:.2} MiB over the budget",
        mib(peak)
    );
}

/// An honest 2-frame animation (as `webpmux -frame` builds it) whose first frame is libwebp's
/// q100 lossy encoding of `edge` x `edge` noise with a lossless alpha plane, made with ffmpeg.
fn large_honest_animation(edge: u32, dir: &std::path::Path) -> Vec<u8> {
    let still = dir.join(format!("still_{edge}.webp"));
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
        ])
        .arg(format!(
            "color=c=gray:s={edge}x{edge},noise=alls=100:allf=u"
        ))
        .args(["-frames:v", "1", "-vf"])
        .arg("format=rgba,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='128+127*sin(X/50)*cos(Y/50)'")
        .args(["-pix_fmt", "yuva420p", "-c:v", "libwebp", "-quality", "100"])
        .arg(&still)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success(), "ffmpeg made the still");
    let bytes = std::fs::read(&still).expect("the still");
    // Its ALPH and VP8 chunks, in a canvas-sized ANMF; then a small honest frame.
    let mut sub = Vec::new();
    let mut offset = 12;
    while offset + 8 <= bytes.len() {
        let tag = &bytes[offset..offset + 4];
        let size =
            u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().expect("4 bytes")) as usize;
        let end = offset + 8 + size + (size & 1);
        if tag == b"ALPH" || tag == b"VP8 " {
            sub.extend_from_slice(&bytes[offset..end.min(bytes.len())]);
        }
        offset = end;
    }
    let small =
        std::fs::read(honest_dir().join("testsrc2_64x64_q75alpha.webp")).expect("a fixture");
    let mut small_sub = Vec::new();
    let mut offset = 12;
    while offset + 8 <= small.len() {
        let tag = &small[offset..offset + 4];
        let size =
            u32::from_le_bytes(small[offset + 4..offset + 8].try_into().expect("4 bytes")) as usize;
        let end = offset + 8 + size + (size & 1);
        if tag == b"ALPH" || tag == b"VP8 " {
            small_sub.extend_from_slice(&small[offset..end.min(small.len())]);
        }
        offset = end;
    }
    builders::animation(
        builders::ALPHA,
        edge,
        edge,
        0,
        &[
            builders::anmf(0, 0, edge, edge, 100, 0, &sub),
            builders::anmf(32, 32, 64, 64, 100, 0, &small_sub),
        ],
    )
}

/// Finding 2 of re-check 3 with libwebp's own files: 2-frame animations of q100 noise with
/// alpha at 3072 x 3072 (10.3 MB) and 4096 x 4096 (18.2 MB), refused before the fix
/// (`frame 0: MemoryLimitExceeded`). They take ffmpeg and a few seconds, so they run only with
/// `FLUXER_WEBP_LARGE_HONEST=1`:
///
/// `FLUXER_WEBP_LARGE_HONEST=1 cargo test -p flaxative-platform --test webp_decode_bounds -- --ignored large_honest`
#[test]
#[ignore = "needs ffmpeg with libwebp and FLUXER_WEBP_LARGE_HONEST=1"]
fn large_honest_lossy_alpha_animations_decode() {
    if std::env::var_os("FLUXER_WEBP_LARGE_HONEST").is_none() {
        println!("FLUXER_WEBP_LARGE_HONEST is not set: skipped");
        return;
    }
    let _measuring = measuring();
    let dir = tempfile::tempdir().expect("a temporary directory");
    for edge in [3072_u32, 4096] {
        let file = large_honest_animation(edge, dir.path());
        let mut decoder = image_webp::WebPDecoder::new(Cursor::new(&file)).expect("a WebP");
        let mut buf = vec![0; decoder.output_buffer_size().expect("a size")];
        let mut worst = 0;
        for frame in 0..2 {
            let (peak, result) = peak_of(|| decoder.read_frame(&mut buf));
            worst = worst.max(peak);
            result.unwrap_or_else(|error| panic!("{edge}^2 frame {frame}: {error:?}"));
        }
        let pixels = usize::try_from(edge * edge).expect("pixels");
        #[expect(clippy::cast_precision_loss, reason = "a measurement printed")]
        let per_pixel = worst as f64 / pixels as f64;
        println!(
            "{edge}^2 q100 lossy-alpha animation ({} B): decoder peak {:.2} MiB, {per_pixel:.2} B/px",
            file.len(),
            mib(worst)
        );
        assert!(worst <= pixels * 9, "{per_pixel:.2} B/px");
        let (peak, result) = peak_of(|| Path::ORDINARY.decode(&file));
        println!(
            "   ordinary path: {:.2} MiB, {}",
            mib(peak),
            describe(&result)
        );
        assert!(result.is_ok(), "{}", describe(&result));
    }
}

/// Mutations of the honest corpus and of the hostile layouts of at most 64 KiB through the
/// three paths: no panic, no decode over its path's bound. 1,500 mutations by default;
/// re-check 3 ran 30,000 (seed 7046029254386353131, 0 panics, worst 393 MiB):
///
/// `FLUXER_WEBP_FUZZ_ITERS=30000 FLUXER_WEBP_FUZZ_SEED=7046029254386353131 cargo test -p flaxative-platform --test webp_decode_bounds mutations`
#[test]
fn mutations_never_panic_nor_pass_their_bounds() {
    let _measuring = measuring();
    let seed: u64 = std::env::var("FLUXER_WEBP_FUZZ_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or(7_046_029_254_386_353_131);
    let iterations: usize = std::env::var("FLUXER_WEBP_FUZZ_ITERS")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(1500);
    let mut corpus: Vec<Vec<u8>> = honest_files()
        .into_iter()
        .map(|(_, bytes)| bytes)
        .filter(|bytes| bytes.len() <= 65536)
        .collect();
    corpus.extend(
        hostile_cases()
            .iter()
            .filter(|(name, bytes)| bytes.len() <= 65536 && !name.starts_with("f:"))
            .map(|(_, bytes)| bytes.clone()),
    );
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut rng = fuzz::Rng(seed | 1);
    let (mut panics, mut decoded, mut worst) = (0, 0, 0);
    let mut over = Vec::new();
    for iteration in 0..iterations {
        let source = &corpus[rng.below(corpus.len())];
        let mutated = fuzz::mutate(&mut rng, source);
        let path = Path::ALL[rng.below(Path::ALL.len())];
        let (peak, result) = peak_of(|| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| path.decode(&mutated)))
        });
        worst = worst.max(peak);
        if peak > path.bound() {
            over.push(iteration);
        }
        match result {
            Err(_) => panics += 1,
            Ok(Ok(_)) => decoded += 1,
            Ok(Err(_)) => {}
        }
    }
    std::panic::set_hook(hook);
    println!(
        "seed {seed}: {iterations} mutations of {} files, {decoded} decoded, {panics} panics, worst peak {:.2} MiB",
        corpus.len(),
        mib(worst)
    );
    assert_eq!(panics, 0, "panics");
    assert!(
        over.is_empty(),
        "over their path's bound: iterations {over:?}"
    );
}

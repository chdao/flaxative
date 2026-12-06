//! A deterministic fuzz of the WebP decode (cosmetics re-check 2): the real encoders' files of
//! `fixtures/media/webp`, mutated a few thousand times from a fixed seed (bit flips, chunk size
//! fields set to edge values, chunks duplicated, files truncated), decoded on the ordinary path
//! and as both kinds of banner. No decode may panic, nor allocate more than the patched
//! decoder's budget for the canvas the mutated file declares (16 bytes per pixel and 4 MiB,
//! `third_party/image-webp/PATCHES.md`) plus the output buffers the loader keeps.
//!
//! A counting allocator records the peak of live heap bytes during each decode; this binary has
//! one test, so nothing else allocates meanwhile.

use std::alloc::{GlobalAlloc, Layout, System};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicUsize, Ordering};

use flaxative_platform::images::decode_server_bytes;
use flaxative_ui::images::RestrictedKind;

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

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/media/webp");

/// A xorshift64* generator: the same sequence on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(bound.max(1)).expect("bound")).expect("index")
    }
}

/// The offsets of the chunk headers of `file` (top level, and inside each ANMF).
fn chunk_offsets(file: &[u8]) -> Vec<usize> {
    fn walk(file: &[u8], mut at: usize, end: usize, out: &mut Vec<usize>) {
        while at + 8 <= end {
            out.push(at);
            let size = u32::from_le_bytes(file[at + 4..at + 8].try_into().expect("size"));
            let size = usize::try_from(size).expect("size");
            if &file[at..at + 4] == b"ANMF" && at + 24 <= end {
                walk(file, at + 24, (at + 8 + size).min(end), out);
            }
            at = at + 8 + size + size % 2;
        }
    }
    let mut out = Vec::new();
    walk(file, 12, file.len(), &mut out);
    out
}

/// One mutation of `file`, described.
fn mutate(rng: &mut Rng, file: &[u8]) -> (Vec<u8>, String) {
    let mut out = file.to_vec();
    let chunks = chunk_offsets(file);
    match rng.below(6) {
        0 => {
            let flips = 1 + rng.below(4);
            for _ in 0..flips {
                let at = rng.below(out.len());
                out[at] ^= 1 << rng.below(8);
            }
            (out, format!("{flips} bit flips"))
        }
        1 | 2 => {
            // A size field: a chunk's, or the RIFF's.
            let at = if chunks.is_empty() || rng.below(4) == 0 {
                4
            } else {
                chunks[rng.below(chunks.len())] + 4
            };
            let old = u32::from_le_bytes(out[at..at + 4].try_into().expect("size"));
            let value = match rng.below(8) {
                0 => 0,
                1 => 1,
                2 => old + 1,
                3 => old.saturating_sub(1),
                4 => u32::MAX,
                5 => 0x0800_0000,
                6 => old.wrapping_mul(2),
                _ => u32::try_from(rng.next() & 0xFFFF).expect("small"),
            };
            out[at..at + 4].copy_from_slice(&value.to_le_bytes());
            (out, format!("size at {at}: {old} -> {value}"))
        }
        3 if !chunks.is_empty() => {
            // A chunk (with its header) duplicated right after itself, the RIFF size grown.
            let at = chunks[rng.below(chunks.len())];
            let size = u32::from_le_bytes(file[at + 4..at + 8].try_into().expect("size"));
            let end = (at + 8 + usize::try_from(size).expect("size")).min(file.len());
            let copy = file[at..end].to_vec();
            out.splice(end..end, copy);
            let riff = u32::try_from(out.len() - 8).expect("riff");
            out[4..8].copy_from_slice(&riff.to_le_bytes());
            (out, format!("chunk at {at} duplicated"))
        }
        4 => {
            let keep = 12 + rng.below(out.len() - 12);
            out.truncate(keep);
            (out, format!("truncated to {keep}"))
        }
        _ => {
            // A canvas, frame or bitstream size byte set to an edge value.
            let at = rng.below(out.len());
            let value = [0x00, 0x01, 0x3f, 0x7f, 0xff][rng.below(5)];
            out[at] = value;
            (out, format!("byte {at} = {value:#x}"))
        }
    }
}

/// The canvas `file` declares (VP8X, or a simple file's bitstream), as the decoder reads it;
/// zero when it declares none.
fn declared_pixels(file: &[u8]) -> usize {
    let get = |at: usize| usize::from(*file.get(at).unwrap_or(&0));
    let tag = file.get(12..16);
    let (width, height) = match tag {
        Some(b"VP8X") => (
            1 + (get(24) | get(25) << 8 | get(26) << 16),
            1 + (get(27) | get(28) << 8 | get(29) << 16),
        ),
        Some(b"VP8 ") => (
            (get(26) | get(27) << 8) & 0x3FFF,
            (get(28) | get(29) << 8) & 0x3FFF,
        ),
        Some(b"VP8L") => {
            let header = get(21) | get(22) << 8 | get(23) << 16 | get(24) << 24;
            ((header & 0x3FFF) + 1, ((header >> 14) & 0x3FFF) + 1)
        }
        _ => (0, 0),
    };
    width * height
}

#[test]
fn mutated_webp_files_never_panic_nor_exceed_the_budget() {
    let fixtures = [
        "lossy.webp",
        "animated_alpha.webp",
        "animated_lossless.webp",
    ]
    .map(|name| std::fs::read(format!("{FIXTURES}/{name}")).expect("fixture"));
    let mut rng = Rng(0x5eed_cafe_f00d_0001);
    let mut over = Vec::new();
    let mut decoded = 0;
    let mut largest = 0;
    for iteration in 0..3000 {
        let source = iteration % fixtures.len();
        let (file, how) = mutate(&mut rng, &fixtures[source]);
        let pixels = declared_pixels(&file);
        // The decoder's budget, the canvas-sized buffers the loader keeps around one decode
        // (the output, its RGBA copy, the animation's frames: fixtures of at most 4 frames),
        // and the input.
        let bound = 16 * pixels + (4 << 20) + 6 * 4 * pixels + 2 * file.len();
        for kind in [
            None,
            Some(RestrictedKind::NameplateStill),
            Some(RestrictedKind::NameplateAnimated),
        ] {
            let start = LIVE.load(Ordering::Relaxed);
            PEAK.store(start, Ordering::Relaxed);
            let result =
                std::panic::catch_unwind(AssertUnwindSafe(|| decode_server_bytes(&file, kind)));
            let peak = PEAK.load(Ordering::Relaxed).saturating_sub(start);
            largest = largest.max(peak);
            match result {
                Err(_) => over.push(format!("#{iteration} ({how}) as {kind:?}: panicked")),
                Ok(Ok(_)) => decoded += 1,
                Ok(Err(_)) => {}
            }
            if peak > bound {
                over.push(format!(
                    "#{iteration} ({how}) as {kind:?}: {} KiB, over {} KiB",
                    peak / 1024,
                    bound / 1024
                ));
            }
        }
    }
    println!(
        "{decoded} decodes succeeded; the largest peak was {} KiB",
        largest / 1024
    );
    assert!(over.is_empty(), "{over:#?}");
}

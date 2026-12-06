//! Prints `name frames digest` for every `.webp` in the directory given, decoded by the
//! published image-webp 0.2.4: every frame of an animation (`read_frame`), else the picture
//! (`read_image`). The digest is FNV-1a 64 over the frames' bytes in order, each frame's
//! length first (as little-endian u64), the same as `fluxer_tests::pixel_digest`.

use std::io::Cursor;

fn fnv(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn main() {
    let dir = std::env::args().nth(1).expect("usage: webp-published-digests DIR");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("read the directory")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "webp"))
        .collect();
    files.sort();
    for path in files {
        let bytes = std::fs::read(&path).expect("read a file");
        let mut decoder = image_webp::WebPDecoder::new(Cursor::new(&bytes)).expect("a WebP");
        let size = decoder.output_buffer_size().expect("a sane size");
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        let mut frames = 0;
        if decoder.is_animated() {
            for _ in 0..decoder.num_frames() {
                let mut buf = vec![0; size];
                decoder.read_frame(&mut buf).expect("a frame");
                fnv(&mut hash, &(buf.len() as u64).to_le_bytes());
                fnv(&mut hash, &buf);
                frames += 1;
            }
        } else {
            let mut buf = vec![0; size];
            decoder.read_image(&mut buf).expect("a picture");
            fnv(&mut hash, &(buf.len() as u64).to_le_bytes());
            fnv(&mut hash, &buf);
            frames = 1;
        }
        let name = path.file_name().expect("a name").to_string_lossy();
        println!("{name} {frames} {hash:016x}");
    }
}

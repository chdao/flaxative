//! Writes frames of the [`TestPattern`] as raw I420 (`yuv420p`) to standard output, the input
//! of `tools/h264-fixtures/make.sh`, which encodes them with real H.264 encoders for the
//! stream checks of `flaxative-voice` (`h264_check`, #229).
//!
//! ```text
//! cargo run -q -p flaxative-video --example pattern_yuv -- 640 360 6 > pattern.yuv
//! ```
//!
//! With `camera` after the frame count it writes the camera look ([`TestPattern::camera`]),
//! from which the MJPEG fixtures of `tests/camera_formats.rs` are made (see the README).

use std::io::Write;

use flaxative_video::FrameData;
use flaxative_video::pattern::TestPattern;

fn main() {
    let usage = "usage: pattern_yuv <width> <height> <frames> [camera]";
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize| -> u32 { args.get(i).and_then(|a| a.parse().ok()).expect(usage) };
    let (width, height, frames) = (number(0), number(1), number(2));
    let pattern = match args.get(3).map(String::as_str) {
        None => TestPattern::new(width, height),
        Some("camera") => TestPattern::camera(width, height),
        Some(_) => panic!("{usage}"),
    };
    let mut out = std::io::stdout().lock();
    for n in 0..frames {
        let frame = pattern.frame(n);
        let FrameData::I420 { y, u, v, strides } = &frame.data else {
            unreachable!("the pattern is I420");
        };
        let (cw, ch) = (width.div_ceil(2) as usize, height.div_ceil(2) as usize);
        for row in 0..height as usize {
            let start = row * strides[0] as usize;
            out.write_all(&y[start..start + width as usize]).unwrap();
        }
        for (plane, stride) in [(u, strides[1]), (v, strides[2])] {
            for row in 0..ch {
                let start = row * stride as usize;
                out.write_all(&plane[start..start + cw]).unwrap();
            }
        }
    }
}

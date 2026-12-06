// fluxer-native patch (PATCHES.md, #366): the NVENC -> NVDEC H.264 loopback of
// `include/livekit/nvdec_loopback.h`, and the tests of the NVIDIA H.264 decoder that use it.

#[cxx::bridge(namespace = "livekit_ffi")]
pub mod ffi {
    /// `frames` frames of `width` × `height`; the encoder starts again (IDR) at each step.
    #[derive(Debug, Clone, Copy)]
    pub struct LoopbackStep {
        pub width: u32,
        pub height: u32,
        pub frames: u32,
    }

    /// One frame the decoder handed over.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct LoopbackFrame {
        /// The access unit being decoded when the frame came out.
        pub input: u32,
        pub rtp_timestamp: u32,
        pub width: u32,
        pub height: u32,
        /// The frame number read from the picture; -1 when unreadable.
        pub counter: i32,
    }

    #[derive(Debug)]
    pub struct LoopbackTrace {
        /// False when this build or this machine has no NVIDIA codecs.
        pub available: bool,
        /// Access units NVENC produced (one per frame).
        pub encoded: u32,
        /// What `Decode` returned for each access unit.
        pub decode_results: Vec<i32>,
        pub frames: Vec<LoopbackFrame>,
        /// Pictures NVDEC reported as decoded with an error.
        pub decode_errors: u32,
    }

    unsafe extern "C++" {
        include!("livekit/nvdec_loopback.h");

        /// `codec`: "H264" (Constrained Baseline, what the NVENC factory offers), "H264High"
        /// (High profile, as browsers send) or "H265".
        fn nvdec_loopback_for_test(codec: &str, steps: Vec<LoopbackStep>) -> LoopbackTrace;
    }
}

#[cfg(test)]
mod tests {
    use super::ffi::{nvdec_loopback_for_test, LoopbackFrame, LoopbackStep};

    const RTP_TICKS_PER_FRAME: u32 = 90_000 / 30;

    /// Runs only with `FLUXER_HW_DECODER_TESTS=1`, on a machine with an NVIDIA GPU, in a
    /// build with the NVIDIA codecs (`CUDA_HOME`).
    fn enabled() -> bool {
        let on = std::env::var_os("FLUXER_HW_DECODER_TESTS").is_some_and(|v| v == "1");
        if !on {
            eprintln!("skipped: set FLUXER_HW_DECODER_TESTS=1 on a machine with an NVIDIA GPU");
        }
        on
    }

    fn step(width: u32, height: u32, frames: u32) -> LoopbackStep {
        LoopbackStep { width, height, frames }
    }

    /// Every access unit comes out of its own `Decode` as one frame: the right picture, at
    /// its own RTP timestamp and size, without a decode error; also across size changes
    /// (#366: each frame came out one call late, under the previous frame's timestamp, and
    /// the first one twice).
    fn hands_over_each_frame_once_and_at_once(codec: &str) {
        if !enabled() {
            return;
        }
        let steps = [step(1280, 720, 90), step(960, 540, 60), step(1280, 720, 30)];
        let trace = nvdec_loopback_for_test(codec, steps.to_vec());
        assert!(trace.available, "no NVENC/NVDEC: build with CUDA_HOME on an NVIDIA machine");
        let total: u32 = steps.iter().map(|s| s.frames).sum();
        assert_eq!(trace.encoded, total, "{codec}: NVENC encoded one access unit per frame");
        assert!(
            trace.decode_results.iter().all(|&r| r == 0),
            "{codec}: {:?}",
            trace.decode_results
        );
        let mut expected = Vec::new();
        let mut n = 0;
        for s in &steps {
            for _ in 0..s.frames {
                expected.push(LoopbackFrame {
                    input: n,
                    rtp_timestamp: n * RTP_TICKS_PER_FRAME,
                    width: s.width,
                    height: s.height,
                    counter: n as i32,
                });
                n += 1;
            }
        }
        // "in 3: #2 @2 1280x720": frame 2 (RTP timestamp of frame 2) out of the 4th `Decode`.
        let show = |f: &LoopbackFrame| {
            format!(
                "in {}: #{} @{} {}x{}",
                f.input,
                f.counter,
                f.rtp_timestamp / RTP_TICKS_PER_FRAME,
                f.width,
                f.height
            )
        };
        let wrong: Vec<_> = trace
            .frames
            .iter()
            .zip(&expected)
            .filter(|(got, want)| got != want)
            .take(8)
            .map(|(got, want)| format!("{} (expected {})", show(got), show(want)))
            .collect();
        assert!(
            wrong.is_empty() && trace.frames.len() == expected.len(),
            "{codec}: {} frames for {} access units, {} decode errors; first differences: \
             {wrong:#?}",
            trace.frames.len(),
            expected.len(),
            trace.decode_errors,
        );
        assert_eq!(trace.decode_errors, 0, "{codec}: NVDEC reported decode errors");
    }

    #[test]
    fn nvdec_h264_hands_over_each_frame_once_and_at_once() {
        hands_over_each_frame_once_and_at_once("H264");
    }

    #[test]
    fn nvdec_h264_high_profile_hands_over_each_frame_once_and_at_once() {
        hands_over_each_frame_once_and_at_once("H264High");
    }

    #[test]
    fn nvdec_h265_hands_over_each_frame_once_and_at_once() {
        hands_over_each_frame_once_and_at_once("H265");
    }
}

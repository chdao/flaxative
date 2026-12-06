// Copyright 2025 LiveKit, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::any::Any;

use crate::impl_thread_safety;

#[cxx::bridge(namespace = "livekit_ffi")]
pub mod ffi {
    extern "C++" {
        include!("livekit/webrtc.h");
        include!("livekit/rtp_parameters.h");
        include!("livekit/media_stream.h");

        type MediaType = crate::webrtc::ffi::MediaType;
        type VideoEncoderBackend = crate::webrtc::ffi::VideoEncoderBackend;
        type RtpEncodingParameters = crate::rtp_parameters::ffi::RtpEncodingParameters;
        type RtpParameters = crate::rtp_parameters::ffi::RtpParameters;
        type MediaStreamTrack = crate::media_stream::ffi::MediaStreamTrack;
    }

    unsafe extern "C++" {
        include!("livekit/rtp_sender.h");

        type RtpSender;

        fn set_track(self: &RtpSender, track: SharedPtr<MediaStreamTrack>) -> bool;
        fn track(self: &RtpSender) -> SharedPtr<MediaStreamTrack>;
        fn get_stats(
            self: &RtpSender,
            ctx: Box<SenderContext>,
            on_stats: fn(ctx: Box<SenderContext>, json: String),
        );
        fn ssrc(self: &RtpSender) -> u32;
        fn media_type(self: &RtpSender) -> MediaType;
        fn id(self: &RtpSender) -> String;
        fn stream_ids(self: &RtpSender) -> Vec<String>;
        fn set_streams(self: &RtpSender, stream_ids: &Vec<String>);
        fn init_send_encodings(self: &RtpSender) -> Vec<RtpEncodingParameters>;
        fn get_parameters(self: &RtpSender) -> RtpParameters;
        fn set_parameters(self: &RtpSender, parameters: RtpParameters) -> Result<()>;
        fn set_video_encoder_backend(self: &RtpSender, backend: VideoEncoderBackend);

        fn _shared_rtp_sender() -> SharedPtr<RtpSender>;
    }

    extern "Rust" {
        type SenderContext;
    }
}

#[repr(transparent)]
pub struct SenderContext(pub Box<dyn Any + Send>);

impl_thread_safety!(ffi::RtpSender, Send + Sync);

// fluxer-native patch (PATCHES.md, #764).
#[cfg(test)]
mod tests {
    #[cxx::bridge(namespace = "livekit_ffi")]
    pub mod ffi_tests {
        unsafe extern "C++" {
            include!("livekit/rtp_sender.h");

            /// `backend` by its name in the SDP parameter (`hardware`, `nvenc`, …).
            fn encoder_selector_trace_for_test(backend: &str) -> String;

            /// `steps`: `nvenc` / `vaapi:<node>`; `encoders`: `<backend>=<CODEC>+<CODEC>`.
            fn ordered_selector_trace_for_test(
                steps: Vec<String>,
                encoders: Vec<String>,
                codec: &str,
            ) -> String;
        }
    }

    fn ordered(steps: &[&str], codec: &str) -> String {
        ffi_tests::ordered_selector_trace_for_test(
            steps.iter().map(|step| (*step).to_owned()).collect(),
            vec!["nvenc=H264+H265+AV1".to_owned(), "vaapi=H264".to_owned()],
            codec,
        )
    }

    /// fluxer-native patch (PATCHES.md, #857): "auto" and "hardware" walk the hardware
    /// encoders in the application's order, then the software encoder, then give up (the
    /// next negotiated codec). The first one is created untagged, in the same order.
    #[test]
    fn ordered_selector_walks_hardware_then_software() {
        assert_eq!(
            ordered(&["vaapi:/dev/dri/renderD129", "nvenc"], "H264"),
            "broken:nvenc broken:software broken:none broken:none",
        );
        assert_eq!(
            ordered(&["nvenc", "vaapi:/dev/dri/renderD129"], "H264"),
            "broken:vaapi@/dev/dri/renderD129 broken:software broken:none broken:none",
        );
        // One GPU (a forced one): straight to software.
        assert_eq!(
            ordered(&["vaapi:/dev/dri/renderD129"], "H264"),
            "broken:software broken:none broken:none broken:none",
        );
    }

    /// Encoders that do not encode the codec are skipped: AV1 only on NVENC here.
    #[test]
    fn ordered_selector_skips_encoders_without_the_codec() {
        assert_eq!(
            ordered(&["vaapi:/dev/dri/renderD129", "nvenc"], "AV1"),
            "broken:software broken:none broken:none broken:none",
        );
        // VP8 has no hardware encoder: the first encoder is software already.
        assert_eq!(
            ordered(&["nvenc", "vaapi:/dev/dri/renderD129"], "VP8"),
            "broken:none broken:none broken:none broken:none",
        );
    }

    /// No hardware encoder in the order: software, as for "Software".
    #[test]
    fn ordered_selector_without_hardware_is_software() {
        assert_eq!(ordered(&[], "H264"), "broken:none broken:none broken:none broken:none");
    }

    /// A hardware backend that breaks once it is asked for explicitly gives way to software
    /// for good: the sender would otherwise ask for the broken encoder again and send nothing.
    #[test]
    fn fixed_selector_falls_back_from_broken_hardware() {
        for name in ["hardware", "nvenc", "vaapi", "videotoolbox"] {
            assert_eq!(
                ffi_tests::encoder_selector_trace_for_test(name),
                format!("broken:{name} broken:software bitrate:none resolution:none broken:none"),
            );
        }
    }

    /// Pre-encoded pass-through stays a hard requirement, as upstream has it.
    #[test]
    fn fixed_selector_keeps_asking_for_pre_encoded() {
        assert_eq!(
            ffi_tests::encoder_selector_trace_for_test("preencoded"),
            "broken:preencoded broken:preencoded bitrate:none resolution:none broken:preencoded",
        );
    }
}

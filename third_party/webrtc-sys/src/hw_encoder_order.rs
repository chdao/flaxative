// fluxer-native patch (PATCHES.md, #857): the order in which a sender tries the hardware
// encoders of this machine (`include/livekit/hw_encoder_order.h`), and what it needs to
// decide it: whether NVENC works, which VAAPI driver encodes H.264 on a render node.

#[cxx::bridge(namespace = "livekit_ffi")]
pub mod ffi {
    unsafe extern "C++" {
        include!("livekit/hw_encoder_order.h");

        /// Sets the order for the senders created from now on: each entry `nvenc` or
        /// `vaapi:<render node>`. An empty list means no hardware encoder (software only).
        fn set_hardware_encoder_order(steps: Vec<String>);
        /// Back to the encoder factory's own order (NVENC, then VAAPI).
        fn clear_hardware_encoder_order();
        /// Whether this build has NVENC and an NVIDIA GPU with CUDA is there.
        fn nvenc_encoder_available() -> bool;
        /// The VAAPI driver that encodes H.264 on `render_node` (`/dev/dri/renderD129`):
        /// the default one (`LIBVA_DRIVER_NAME` or libva's choice), else the one of the
        /// node's kernel driver (`amdgpu`: radeonsi; `i915`, `xe`: iHD, then i965). Empty
        /// when none does or the build has no VAAPI.
        fn vaapi_h264_encoder_driver(render_node: &str) -> String;
    }
}

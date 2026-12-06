// fluxer-native patch (PATCHES.md, #589): DMA-BUF or MemFd buffers for libwebrtc's PipeWire
// screen capturer (`include/livekit/pipewire_capture.h`).

#[cxx::bridge(namespace = "livekit_ffi")]
pub mod ffi {
    unsafe extern "C++" {
        include!("livekit/pipewire_capture.h");

        /// Whether the desktop capturers created from now on may take DMA-BUF buffers from the
        /// compositor (`true`, libwebrtc's default) or MemFd buffers only (`false`).
        fn set_pipewire_dmabuf(allow: bool);
        /// The current choice.
        fn pipewire_dmabuf() -> bool;
    }
}

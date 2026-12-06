// fluxer-native patch (PATCHES.md, #857): the order in which a sender whose
// backend is "auto" or "hardware" tries the hardware encoders of this machine,
// and which VAAPI device each one uses. The application decides the order
// (which GPU drives the display, discrete before integrated, a GPU the user
// picked) and sets it before it publishes; the encoder factory creates the
// first encoder from it and the sender's encoder selector walks it when an
// encoder breaks, ending with the software encoder.

#pragma once

#include <optional>
#include <string>
#include <vector>

#include "rust/cxx.h"

namespace livekit_ffi {

// One hardware encoder to try: `backend` is "nvenc" or "vaapi"; `device` is
// the VAAPI render node ("/dev/dri/renderD129"), empty for NVENC.
struct HardwareEncoderStep {
  std::string backend;
  std::string device;

  bool operator==(const HardwareEncoderStep& other) const {
    return backend == other.backend && device == other.device;
  }
};

// The SDP parameter that carries a VAAPI encoder's render node through the
// encoder factory, next to `x-livekit-video-encoder-backend`.
inline constexpr char kVaapiDeviceParameter[] = "x-fluxer-vaapi-device";

// "nvenc" or "vaapi:<render node>" as a step; nullopt for anything else.
std::optional<HardwareEncoderStep> ParseHardwareEncoderStep(
    const std::string& text);

// The order the application set, or nullopt when it set none (then the
// factory's own order applies: NVENC, then VAAPI on the first render node
// that encodes H.264).
std::optional<std::vector<HardwareEncoderStep>> HardwareEncoderOrder();

// The hardware encoders, in the factory's order, with the codecs each
// encodes (upper-case SDP names), as the factory found them. Filled when the
// factory is made; the selector uses it when no order was set and to skip
// encoders that cannot encode a codec.
struct HardwareEncoderCodecs {
  std::string backend;
  std::vector<std::string> codecs;
};
void SetFactoryHardwareEncoders(std::vector<HardwareEncoderCodecs> encoders);
std::vector<HardwareEncoderCodecs> FactoryHardwareEncoders();

// --- cxx (src/hw_encoder_order.rs) ---

// Sets the order: each entry "nvenc" or "vaapi:<render node>"; unknown
// entries are ignored. An empty list means: no hardware encoder.
void set_hardware_encoder_order(rust::Vec<rust::String> steps);
// Back to the factory's own order.
void clear_hardware_encoder_order();
// Whether this build has NVENC and an NVIDIA GPU with CUDA is there.
bool nvenc_encoder_available();
// The VAAPI driver that encodes H.264 on `render_node` (after the default
// driver, the one that belongs to the node's kernel driver is tried), or ""
// when none does or this build has no VAAPI.
rust::String vaapi_h264_encoder_driver(rust::Str render_node);

}  // namespace livekit_ffi

// fluxer-native patch (PATCHES.md, #366): an NVENC -> NVDEC loopback (H.264,
// H.265) for tests, without a peer connection: what the NVIDIA decoder hands
// to WebRTC for each access unit the NVIDIA encoder produced.

#pragma once

#include <cstdint>

#include "rust/cxx.h"

namespace livekit_ffi {

struct LoopbackStep;
struct LoopbackTrace;

// Encodes `steps` in `codec` ("H264", "H264High": the High profile, or
// "H265") with NVENC (each step a size
// and a number of frames; the encoder starts again at every step, as WebRTC
// does when the size changes, so each step begins with an IDR frame) and
// decodes every access unit at once with one NVDEC decoder of that codec.
// Frame `n` carries `n` in sixteen bars along its top. `available` is false
// when the build or the machine has no NVIDIA codecs.
LoopbackTrace nvdec_loopback_for_test(rust::Str codec,
                                      rust::Vec<LoopbackStep> steps);

}  // namespace livekit_ffi

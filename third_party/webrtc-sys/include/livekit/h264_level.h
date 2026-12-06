// fluxer-native patch (PATCHES.md): the H.264 level a hardware encoder is
// configured with, chosen from the stream instead of copied from the SDP.

#ifndef LIVEKIT_H264_LEVEL_H
#define LIVEKIT_H264_LEVEL_H

#include <cmath>
#include <cstdint>

namespace livekit_ffi {

// One row of Table A-1 of ITU-T H.264 (level limits). `level_idc` is the
// value of the SPS field (3.1 is 31); level 1b is left out, it has no
// level_idc of its own in the Baseline profile.
struct H264LevelLimits {
  uint8_t level_idc;
  // MaxMBPS: macroblocks per second.
  uint64_t max_mbps;
  // MaxFS: macroblocks per frame.
  uint64_t max_fs;
  // MaxBR, in units of cpbBrVclFactor bits per second (1000 for the
  // Baseline, Constrained Baseline and Main profiles, 1250 for High).
  uint64_t max_br;
};

inline constexpr H264LevelLimits kH264LevelLimits[] = {
    {10, 1485, 99, 64},           {11, 3000, 396, 192},
    {12, 6000, 396, 384},         {13, 11880, 396, 768},
    {20, 11880, 396, 2000},       {21, 19800, 792, 4000},
    {22, 20250, 1620, 4000},      {30, 40500, 1620, 10000},
    {31, 108000, 3600, 14000},    {32, 216000, 5120, 20000},
    {40, 245760, 8192, 20000},    {41, 245760, 8192, 50000},
    {42, 522240, 8704, 50000},    {50, 589824, 22080, 135000},
    {51, 983040, 36864, 240000},  {52, 2073600, 36864, 240000},
    {60, 4177920, 139264, 240000}, {61, 8355840, 139264, 480000},
    {62, 16711680, 139264, 800000},
};

// The lowest level whose limits admit a `width` x `height` stream at `fps`
// frames per second and `max_bitrate_bps` (0: not limited by the bitrate),
// as the level_idc of the SPS; 0 when no level does. `high_profile` selects
// the High profile's bitrate factor (1250 instead of 1000).
//
// Checked (A.3.1 a, f, g and Table A-1): frame size in macroblocks against
// MaxFS, each side in macroblocks against Sqrt(MaxFS * 8), macroblocks per
// second against MaxMBPS, bitrate against MaxBR. This is what Chromium's
// hardware encoders do (media/video/h264_level_limits.cc,
// FindValidH264Level) instead of encoding at the level of the SDP offer:
// with level-asymmetry-allowed=1, which the encoder factory offers, a sender
// may use a higher level than the one it offers to receive.
inline uint8_t h264_minimum_level_idc(uint32_t width,
                                      uint32_t height,
                                      double fps,
                                      uint64_t max_bitrate_bps,
                                      bool high_profile) {
  const uint64_t width_mbs = (static_cast<uint64_t>(width) + 15) / 16;
  const uint64_t height_mbs = (static_cast<uint64_t>(height) + 15) / 16;
  const uint64_t frame_mbs = width_mbs * height_mbs;
  const double frame_rate = (std::isfinite(fps) && fps > 0) ? fps : 1.0;
  const double mbps = static_cast<double>(frame_mbs) * frame_rate;
  const uint64_t br_factor = high_profile ? 1250 : 1000;
  for (const H264LevelLimits& level : kH264LevelLimits) {
    const uint64_t max_side_mbs = static_cast<uint64_t>(
        std::sqrt(static_cast<double>(level.max_fs) * 8.0));
    if (frame_mbs > level.max_fs || width_mbs > max_side_mbs ||
        height_mbs > max_side_mbs) {
      continue;
    }
    if (mbps > static_cast<double>(level.max_mbps)) {
      continue;
    }
    if (max_bitrate_bps > level.max_br * br_factor) {
      continue;
    }
    return level.level_idc;
  }
  return 0;
}

// fluxer-native patch (PATCHES.md, #857): the level_idc a VAAPI H.264
// encoder writes into its SPS: h264_minimum_level_idc, or 6.2 (the highest
// level) for a stream that no level of the table admits. VAAPI has no
// automatic choice; upstream wrote 4.1 whatever the stream.
inline uint8_t vaapi_h264_level_idc(uint32_t width,
                                    uint32_t height,
                                    double fps,
                                    uint64_t max_bitrate_bps,
                                    bool high_profile) {
  const uint8_t level = h264_minimum_level_idc(width, height, fps,
                                               max_bitrate_bps, high_profile);
  return level != 0 ? level : 62;
}

}  // namespace livekit_ffi

#endif  // LIVEKIT_H264_LEVEL_H

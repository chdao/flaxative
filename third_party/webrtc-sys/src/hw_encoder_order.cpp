// fluxer-native patch (PATCHES.md, #857): see include/livekit/hw_encoder_order.h.

#include "livekit/hw_encoder_order.h"

#include <mutex>
#include <utility>

#include "rtc_base/logging.h"

#if defined(USE_NVIDIA_VIDEO_CODEC)
#include "nvidia/nvidia_encoder_factory.h"
#endif

#if defined(USE_VAAPI_VIDEO_CODEC) && defined(__linux__)
#include "vaapi/vaapi_display_drm.h"
#endif

namespace livekit_ffi {

namespace {

std::mutex& OrderMutex() {
  static std::mutex mutex;
  return mutex;
}

std::optional<std::vector<HardwareEncoderStep>>& Order() {
  static std::optional<std::vector<HardwareEncoderStep>> order;
  return order;
}

std::vector<HardwareEncoderCodecs>& FactoryEncoders() {
  static std::vector<HardwareEncoderCodecs> encoders;
  return encoders;
}

}  // namespace

std::optional<HardwareEncoderStep> ParseHardwareEncoderStep(
    const std::string& text) {
  if (text == "nvenc") {
    return HardwareEncoderStep{"nvenc", ""};
  }
  constexpr char kVaapi[] = "vaapi:";
  if (text.rfind(kVaapi, 0) == 0 && text.size() > sizeof(kVaapi) - 1) {
    return HardwareEncoderStep{"vaapi", text.substr(sizeof(kVaapi) - 1)};
  }
  return std::nullopt;
}

std::optional<std::vector<HardwareEncoderStep>> HardwareEncoderOrder() {
  std::lock_guard<std::mutex> lock(OrderMutex());
  return Order();
}

void SetFactoryHardwareEncoders(std::vector<HardwareEncoderCodecs> encoders) {
  std::lock_guard<std::mutex> lock(OrderMutex());
  FactoryEncoders() = std::move(encoders);
}

std::vector<HardwareEncoderCodecs> FactoryHardwareEncoders() {
  std::lock_guard<std::mutex> lock(OrderMutex());
  return FactoryEncoders();
}

void set_hardware_encoder_order(rust::Vec<rust::String> steps) {
  std::vector<HardwareEncoderStep> order;
  std::string described;
  for (const auto& step : steps) {
    auto parsed = ParseHardwareEncoderStep(std::string(step));
    if (!parsed) {
      RTC_LOG(LS_WARNING) << "Ignoring hardware encoder step \""
                          << std::string(step) << "\"";
      continue;
    }
    described += (described.empty() ? "" : ", ") + std::string(step);
    order.push_back(std::move(*parsed));
  }
  RTC_LOG(LS_INFO) << "Hardware encoder order: "
                   << (described.empty() ? "none (software only)" : described);
  std::lock_guard<std::mutex> lock(OrderMutex());
  Order() = std::move(order);
}

void clear_hardware_encoder_order() {
  std::lock_guard<std::mutex> lock(OrderMutex());
  Order().reset();
}

bool nvenc_encoder_available() {
#if defined(USE_NVIDIA_VIDEO_CODEC)
  return webrtc::NvidiaVideoEncoderFactory::IsSupported();
#else
  return false;
#endif
}

rust::String vaapi_h264_encoder_driver(rust::Str render_node) {
#if defined(USE_VAAPI_VIDEO_CODEC) && defined(__linux__)
  VaapiDisplayDrm display;
  if (!display.Open(std::string(render_node))) {
    return rust::String();
  }
  std::string driver = display.driver();
  display.Close();
  return rust::String(driver);
#else
  (void)render_node;
  return rust::String();
#endif
}

}  // namespace livekit_ffi

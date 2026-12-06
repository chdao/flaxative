/*
 * Copyright 2025 LiveKit, Inc.
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

#include "livekit/rtp_sender.h"
#include "livekit/hw_encoder_order.h"
#include "livekit/jsep.h"

#include <algorithm>
#include <cctype>
#include <memory>
#include <optional>
#include <string>
#include <vector>

#include "api/units/data_rate.h"
#include "api/video/render_resolution.h"
#include "api/video_codecs/sdp_video_format.h"
#include "api/video_codecs/video_encoder_factory.h"
#include "rust/cxx.h"
#include "rtc_base/logging.h"
#include "webrtc-sys/src/rtp_sender.rs.h"

namespace livekit_ffi {

namespace {

constexpr char kBackendParameter[] = "x-livekit-video-encoder-backend";

const char* BackendName(VideoEncoderBackend backend) {
  switch (backend) {
    case VideoEncoderBackend::Auto:
      return "auto";
    case VideoEncoderBackend::Software:
      return "software";
    case VideoEncoderBackend::Hardware:
      return "hardware";
    case VideoEncoderBackend::Nvenc:
      return "nvenc";
    case VideoEncoderBackend::Vaapi:
      return "vaapi";
    case VideoEncoderBackend::VideoToolbox:
      return "videotoolbox";
    case VideoEncoderBackend::PreEncoded:
      return "preencoded";
  }
}

std::optional<VideoEncoderBackend> BackendFromFormat(
    const webrtc::SdpVideoFormat& format) {
  auto it = format.parameters.find(kBackendParameter);
  if (it == format.parameters.end()) {
    return std::nullopt;
  }

  if (it->second == BackendName(VideoEncoderBackend::Software)) {
    return VideoEncoderBackend::Software;
  }
  if (it->second == BackendName(VideoEncoderBackend::Hardware)) {
    return VideoEncoderBackend::Hardware;
  }
  if (it->second == BackendName(VideoEncoderBackend::Nvenc)) {
    return VideoEncoderBackend::Nvenc;
  }
  if (it->second == BackendName(VideoEncoderBackend::Vaapi)) {
    return VideoEncoderBackend::Vaapi;
  }
  if (it->second == BackendName(VideoEncoderBackend::VideoToolbox)) {
    return VideoEncoderBackend::VideoToolbox;
  }
  if (it->second == BackendName(VideoEncoderBackend::PreEncoded)) {
    return VideoEncoderBackend::PreEncoded;
  }

  return std::nullopt;
}

webrtc::SdpVideoFormat WithBackend(
    const webrtc::SdpVideoFormat& format,
    VideoEncoderBackend backend) {
  webrtc::SdpVideoFormat tagged = format;
  tagged.parameters[kBackendParameter] = BackendName(backend);
  return tagged;
}

// fluxer-native patch (PATCHES.md): the backends that are a hardware encoder,
// which may fail to start on a stream they cannot encode (#764).
bool IsHardwareBackend(VideoEncoderBackend backend) {
  return backend == VideoEncoderBackend::Hardware ||
         backend == VideoEncoderBackend::Nvenc ||
         backend == VideoEncoderBackend::Vaapi ||
         backend == VideoEncoderBackend::VideoToolbox;
}

class FixedVideoEncoderSelector final
    : public webrtc::VideoEncoderFactory::EncoderSelectorInterface {
 public:
  explicit FixedVideoEncoderSelector(VideoEncoderBackend backend)
      : backend_(backend) {}

  void OnCurrentEncoder(const webrtc::SdpVideoFormat& format) override {
    current_encoder_ = format;
    // fluxer-native patch (PATCHES.md): after a fallback to software, never
    // ask for the broken hardware backend again.
    requested_ = fell_back_ || BackendFromFormat(format) == backend_;
  }

  std::optional<webrtc::SdpVideoFormat> OnAvailableBitrate(
      const webrtc::DataRate& /* rate */) override {
    return SelectEncoder();
  }

  std::optional<webrtc::SdpVideoFormat> OnResolutionChange(
      const webrtc::RenderResolution& /* resolution */) override {
    return SelectEncoder();
  }

  std::optional<webrtc::SdpVideoFormat> OnEncoderBroken() override {
    // The preferred backend is a hard requirement for this sender (e.g.
    // pre-encoded pass-through). When the active encoder breaks — including
    // when the initial untagged encoder could not even be created — request
    // the preferred backend explicitly instead of giving up, so the sender
    // recovers onto the right encoder.
    if (!current_encoder_) {
      return std::nullopt;
    }
    // fluxer-native patch (PATCHES.md, #764): a hardware backend is a
    // preference, not a requirement. Once the encoder it was asked for
    // explicitly breaks too (NVENC refusing a stream it cannot encode), asking
    // for it again only breaks it again and the sender sends nothing: fall back
    // to the software encoder instead, for the rest of this sender's life.
    if (IsHardwareBackend(backend_) &&
        BackendFromFormat(*current_encoder_) == backend_) {
      fell_back_ = true;
      requested_ = true;
      RTC_LOG(LS_WARNING) << "Video encoder backend " << BackendName(backend_)
                          << " failed for " << current_encoder_->name
                          << "; falling back to the software encoder";
      return WithBackend(*current_encoder_, VideoEncoderBackend::Software);
    }
    if (fell_back_) {
      // The software encoder broke as well: libwebrtc's own fallback (the
      // next negotiated codec) decides.
      return std::nullopt;
    }
    requested_ = true;
    return WithBackend(*current_encoder_, backend_);
  }

 private:
  std::optional<webrtc::SdpVideoFormat> SelectEncoder() {
    if (requested_ || fell_back_ || !current_encoder_) {
      return std::nullopt;
    }

    requested_ = true;
    return WithBackend(*current_encoder_, backend_);
  }

  VideoEncoderBackend backend_;
  bool requested_ = false;
  // fluxer-native patch (PATCHES.md): the hardware backend broke and the
  // sender runs on software.
  bool fell_back_ = false;
  std::optional<webrtc::SdpVideoFormat> current_encoder_;
};

// fluxer-native patch (PATCHES.md, #857): the selector of a sender whose
// backend is "auto" or "hardware". It walks the hardware encoders in the
// application's order (HardwareEncoderOrder(); the factory's own order when
// none is set), skipping those that do not encode the codec, and ends with
// the software encoder: an encoder that cannot start or breaks mid-share
// gives way to the next, and the share never ends without video while the
// software encoder works. The first encoder is created untagged and the
// factory creates it in the same order (InternalFactory::CreateInOrder), so
// nothing is asked for until one breaks.
class OrderedVideoEncoderSelector final
    : public webrtc::VideoEncoderFactory::EncoderSelectorInterface {
 public:
  OrderedVideoEncoderSelector(std::vector<HardwareEncoderStep> steps,
                              std::vector<HardwareEncoderCodecs> codecs)
      : steps_(std::move(steps)), codecs_(std::move(codecs)) {}

  // The selector of the order set now, or of the factory's order.
  static std::unique_ptr<OrderedVideoEncoderSelector> ForCurrentOrder() {
    auto codecs = FactoryHardwareEncoders();
    std::vector<HardwareEncoderStep> steps;
    if (auto order = HardwareEncoderOrder()) {
      steps = std::move(*order);
    } else {
      for (const auto& encoder : codecs) {
        steps.push_back(HardwareEncoderStep{encoder.backend, ""});
      }
    }
    return std::make_unique<OrderedVideoEncoderSelector>(std::move(steps),
                                                         std::move(codecs));
  }

  void OnCurrentEncoder(const webrtc::SdpVideoFormat& format) override {
    current_encoder_ = format;
    auto tagged = BackendFromFormat(format);
    if (!tagged) {
      // The factory created it in order: the first step for the codec, or
      // software when none encodes it.
      if (!index_) {
        index_ = NextFor(format.name, 0);
      }
      return;
    }
    if (*tagged == VideoEncoderBackend::Software) {
      index_ = steps_.size();
      return;
    }
    // The first encoder comes tagged with its backend only (the factory's
    // implementation list); later ones with the device too.
    auto device = format.parameters.find(kVaapiDeviceParameter);
    const std::string backend = BackendName(*tagged);
    auto it = std::find_if(steps_.begin(), steps_.end(),
                           [&](const HardwareEncoderStep& step) {
                             return step.backend == backend &&
                                    (device == format.parameters.end() ||
                                     step.device == device->second);
                           });
    if (it != steps_.end()) {
      index_ = static_cast<size_t>(it - steps_.begin());
    } else if (!index_) {
      // A hardware encoder outside the order (or "hardware"): what breaks
      // next is the first step's.
      index_ = NextFor(format.name, 0);
    }
  }

  std::optional<webrtc::SdpVideoFormat> OnAvailableBitrate(
      const webrtc::DataRate& /* rate */) override {
    return std::nullopt;
  }

  std::optional<webrtc::SdpVideoFormat> OnResolutionChange(
      const webrtc::RenderResolution& /* resolution */) override {
    return std::nullopt;
  }

  std::optional<webrtc::SdpVideoFormat> OnEncoderBroken() override {
    if (!current_encoder_) {
      return std::nullopt;
    }
    const std::string& codec = current_encoder_->name;
    const size_t current = index_.value_or(NextFor(codec, 0));
    if (current >= steps_.size()) {
      // The software encoder broke: libwebrtc's own fallback (the next
      // negotiated codec) decides.
      RTC_LOG(LS_WARNING) << "The software encoder failed for " << codec;
      return std::nullopt;
    }
    const size_t next = NextFor(codec, current + 1);
    index_ = next;
    webrtc::SdpVideoFormat base = *current_encoder_;
    base.parameters.erase(kVaapiDeviceParameter);
    if (next >= steps_.size()) {
      RTC_LOG(LS_WARNING) << "Hardware encoder " << Describe(steps_[current])
                          << " failed for " << codec
                          << "; falling back to the software encoder";
      return WithBackend(base, VideoEncoderBackend::Software);
    }
    RTC_LOG(LS_WARNING) << "Hardware encoder " << Describe(steps_[current])
                        << " failed for " << codec << "; trying "
                        << Describe(steps_[next]);
    return Tagged(base, steps_[next]);
  }

 private:
  static std::string Describe(const HardwareEncoderStep& step) {
    return step.device.empty() ? step.backend
                               : step.backend + " " + step.device;
  }

  static webrtc::SdpVideoFormat Tagged(const webrtc::SdpVideoFormat& format,
                                       const HardwareEncoderStep& step) {
    // The step's backend by name: "nvenc", "vaapi", or, without an order,
    // the factory's own ("videotoolbox", "hardware").
    VideoEncoderBackend backend = VideoEncoderBackend::Hardware;
    for (VideoEncoderBackend candidate :
         {VideoEncoderBackend::Nvenc, VideoEncoderBackend::Vaapi,
          VideoEncoderBackend::VideoToolbox, VideoEncoderBackend::Hardware}) {
      if (step.backend == BackendName(candidate)) {
        backend = candidate;
      }
    }
    webrtc::SdpVideoFormat tagged = WithBackend(format, backend);
    if (!step.device.empty()) {
      tagged.parameters[kVaapiDeviceParameter] = step.device;
    }
    return tagged;
  }

  bool Encodes(const HardwareEncoderStep& step, const std::string& codec) const {
    std::string name = codec;
    std::transform(name.begin(), name.end(), name.begin(), [](char c) {
      return static_cast<char>(std::toupper(static_cast<unsigned char>(c)));
    });
    if (name == "HEVC") {
      name = "H265";
    }
    for (const auto& encoder : codecs_) {
      if (encoder.backend == step.backend) {
        return std::find(encoder.codecs.begin(), encoder.codecs.end(), name) !=
               encoder.codecs.end();
      }
    }
    return false;
  }

  // The first step from `from` on that encodes `codec`; steps_.size() (the
  // software encoder) when none does.
  size_t NextFor(const std::string& codec, size_t from) const {
    for (size_t i = from; i < steps_.size(); ++i) {
      if (Encodes(steps_[i], codec)) {
        return i;
      }
    }
    return steps_.size();
  }

  std::vector<HardwareEncoderStep> steps_;
  std::vector<HardwareEncoderCodecs> codecs_;
  // The step running now; steps_.size() is the software encoder.
  std::optional<size_t> index_;
  std::optional<webrtc::SdpVideoFormat> current_encoder_;
};

}  // namespace

// fluxer-native patch (PATCHES.md, #857): what OrderedVideoEncoderSelector
// asks for while every encoder it gets breaks, for `ordered_selector_*`
// (rtp_sender.rs). `steps`: "nvenc" / "vaapi:<node>"; `encoders`:
// "<backend>=<CODEC>+<CODEC>" (what the factory found). Each step is
// "broken:<backend[@device]>, software or none".
rust::String ordered_selector_trace_for_test(rust::Vec<rust::String> steps,
                                             rust::Vec<rust::String> encoders,
                                             rust::Str codec) {
  std::vector<HardwareEncoderStep> order;
  for (const auto& step : steps) {
    if (auto parsed = ParseHardwareEncoderStep(std::string(step))) {
      order.push_back(*parsed);
    }
  }
  std::vector<HardwareEncoderCodecs> found;
  for (const auto& encoder : encoders) {
    std::string text(encoder);
    auto eq = text.find('=');
    HardwareEncoderCodecs entry{text.substr(0, eq), {}};
    std::string rest = eq == std::string::npos ? "" : text.substr(eq + 1);
    size_t start = 0;
    while (start < rest.size()) {
      size_t plus = rest.find('+', start);
      entry.codecs.push_back(rest.substr(start, plus - start));
      start = plus == std::string::npos ? rest.size() : plus + 1;
    }
    found.push_back(std::move(entry));
  }
  OrderedVideoEncoderSelector selector(std::move(order), std::move(found));
  std::string trace;
  // The negotiated format; the factory creates the first encoder untagged.
  selector.OnCurrentEncoder(webrtc::SdpVideoFormat(std::string(codec), {}));
  for (int i = 0; i < 4; ++i) {
    auto asked = selector.OnEncoderBroken();
    if (!trace.empty()) {
      trace += " ";
    }
    trace += "broken:";
    if (!asked) {
      trace += "none";
      continue;
    }
    auto tagged = BackendFromFormat(*asked);
    trace += tagged ? BackendName(*tagged) : "untagged";
    auto device = asked->parameters.find(kVaapiDeviceParameter);
    if (device != asked->parameters.end()) {
      trace += "@" + device->second;
    }
    selector.OnCurrentEncoder(*asked);
  }
  return rust::String(trace);
}

// fluxer-native patch (PATCHES.md): what FixedVideoEncoderSelector asks for
// while the encoders it gets break one after the other, for
// `fixed_selector_falls_back_from_broken_hardware` (rtp_sender.rs). Each step
// is "<event>:<backend asked for, or none>".
rust::String encoder_selector_trace_for_test(rust::Str backend_name) {
  const std::string name(backend_name);
  VideoEncoderBackend backend = VideoEncoderBackend::Auto;
  for (VideoEncoderBackend candidate :
       {VideoEncoderBackend::Software, VideoEncoderBackend::Hardware,
        VideoEncoderBackend::Nvenc, VideoEncoderBackend::Vaapi,
        VideoEncoderBackend::VideoToolbox, VideoEncoderBackend::PreEncoded}) {
    if (name == BackendName(candidate)) {
      backend = candidate;
    }
  }
  FixedVideoEncoderSelector selector(backend);
  std::string trace;
  auto step = [&](const char* event,
                  const std::optional<webrtc::SdpVideoFormat>& asked) {
    if (!trace.empty()) {
      trace += " ";
    }
    trace += event;
    trace += ":";
    if (!asked) {
      trace += "none";
      return;
    }
    auto tagged = BackendFromFormat(*asked);
    trace += tagged ? BackendName(*tagged) : "untagged";
    // libwebrtc creates the encoder asked for and tells the selector.
    selector.OnCurrentEncoder(*asked);
  };
  // The negotiated format, before any backend was asked for.
  const webrtc::SdpVideoFormat negotiated(
      "H264", {{"profile-level-id", "42e01f"},
               {"level-asymmetry-allowed", "1"},
               {"packetization-mode", "1"}});
  selector.OnCurrentEncoder(negotiated);
  step("broken", selector.OnEncoderBroken());
  step("broken", selector.OnEncoderBroken());
  step("bitrate", selector.OnAvailableBitrate(webrtc::DataRate::KilobitsPerSec(6000)));
  step("resolution", selector.OnResolutionChange(webrtc::RenderResolution(1920, 1080)));
  step("broken", selector.OnEncoderBroken());
  return rust::String(trace);
}


RtpSender::RtpSender(
    std::shared_ptr<RtcRuntime> rtc_runtime,
    webrtc::scoped_refptr<webrtc::RtpSenderInterface> sender,
    webrtc::scoped_refptr<webrtc::PeerConnectionInterface> peer_connection)
    : rtc_runtime_(rtc_runtime),
      sender_(std::move(sender)),
      peer_connection_(std::move(peer_connection)) {}

bool RtpSender::set_track(std::shared_ptr<MediaStreamTrack> track) const {
  return sender_->SetTrack(track->rtc_track().get());
}

std::shared_ptr<MediaStreamTrack> RtpSender::track() const {
  // A sender legitimately has no track after RemoveTrack / SetTrack(nullptr);
  // get_or_create_media_stream_track dereferences its argument, so map null
  // here (the Rust side already turns a null handle into None).
  auto rtc_track = sender_->track();
  if (!rtc_track)
    return nullptr;
  return rtc_runtime_->get_or_create_media_stream_track(rtc_track);
}

uint32_t RtpSender::ssrc() const {
  return sender_->ssrc();
}

void RtpSender::get_stats(
    rust::Box<SenderContext> ctx,
    rust::Fn<void(rust::Box<SenderContext>, rust::String)> on_stats) const {
  auto observer =
      webrtc::make_ref_counted<NativeRtcStatsCollector<SenderContext>>(std::move(ctx), on_stats);
  peer_connection_->GetStats(sender_, observer);
}

MediaType RtpSender::media_type() const {
  return static_cast<MediaType>(sender_->media_type());
}

rust::String RtpSender::id() const {
  return sender_->id();
}

rust::Vec<rust::String> RtpSender::stream_ids() const {
  rust::Vec<rust::String> vec;
  for (auto str : sender_->stream_ids())
    vec.push_back(str);

  return vec;
}

void RtpSender::set_streams(const rust::Vec<rust::String>& stream_ids) const {
  std::vector<std::string> std_stream_ids(stream_ids.begin(), stream_ids.end());
  sender_->SetStreams(std_stream_ids);
}

rust::Vec<RtpEncodingParameters> RtpSender::init_send_encodings() const {
  rust::Vec<RtpEncodingParameters> encodings;
  for (auto encoding : sender_->init_send_encodings())
    encodings.push_back(to_rust_rtp_encoding_parameters(encoding));
  return encodings;
}

RtpParameters RtpSender::get_parameters() const {
  return to_rust_rtp_parameters(sender_->GetParameters());
}

void RtpSender::set_parameters(RtpParameters params) const {
  auto error = sender_->SetParameters(to_native_rtp_parameters(params));
  if (!error.ok())
    throw std::runtime_error(serialize_error(to_error(error)));
}

void RtpSender::set_video_encoder_backend(VideoEncoderBackend backend) const {
  if (sender_->media_type() != webrtc::MediaType::VIDEO) {
    RTC_LOG(LS_WARNING)
        << "Ignoring video encoder backend preference on non-video sender.";
    return;
  }

  // fluxer-native patch (PATCHES.md, #857): "auto" and "hardware" walk the
  // hardware encoders in order and end with software (upstream: "auto" had no
  // selector, "hardware" asked for the first hardware encoder again and again).
  if (backend == VideoEncoderBackend::Auto ||
      backend == VideoEncoderBackend::Hardware) {
    sender_->SetEncoderSelector(OrderedVideoEncoderSelector::ForCurrentOrder());
    return;
  }

  sender_->SetEncoderSelector(
      std::make_unique<FixedVideoEncoderSelector>(backend));
}

}  // namespace livekit_ffi

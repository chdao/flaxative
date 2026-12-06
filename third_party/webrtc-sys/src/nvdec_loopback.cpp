// fluxer-native patch (PATCHES.md, #366): see include/livekit/nvdec_loopback.h.

#include "livekit/nvdec_loopback.h"

#include "webrtc-sys/src/nvdec_loopback.rs.h"

#if defined(USE_NVIDIA_VIDEO_CODEC)
#include <algorithm>
#include <memory>
#include <string>
#include <vector>

#include "api/environment/environment_factory.h"
#include "api/video/i420_buffer.h"
#include "api/video/video_bitrate_allocation.h"
#include "api/video/video_frame.h"
#include "api/video_codecs/video_codec.h"
#include "api/video_codecs/video_decoder.h"
#include "api/video_codecs/video_encoder.h"
#include "modules/video_coding/include/video_error_codes.h"
#include "nvidia/cuda_context.h"
#include "nvidia/h264_decoder_impl.h"
#include "nvidia/h264_encoder_impl.h"
#include "nvidia/h265_decoder_impl.h"
#include "nvidia/nvidia_decoder_factory.h"
#include "nvidia/nvidia_encoder_factory.h"
#endif

namespace livekit_ffi {

#if defined(USE_NVIDIA_VIDEO_CODEC)
namespace {

constexpr int kBars = 16;
constexpr int kBarRows = 64;
constexpr uint32_t kRtpTicksPerFrame = 90000 / 30;

// Frame `n`: `n` in sixteen bars along the top (bright: bit set), and below
// them a texture that moves every frame, so that P frames carry real work.
webrtc::VideoFrame PatternFrame(uint32_t width, uint32_t height, uint32_t n) {
  auto buffer = webrtc::I420Buffer::Create(width, height);
  uint8_t* y = buffer->MutableDataY();
  for (uint32_t row = 0; row < height; ++row) {
    for (uint32_t col = 0; col < width; ++col) {
      uint8_t value;
      if (row < kBarRows) {
        int bar = col * kBars / width;
        value = (n >> bar) & 1 ? 235 : 16;
      } else if (row < kBarRows + 16) {
        value = 16;
      } else {
        uint32_t x = col + n * 3;
        uint32_t z = row + n;
        uint32_t hash = (x / 8) * 73856093u ^ (z / 8) * 19349663u;
        value = static_cast<uint8_t>(40 + (hash >> 7) % 160 + (x % 8) * 2);
      }
      y[row * buffer->StrideY() + col] = value;
    }
  }
  for (int row = 0; row < buffer->ChromaHeight(); ++row) {
    for (int col = 0; col < buffer->ChromaWidth(); ++col) {
      buffer->MutableDataU()[row * buffer->StrideU() + col] =
          static_cast<uint8_t>(96 + (col + row + n) % 64);
      buffer->MutableDataV()[row * buffer->StrideV() + col] = 128;
    }
  }
  return webrtc::VideoFrame::Builder()
      .set_video_frame_buffer(buffer)
      .set_rtp_timestamp(n * kRtpTicksPerFrame)
      .build();
}

// The number in the bars of a decoded frame, -1 when a bar is neither bright
// nor dark.
int32_t ReadCounter(const webrtc::VideoFrame& frame) {
  auto buffer = frame.video_frame_buffer()->ToI420();
  const int width = buffer->width();
  int32_t counter = 0;
  for (int bar = 0; bar < kBars; ++bar) {
    int center = (2 * bar + 1) * width / (2 * kBars);
    int sum = 0;
    for (int row = 24; row < 40; ++row) {
      for (int col = center - 8; col < center + 8; ++col) {
        sum += buffer->DataY()[row * buffer->StrideY() + col];
      }
    }
    int mean = sum / 256;
    if (mean > 190) {
      counter |= 1 << bar;
    } else if (mean > 60) {
      return -1;
    }
  }
  return counter;
}

class Encoded : public webrtc::EncodedImageCallback {
 public:
  Result OnEncodedImage(const webrtc::EncodedImage& image,
                        const webrtc::CodecSpecificInfo*) override {
    images.push_back(image);
    return Result(Result::OK);
  }
  void OnFrameDropped(uint32_t, int, bool) override { ++dropped; }
  std::vector<webrtc::EncodedImage> images;
  int dropped = 0;
};

class DecodedFrames : public webrtc::DecodedImageCallback {
 public:
  int32_t Decoded(webrtc::VideoFrame& frame) override {
    LoopbackFrame out;
    out.input = input;
    out.rtp_timestamp = frame.rtp_timestamp();
    out.width = frame.width();
    out.height = frame.height();
    out.counter = ReadCounter(frame);
    frames.push_back(out);
    return WEBRTC_VIDEO_CODEC_OK;
  }
  uint32_t input = 0;
  rust::Vec<LoopbackFrame> frames;
};

bool Encode(const webrtc::Environment& env,
            const std::string& codec_name,
            const LoopbackStep& step,
            uint32_t& next,
            std::vector<webrtc::EncodedImage>& out) {
  webrtc::NvidiaVideoEncoderFactory factory;
  std::unique_ptr<webrtc::VideoEncoder> encoder;
  if (codec_name == "H264High") {
    // The factory offers Constrained Baseline only; other senders (browsers,
    // OBS) send High, whose pictures the parser may hold back for reordering.
    webrtc::SdpVideoFormat high(
        "H264", {{"profile-level-id", "640c1f"},
                 {"level-asymmetry-allowed", "1"},
                 {"packetization-mode", "1"}});
    encoder = std::make_unique<webrtc::NvidiaH264EncoderImpl>(
        env, CudaContext::GetInstance()->GetContext(), CU_MEMORYTYPE_DEVICE,
        NV_ENC_BUFFER_FORMAT_IYUV, high);
  } else {
    for (const auto& format : factory.GetSupportedFormats()) {
      if (format.name == codec_name) {
        encoder = factory.Create(env, format);
        break;
      }
    }
  }
  if (!encoder) {
    return false;
  }
  webrtc::VideoCodec codec;
  const bool h265 = codec_name == "H265";
  codec.codecType = h265 ? webrtc::kVideoCodecH265 : webrtc::kVideoCodecH264;
  codec.mode = webrtc::VideoCodecMode::kScreensharing;
  codec.width = step.width;
  codec.height = step.height;
  codec.maxFramerate = 30;
  codec.startBitrate = 2500;
  codec.minBitrate = 300;
  codec.maxBitrate = 4000;
  if (!h265) {
    *codec.H264() = webrtc::VideoEncoder::GetDefaultH264Settings();
  }
  Encoded encoded;
  encoder->RegisterEncodeCompleteCallback(&encoded);
  webrtc::VideoEncoder::Settings settings(
      webrtc::VideoEncoder::Capabilities(false), 1, 1200);
  if (encoder->InitEncode(&codec, settings) != WEBRTC_VIDEO_CODEC_OK) {
    return false;
  }
  webrtc::VideoBitrateAllocation allocation;
  allocation.SetBitrate(0, 0, 2'500'000);
  encoder->SetRates(
      webrtc::VideoEncoder::RateControlParameters(allocation, 30.0));
  for (uint32_t i = 0; i < step.frames; ++i, ++next) {
    std::vector<webrtc::VideoFrameType> types{
        i == 0 ? webrtc::VideoFrameType::kVideoFrameKey
               : webrtc::VideoFrameType::kVideoFrameDelta};
    if (encoder->Encode(PatternFrame(step.width, step.height, next), &types) !=
        WEBRTC_VIDEO_CODEC_OK) {
      return false;
    }
  }
  encoder->Release();
  out.insert(out.end(), encoded.images.begin(), encoded.images.end());
  return true;
}

template <typename Decoder>
void Decode(Decoder& decoder,
            webrtc::VideoCodecType type,
            const std::vector<webrtc::EncodedImage>& images,
            uint32_t max_width,
            uint32_t max_height,
            LoopbackTrace& trace) {
  webrtc::VideoDecoder::Settings settings;
  settings.set_codec_type(type);
  settings.set_max_render_resolution(
      {static_cast<int>(max_width), static_cast<int>(max_height)});
  settings.set_number_of_cores(1);
  if (!decoder.Configure(settings)) {
    trace.available = false;
    return;
  }
  DecodedFrames decoded;
  decoder.RegisterDecodeCompleteCallback(&decoded);
  for (uint32_t i = 0; i < images.size(); ++i) {
    decoded.input = i;
    trace.decode_results.push_back(decoder.Decode(images[i], false, 0));
  }
  trace.frames = std::move(decoded.frames);
  trace.decode_errors = decoder.DecodeErrorCount();
  decoder.Release();
}

}  // namespace
#endif

LoopbackTrace nvdec_loopback_for_test(rust::Str codec,
                                      rust::Vec<LoopbackStep> steps) {
  LoopbackTrace trace;
  trace.available = false;
  trace.encoded = 0;
  trace.decode_errors = 0;
#if defined(USE_NVIDIA_VIDEO_CODEC)
  const std::string codec_name(codec);
  if ((codec_name != "H264" && codec_name != "H264High" &&
       codec_name != "H265") ||
      !webrtc::NvidiaVideoEncoderFactory::IsSupported() ||
      !webrtc::NvidiaVideoDecoderFactory::IsSupported()) {
    return trace;
  }
  auto* context = CudaContext::GetInstance();
  if (!context->Initialize()) {
    return trace;
  }
  const webrtc::Environment env = webrtc::CreateEnvironment();

  std::vector<webrtc::EncodedImage> images;
  uint32_t next = 0;
  uint32_t max_width = 0, max_height = 0;
  for (const auto& step : steps) {
    if (!Encode(env, codec_name, step, next, images)) {
      return trace;
    }
    max_width = std::max(max_width, step.width);
    max_height = std::max(max_height, step.height);
  }
  trace.available = true;
  trace.encoded = images.size();

  if (codec_name != "H265") {
    webrtc::NvidiaH264DecoderImpl decoder(context->GetContext());
    Decode(decoder, webrtc::kVideoCodecH264, images, max_width, max_height,
           trace);
  } else {
    webrtc::NvidiaH265DecoderImpl decoder(context->GetContext());
    Decode(decoder, webrtc::kVideoCodecH265, images, max_width, max_height,
           trace);
  }
#else
  (void)codec;
#endif
  return trace;
}

}  // namespace livekit_ffi

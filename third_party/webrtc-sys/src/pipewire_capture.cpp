// fluxer-native patch (PATCHES.md, #589). See include/livekit/pipewire_capture.h.

#include "livekit/pipewire_capture.h"

#include <atomic>
#include <memory>

#if defined(WEBRTC_USE_PIPEWIRE)
// egl_dmabuf.h includes <EGL/egl.h>, <GL/gl.h> and <gbm.h>; build.rs points this
// file at the copies in libwebrtc's own sysroot. No X11 types are needed.
#define EGL_NO_X11 1
#include "modules/desktop_capture/linux/wayland/egl_dmabuf.h"
#include "modules/desktop_capture/linux/wayland/shared_screencast_stream.h"
#endif

namespace livekit_ffi {
namespace {
std::atomic<bool> g_pipewire_dmabuf{true};
}  // namespace

void set_pipewire_dmabuf(bool allow) {
  g_pipewire_dmabuf.store(allow);
}

bool pipewire_dmabuf() {
  return g_pipewire_dmabuf.load();
}

#if defined(WEBRTC_USE_PIPEWIRE)
namespace {
// An EGL DMA-BUF importer with no device. SharedScreenCastStreamPrivate makes
// one with EglDmaBuf::CreateDefault() only when it is given none; with this one
// GetRenderDevice() is null, so BuildFullFormat lists no modifier, the stream
// offers MemFd only (`has_modifier` false in OnStreamParamChanged), and
// ProcessDMABuffer, which is never reached, would refuse a buffer ("no render
// device") instead of reading it. Initialize() is never called.
class NoDmaBuf : public webrtc::EglDmaBuf {
 public:
  NoDmaBuf() = default;
};
}  // namespace

webrtc::scoped_refptr<webrtc::SharedScreenCastStream>
new_memfd_screencast_stream() {
  return webrtc::SharedScreenCastStream::CreateWithEglDmaBuf(
      std::make_unique<NoDmaBuf>());
}
#endif

}  // namespace livekit_ffi

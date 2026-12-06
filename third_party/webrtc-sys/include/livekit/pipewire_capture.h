// fluxer-native patch (PATCHES.md, #589): whether libwebrtc's PipeWire screen
// capturer (the ScreenCast portal on Wayland) may take DMA-BUF buffers from the
// compositor, or only MemFd ones.
//
// libwebrtc reads a DMA-BUF with EGL and glReadPixels as soon as PipeWire hands
// it over. It negotiates no SPA_META_SyncTimeline, so the compositor (KWin)
// queues the buffer without waiting for its GPU to finish drawing into it and
// leaves the ordering to implicit sync, which the NVIDIA driver does not give:
// the frame is read half drawn, with black where the compositor had cleared and
// not yet painted. With MemFd the compositor reads the picture back itself,
// after its drawing, and libwebrtc copies finished pixels.

#pragma once

#if defined(WEBRTC_USE_PIPEWIRE)
#include "api/scoped_refptr.h"

namespace webrtc {
class SharedScreenCastStream;
}  // namespace webrtc
#endif

namespace livekit_ffi {

// Desktop capturers created from now on take DMA-BUFs (`true`, libwebrtc's
// default) or MemFd buffers only (`false`).
void set_pipewire_dmabuf(bool allow);
// The current choice.
bool pipewire_dmabuf();

#if defined(WEBRTC_USE_PIPEWIRE)
// A ScreenCast stream that offers the compositor no DMA-BUF modifier, so that
// it negotiates MemFd buffers: what `new_desktop_capturer` gives libwebrtc's
// capturer when `pipewire_dmabuf()` is false.
webrtc::scoped_refptr<webrtc::SharedScreenCastStream>
new_memfd_screencast_stream();
#endif

}  // namespace livekit_ffi

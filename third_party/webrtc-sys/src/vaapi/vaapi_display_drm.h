#ifndef VAAPI_DISPLAY_DRM_H_
#define VAAPI_DISPLAY_DRM_H_

#include <stdio.h>
#include <va/va.h>

#include <string>

namespace livekit_ffi {

// VAAPI drm display wrapper class
class VaapiDisplayDrm {
 public:
  VaapiDisplayDrm() = default;
  VaapiDisplayDrm(const VaapiDisplayDrm&) = delete;
  ~VaapiDisplayDrm();

  // Initialize the VAAPI display
  bool Open();

  // fluxer-native patch (PATCHES.md, #857): opens `device` (a render node such
  // as "/dev/dri/renderD129") or, when it is empty, the first render node
  // whose VAAPI driver encodes H.264. A node is tried with the default driver
  // (LIBVA_DRIVER_NAME or libva's choice), then with the driver of its kernel
  // driver, so that a LIBVA_DRIVER_NAME meant for another GPU (here: nvidia,
  // which only decodes) does not hide the encoder of this one.
  bool Open(const std::string& device);

  // The render node and the VAAPI driver of the open display (PATCHES.md).
  const std::string& device() const { return device_; }
  const std::string& driver() const { return driver_; }

  // Check if the VAAPI display is open
  bool isOpen() const;

  // Close the VAAPI display
  void Close();

  // Get the VAAPI display handle
  VADisplay display() const { return va_display_; }

 private:
  VADisplay va_display_ = nullptr;
  int drm_fd_ = -1;
  // fluxer-native patch (PATCHES.md, #857).
  std::string device_;
  std::string driver_;
};

}  // namespace livekit_ffi

#endif  // VAAPI_DISPLAY_DRM_H_

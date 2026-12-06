#include "vaapi_display_drm.h"

#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

#include <string>
#include <vector>

#ifdef IN_LIBVA
#include "va/drm/va_drm.h"
#else
#include <va/va_drm.h>
#endif

#include "rtc_base/logging.h"

static bool check_h264_encoding_support(VADisplay va_display) {
  VAProfile profile_list[] = {VAProfileH264High, VAProfileH264Main,
                              VAProfileH264ConstrainedBaseline};

  VAProfile h264_profile = VAProfileH264ConstrainedBaseline;
  int slice_entrypoint;
  bool support_encode = false;
  int selected_entrypoint = -1;
  uint32_t i;

  if (!va_display) {
    return false;
  }

  const int max_entrypoints = vaMaxNumEntrypoints(va_display);
  if (max_entrypoints <= 0) {
    RTC_LOG(LS_ERROR) << "VAAPI reported no entrypoints";
    return false;
  }
  std::vector<VAEntrypoint> entrypoints(max_entrypoints);

  /* use the highest profile */
  for (i = 0; i < sizeof(profile_list) / sizeof(profile_list[0]); i++) {
    if ((h264_profile != ~0) && h264_profile != profile_list[i])
      continue;

    h264_profile = profile_list[i];
    int num_entrypoints = max_entrypoints;
    vaQueryConfigEntrypoints(va_display, h264_profile, entrypoints.data(),
                             &num_entrypoints);
    for (slice_entrypoint = 0; slice_entrypoint < num_entrypoints;
         slice_entrypoint++) {
      if ((entrypoints[slice_entrypoint] == VAEntrypointEncSlice) ||
          (entrypoints[slice_entrypoint] == VAEntrypointEncSliceLP)) {
        support_encode = true;
        selected_entrypoint = entrypoints[slice_entrypoint];
        break;
      }
    }
    if (support_encode) {
      RTC_LOG(LS_INFO) << "Using EntryPoint - " << selected_entrypoint;
      break;
    }
  }

  if (support_encode) {
    RTC_LOG(LS_INFO) << "Supported H264 Encoder, Using EntryPoint - "
                     << selected_entrypoint;
  } else {
    RTC_LOG(LS_ERROR)
        << "Can't find VAEntrypointEncSlice or VAEntrypointEncSliceLP for "
           "H264 profiles";
    return false;
  }

  return true;
}

// fluxer-native patch (PATCHES.md, #857): one render node, with one driver.
// Upstream tried /dev/dri/renderD128 and renderD129 with libva's default
// driver only, so LIBVA_DRIVER_NAME=nvidia (set for NVIDIA's VA-API decoder,
// which cannot encode) hid the AMD or Intel encoder of the other GPU, and a
// third render node was never looked at.
static VADisplay va_open_render_node(const std::string& path,
                                     const char* driver_override,
                                     int* drm_fd) {
  *drm_fd = open(path.c_str(), O_RDWR);
  if (*drm_fd < 0) {
    return NULL;
  }
  VADisplay va_dpy = vaGetDisplayDRM(*drm_fd);
  if (!va_dpy) {
    close(*drm_fd);
    *drm_fd = -1;
    return NULL;
  }

  vaSetErrorCallback(va_dpy, NULL, NULL);
  vaSetInfoCallback(va_dpy, NULL, NULL);
  if (driver_override) {
    vaSetDriverName(va_dpy, const_cast<char*>(driver_override));
  }

  int major_ver = 0;
  int minor_ver = 0;
  VAStatus va_status = vaInitialize(va_dpy, &major_ver, &minor_ver);
  if (va_status == VA_STATUS_SUCCESS && check_h264_encoding_support(va_dpy)) {
    const char* vendor = vaQueryVendorString(va_dpy);
    RTC_LOG(LS_INFO) << "VAAPI " << major_ver << "." << minor_ver << " on "
                     << path << " encodes H.264 with driver "
                     << (driver_override ? driver_override : "(default)")
                     << " (" << (vendor ? vendor : "?") << ")";
    return va_dpy;
  }
  RTC_LOG(LS_INFO) << "VAAPI on " << path << " with driver "
                   << (driver_override ? driver_override : "(default)")
                   << ": no H.264 encoder (" << vaErrorStr(va_status) << ")";
  vaTerminate(va_dpy);
  close(*drm_fd);
  *drm_fd = -1;
  return NULL;
}

// The VAAPI drivers that belong to the kernel driver of a render node.
static std::vector<std::string> va_drivers_for(const std::string& path) {
  const std::string node = path.substr(path.find_last_of('/') + 1);
  char target[256] = {0};
  const std::string link = "/sys/class/drm/" + node + "/device/driver";
  ssize_t length = readlink(link.c_str(), target, sizeof(target) - 1);
  if (length <= 0) {
    return {};
  }
  std::string kernel(target, static_cast<size_t>(length));
  kernel = kernel.substr(kernel.find_last_of('/') + 1);
  if (kernel == "amdgpu" || kernel == "radeon") {
    return {"radeonsi"};
  }
  if (kernel == "i915" || kernel == "xe") {
    return {"iHD", "i965"};
  }
  if (kernel == "nouveau") {
    return {"nouveau"};
  }
  return {};
}

// The render nodes of this machine, in their order.
static std::vector<std::string> va_render_nodes() {
  std::vector<std::string> nodes;
  for (int minor = 128; minor < 192; ++minor) {
    std::string path = "/dev/dri/renderD" + std::to_string(minor);
    if (access(path.c_str(), F_OK) == 0) {
      nodes.push_back(path);
    }
  }
  return nodes;
}

static VADisplay va_open_display_drm(const std::string& device,
                                     int* drm_fd,
                                     std::string* opened_device,
                                     std::string* opened_driver) {
  std::vector<std::string> nodes =
      device.empty() ? va_render_nodes() : std::vector<std::string>{device};
  for (const std::string& path : nodes) {
    std::vector<std::string> drivers = va_drivers_for(path);
    // The default driver first, then the node's own.
    drivers.insert(drivers.begin(), std::string());
    for (const std::string& driver : drivers) {
      VADisplay va_dpy = va_open_render_node(
          path, driver.empty() ? nullptr : driver.c_str(), drm_fd);
      if (va_dpy) {
        *opened_device = path;
        if (driver.empty()) {
          const char* env = getenv("LIBVA_DRIVER_NAME");
          *opened_driver = env && *env ? env : "default";
        } else {
          *opened_driver = driver;
        }
        return va_dpy;
      }
    }
  }
  return NULL;
}

namespace livekit_ffi {

VaapiDisplayDrm::~VaapiDisplayDrm() {
  Close();
}

bool VaapiDisplayDrm::Open() {
  return Open(std::string());
}

// fluxer-native patch (PATCHES.md, #857).
bool VaapiDisplayDrm::Open(const std::string& device) {
  Close();
  va_display_ = va_open_display_drm(device, &drm_fd_, &device_, &driver_);
  if (!va_display_) {
    RTC_LOG(LS_WARNING) << "No VAAPI H.264 encoder on "
                        << (device.empty() ? "any render node" : device);
    return false;
  }
  return true;
}

bool VaapiDisplayDrm::isOpen() const {
  return va_display_ != nullptr;
}

void VaapiDisplayDrm::Close() {
  if (va_display_) {
    vaTerminate(va_display_);
    va_display_ = nullptr;
  }
  if (drm_fd_ >= 0) {
    close(drm_fd_);
    drm_fd_ = -1;
  }
  device_.clear();
  driver_.clear();
}

}  // namespace livekit_ffi

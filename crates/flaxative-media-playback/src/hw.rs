//! Hardware decoding: which devices exist, and attaching one to a decoder.
//!
//! The order is the plan's: VAAPI then NVDEC on Linux, D3D11VA then NVDEC on Windows. A kind
//! is used only when FFmpeg creates its device and the codec has a hardware configuration for
//! it; anything else decodes in software. Probing never panics and finds nothing on a machine
//! without a GPU.

use std::ffi::c_void;
use std::ptr;
use std::sync::OnceLock;

use rsmpeg::ffi;

/// A hardware decoder family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HwKind {
    /// VA-API (Linux; Intel, AMD, and NVIDIA through a VA driver).
    Vaapi,
    /// NVIDIA's decoder through CUDA (Linux and Windows).
    Nvdec,
    /// Direct3D 11 video decoding (Windows).
    D3d11va,
}

/// Whether to try hardware decoding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HwPreference {
    /// The first kind that works for the file, else software.
    #[default]
    Auto,
    /// Software only.
    Off,
}

impl HwKind {
    pub(crate) fn device_type(self) -> ffi::AVHWDeviceType {
        match self {
            HwKind::Vaapi => ffi::AV_HWDEVICE_TYPE_VAAPI,
            HwKind::Nvdec => ffi::AV_HWDEVICE_TYPE_CUDA,
            HwKind::D3d11va => ffi::AV_HWDEVICE_TYPE_D3D11VA,
        }
    }

    /// The kinds this OS tries, in order.
    fn candidates() -> &'static [HwKind] {
        if cfg!(windows) {
            &[HwKind::D3d11va, HwKind::Nvdec]
        } else if cfg!(target_os = "linux") {
            &[HwKind::Vaapi, HwKind::Nvdec]
        } else {
            &[]
        }
    }
}

/// Whether this FFmpeg was built with the device type.
fn compiled_in(kind: HwKind) -> bool {
    let mut t = ffi::AV_HWDEVICE_TYPE_NONE;
    loop {
        // SAFETY: plain iteration over FFmpeg's static list.
        t = unsafe { ffi::av_hwdevice_iterate_types(t) };
        if t == ffi::AV_HWDEVICE_TYPE_NONE {
            return false;
        }
        if t == kind.device_type() {
            return true;
        }
    }
}

/// A device context reference (`AVBufferRef`), released on drop.
pub(crate) struct Device(*mut ffi::AVBufferRef);

// SAFETY: an AVBufferRef to a hardware device may be used and released from any thread.
unsafe impl Send for Device {}

impl Device {
    pub(crate) fn create(kind: HwKind) -> Option<Device> {
        if !compiled_in(kind) {
            return None;
        }
        let mut device = ptr::null_mut();
        // SAFETY: a null device name and options ask FFmpeg for the default device.
        let ret = unsafe {
            ffi::av_hwdevice_ctx_create(
                &mut device,
                kind.device_type(),
                ptr::null(),
                ptr::null_mut(),
                0,
            )
        };
        (ret >= 0 && !device.is_null()).then_some(Device(device))
    }

    /// A new reference for a decoder to own.
    pub(crate) fn new_ref(&self) -> *mut ffi::AVBufferRef {
        // SAFETY: `self.0` is a valid reference.
        unsafe { ffi::av_buffer_ref(self.0) }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: `self.0` is owned and released once.
        unsafe { ffi::av_buffer_unref(&mut self.0) };
    }
}

/// The hardware decoders this machine has, probed once per process by creating each
/// candidate's device (for `--debug-info` and for choosing a decoder).
pub fn hardware_decoders() -> Vec<HwKind> {
    static PROBED: OnceLock<Vec<HwKind>> = OnceLock::new();
    PROBED
        .get_or_init(|| {
            if crate::ffmpeg_ready().is_err() {
                return Vec::new();
            }
            HwKind::candidates()
                .iter()
                .copied()
                .filter(|&kind| Device::create(kind).is_some())
                .collect()
        })
        .clone()
}

/// The hardware pixel format `codec` decodes into with `kind`, if it can.
// The `AV_CODEC_HW_CONFIG_METHOD_*` constants are `u32` in the Linux bindings and `i32` in the
// Windows (MSVC) ones, so the cast is needed on one and a no-op on the other.
#[allow(clippy::unnecessary_cast)]
pub(crate) fn hw_format(codec: *const ffi::AVCodec, kind: HwKind) -> Option<ffi::AVPixelFormat> {
    for i in 0.. {
        // SAFETY: `codec` is a valid codec; FFmpeg returns null past the last configuration.
        let config = unsafe { ffi::avcodec_get_hw_config(codec, i) };
        if config.is_null() {
            return None;
        }
        // SAFETY: non-null configurations are valid static data.
        let config = unsafe { &*config };
        if config.methods & ffi::AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32 != 0
            && config.device_type == kind.device_type()
        {
            return Some(config.pix_fmt);
        }
    }
    None
}

/// The decoder's `get_format`: the hardware format stored in `opaque` when offered, else the
/// first software format (FFmpeg asks again without the hardware format when the hardware
/// cannot decode the stream).
pub(crate) unsafe extern "C" fn get_format(
    ctx: *mut ffi::AVCodecContext,
    formats: *const ffi::AVPixelFormat,
) -> ffi::AVPixelFormat {
    // SAFETY: FFmpeg passes its context and a list ended by AV_PIX_FMT_NONE.
    unsafe {
        let wanted = (*ctx).opaque as isize as ffi::AVPixelFormat;
        let mut first_software = ffi::AV_PIX_FMT_NONE;
        let mut p = formats;
        while *p != ffi::AV_PIX_FMT_NONE {
            if *p == wanted {
                return wanted;
            }
            let desc = ffi::av_pix_fmt_desc_get(*p);
            let hwaccel =
                !desc.is_null() && (*desc).flags & ffi::AV_PIX_FMT_FLAG_HWACCEL as u64 != 0;
            if !hwaccel && first_software == ffi::AV_PIX_FMT_NONE {
                first_software = *p;
            }
            p = p.add(1);
        }
        first_software
    }
}

/// Stores the wanted hardware format where [`get_format`] finds it.
pub(crate) fn opaque_for(format: ffi::AVPixelFormat) -> *mut c_void {
    format as isize as *mut c_void
}

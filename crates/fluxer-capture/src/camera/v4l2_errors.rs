//! The kernel's `errno` of a V4L2 call → [`CameraError`] (Camera 10; *camera spikes §1.5*).
//! Pure, compiled and tested on every OS; the numbers are Linux's (`asm-generic/errno-base.h`),
//! written here so that the table needs no `libc`.
//!
//! | `errno` | Where it shows | Error |
//! |---|---|---|
//! | `EBUSY` | `open` on single-open drivers; `VIDIOC_S_FMT`, `VIDIOC_S_PARM`, `VIDIOC_REQBUFS`, `VIDIOC_STREAMON` while another file handle owns the queue | [`CameraError::Busy`] |
//! | `EACCES`, `EPERM` | `open` without permission (not in `video`, no logind ACL; an LSM) | [`CameraError::NotAllowed`] |
//! | `ENOENT`, `ENODEV`, `ENXIO` | `open` of a node udev removed, or that is unregistered | [`CameraError::NotFound`] |
//! | anything else | | [`CameraError::Backend`] with the call and the `errno`'s name |
//!
//! `ENODEV` once streaming is not an error of `start` but the end of the session
//! ([`is_device_gone`] → `Ended(DeviceLost)`).

use super::CameraError;

pub const EPERM: i32 = 1;
pub const ENOENT: i32 = 2;
pub const EINTR: i32 = 4;
pub const EIO: i32 = 5;
pub const ENXIO: i32 = 6;
pub const EAGAIN: i32 = 11;
pub const ENOMEM: i32 = 12;
pub const EACCES: i32 = 13;
pub const EBUSY: i32 = 16;
pub const ENODEV: i32 = 19;
pub const EINVAL: i32 = 22;
pub const ENOTTY: i32 = 25;
pub const ENOSPC: i32 = 28;
pub const EPIPE: i32 = 32;
pub const ENOLINK: i32 = 67;
pub const ETIMEDOUT: i32 = 110;

/// The `errno`'s symbolic name (`EBUSY`), `errno <n>` for one not in the table, `error` for
/// an error that carries none.
#[must_use]
pub fn name(errno: Option<i32>) -> std::borrow::Cow<'static, str> {
    let known = match errno {
        None => "error",
        Some(EPERM) => "EPERM",
        Some(ENOENT) => "ENOENT",
        Some(EINTR) => "EINTR",
        Some(EIO) => "EIO",
        Some(ENXIO) => "ENXIO",
        Some(EAGAIN) => "EAGAIN",
        Some(ENOMEM) => "ENOMEM",
        Some(EACCES) => "EACCES",
        Some(EBUSY) => "EBUSY",
        Some(ENODEV) => "ENODEV",
        Some(EINVAL) => "EINVAL",
        Some(ENOTTY) => "ENOTTY",
        Some(ENOSPC) => "ENOSPC",
        Some(EPIPE) => "EPIPE",
        Some(ENOLINK) => "ENOLINK",
        Some(ETIMEDOUT) => "ETIMEDOUT",
        Some(other) => return format!("errno {other}").into(),
    };
    known.into()
}

/// What `errno`, returned by `step` (`open`, `VIDIOC_S_FMT`, …) before the first frame, means
/// for [`super::CameraCapturer::start`].
#[must_use]
pub fn to_camera_error(errno: Option<i32>, step: &str) -> CameraError {
    match errno {
        Some(EBUSY) => CameraError::Busy,
        Some(EACCES | EPERM) => CameraError::NotAllowed,
        Some(ENOENT | ENODEV | ENXIO) => CameraError::NotFound,
        other => CameraError::Backend(format!("{step}: {}", name(other))),
    }
}

/// [`to_camera_error`] of an [`std::io::Error`] (its raw OS error).
#[must_use]
pub fn from_io(error: &std::io::Error, step: &str) -> CameraError {
    to_camera_error(error.raw_os_error(), step)
}

/// Whether `errno` during capture means the device is gone (unplugged, or the driver let it
/// go): the session ends with `Ended(DeviceLost)`.
#[must_use]
pub fn is_device_gone(errno: Option<i32>) -> bool {
    errno == Some(ENODEV)
}

/// Whether `errno` during capture is worth another try (an interrupted wait).
#[must_use]
pub fn is_transient(errno: Option<i32>) -> bool {
    matches!(errno, Some(EINTR | EAGAIN))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_fallbacks() {
        assert_eq!(name(Some(EACCES)), "EACCES");
        assert_eq!(name(None), "error");
        assert_eq!(name(Some(-3)), "errno -3");
        assert_eq!(
            from_io(&std::io::Error::from_raw_os_error(EBUSY), "VIDIOC_STREAMON"),
            CameraError::Busy
        );
        assert!(is_transient(Some(EINTR)));
        assert!(!is_transient(Some(EIO)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn numbers_are_the_kernels() {
        // The OS's own text for each number, so that a typo in the table shows.
        let text = |n| std::io::Error::from_raw_os_error(n).to_string();
        assert!(text(EBUSY).contains("busy"), "{}", text(EBUSY));
        assert!(text(ENODEV).contains("No such device"), "{}", text(ENODEV));
        assert!(text(EACCES).contains("Permission denied"));
        assert!(text(ENOENT).contains("No such file"));
        assert!(text(ENOTTY).contains("ioctl"));
    }
}

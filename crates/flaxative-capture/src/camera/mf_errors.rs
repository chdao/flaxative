//! Media Foundation `HRESULT`s → [`CameraError`] (Camera 2, *spikes §2*): a pure table,
//! compiled and tested on every OS, that the Windows back end (Camera 11) applies to what
//! `IMFActivate::ActivateObject`, `MFCreateSourceReaderFromMediaSource`,
//! `IMFSourceReader::SetCurrentMediaType` and `ReadSample` return.
//!
//! Three situations must be told apart (spec §11): the camera is held by another program
//! ([`MfFailure::Busy`]), the OS refused access ([`MfFailure::NotAllowed`], Settings →
//! Privacy → Camera → "Let desktop apps access your camera"), and the camera is not there
//! any more ([`MfFailure::Gone`]: never plugged, unplugged before activation, or removed
//! while capturing). Everything else is [`MfFailure::Other`] and becomes
//! [`CameraError::Backend`] with the code and, when known, its name.
//!
//! The codes are Microsoft's (the `windows` crate 0.62 constants; a Windows-only test checks
//! that the numbers below are the crate's). Which code a real camera gives in each situation
//! is documented only in part (*spikes §2* lists the sources and what only a machine can
//! answer), so the table is generous: every code that the documentation or the common
//! drivers use for a situation maps to it.

use super::CameraError;

/// What a failed Media Foundation call means for the camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfFailure {
    /// Another program holds the camera (or took it from us while capturing).
    Busy,
    /// The OS refused access (the privacy setting, or a policy).
    NotAllowed,
    /// The device is not there: not plugged, unplugged, or its symbolic link went away.
    Gone,
    /// Any other failure.
    Other,
}

/// One row of the table: the `HRESULT` as Windows prints it, its SDK name, its meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MfCode {
    /// The `HRESULT`, as an unsigned number (`0x80070005`).
    pub code: u32,
    /// The SDK's name for it (`E_ACCESSDENIED`, `HRESULT_FROM_WIN32(ERROR_BUSY)`).
    pub name: &'static str,
    /// What it means for the camera.
    pub failure: MfFailure,
}

/// The `HRESULT` of `HRESULT_FROM_WIN32(code)` for a non-zero Win32 error code.
const fn from_win32(code: u32) -> u32 {
    0x8007_0000 | (code & 0xFFFF)
}

/// Every `HRESULT` the camera back end gives a meaning to. Anything not listed is
/// [`MfFailure::Other`].
pub const TABLE: &[MfCode] = &[
    MfCode {
        code: 0x8007_0005,
        name: "E_ACCESSDENIED",
        failure: MfFailure::NotAllowed,
    },
    MfCode {
        code: 0xC00D_3EA3,
        name: "MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED",
        failure: MfFailure::Busy,
    },
    MfCode {
        code: 0xC00D_3704,
        name: "MF_E_HW_MFT_FAILED_START_STREAMING",
        failure: MfFailure::Busy,
    },
    MfCode {
        code: from_win32(32),
        name: "HRESULT_FROM_WIN32(ERROR_SHARING_VIOLATION)",
        failure: MfFailure::Busy,
    },
    MfCode {
        code: from_win32(2404),
        name: "HRESULT_FROM_WIN32(ERROR_DEVICE_IN_USE)",
        failure: MfFailure::Busy,
    },
    MfCode {
        code: from_win32(170),
        name: "HRESULT_FROM_WIN32(ERROR_BUSY)",
        failure: MfFailure::Busy,
    },
    MfCode {
        code: 0xC00D_3EA2,
        name: "MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED",
        failure: MfFailure::Gone,
    },
    MfCode {
        code: from_win32(1167),
        name: "HRESULT_FROM_WIN32(ERROR_DEVICE_NOT_CONNECTED)",
        failure: MfFailure::Gone,
    },
    MfCode {
        code: from_win32(1617),
        name: "HRESULT_FROM_WIN32(ERROR_DEVICE_REMOVED)",
        failure: MfFailure::Gone,
    },
    MfCode {
        code: from_win32(2),
        name: "HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)",
        failure: MfFailure::Gone,
    },
    MfCode {
        code: from_win32(1168),
        name: "HRESULT_FROM_WIN32(ERROR_NOT_FOUND)",
        failure: MfFailure::Gone,
    },
    MfCode {
        code: 0xC00D_ABE0,
        name: "MF_E_NO_CAPTURE_DEVICES_AVAILABLE",
        failure: MfFailure::Gone,
    },
    // Our own `IMFMediaSource::Shutdown` racing a read: not the camera's fault, named so
    // the log says what it was.
    MfCode {
        code: 0xC00D_3E85,
        name: "MF_E_SHUTDOWN",
        failure: MfFailure::Other,
    },
];

fn row(hr: i32) -> Option<&'static MfCode> {
    // The bit pattern of the `HRESULT`; `as` reinterprets, which is the point.
    let code = hr as u32;
    TABLE.iter().find(|row| row.code == code)
}

/// What `hr` (an `HRESULT`, as `windows_core::HRESULT.0`) means for the camera.
#[must_use]
pub fn classify(hr: i32) -> MfFailure {
    row(hr).map_or(MfFailure::Other, |row| row.failure)
}

/// The SDK name of `hr`, when the table knows it.
#[must_use]
pub fn name(hr: i32) -> Option<&'static str> {
    row(hr).map(|row| row.name)
}

/// The [`CameraError`] for a failure to list, activate or start a camera: `Gone` is
/// [`CameraError::NotFound`], anything unknown is [`CameraError::Backend`] carrying the code
/// (`"Media Foundation error 0x80004005"`, with the name after it when the table has one).
#[must_use]
pub fn to_camera_error(hr: i32) -> CameraError {
    match classify(hr) {
        MfFailure::Busy => CameraError::Busy,
        MfFailure::NotAllowed => CameraError::NotAllowed,
        MfFailure::Gone => CameraError::NotFound,
        MfFailure::Other => {
            let code = hr as u32;
            CameraError::Backend(match name(hr) {
                Some(name) => format!("Media Foundation error 0x{code:08X} ({name})"),
                None => format!("Media Foundation error 0x{code:08X}"),
            })
        }
    }
}

/// Whether `hr`, returned by `ReadSample` (or carried by `MF_SOURCE_READERF_ERROR`) while
/// capturing, means the device went away: the session then ends with
/// `CameraOutput::Ended(CameraEnd::DeviceLost)` rather than an error.
#[must_use]
pub fn is_device_lost(hr: i32) -> bool {
    classify(hr) == MfFailure::Gone
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hr(code: u32) -> i32 {
        code as i32
    }

    #[test]
    fn hresult_table_maps_busy_denied_gone() {
        // Busy: preempted by another app, the driver refusing to stream, sharing violations.
        for code in [
            0xC00D_3EA3, // MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED
            0xC00D_3704, // MF_E_HW_MFT_FAILED_START_STREAMING
            0x8007_0020, // HRESULT_FROM_WIN32(ERROR_SHARING_VIOLATION)
            0x8007_0964, // HRESULT_FROM_WIN32(ERROR_DEVICE_IN_USE)
            0x8007_00AA, // HRESULT_FROM_WIN32(ERROR_BUSY)
        ] {
            assert_eq!(classify(hr(code)), MfFailure::Busy, "{code:#X}");
            assert_eq!(to_camera_error(hr(code)), CameraError::Busy, "{code:#X}");
            assert!(!is_device_lost(hr(code)));
        }
        // Not allowed: the privacy switch.
        assert_eq!(classify(hr(0x8007_0005)), MfFailure::NotAllowed);
        assert_eq!(to_camera_error(hr(0x8007_0005)), CameraError::NotAllowed);
        assert!(!is_device_lost(hr(0x8007_0005)));
        // Gone: invalidated, unplugged, removed, its symbolic link unknown, none at all.
        for code in [
            0xC00D_3EA2, // MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED
            0x8007_048F, // HRESULT_FROM_WIN32(ERROR_DEVICE_NOT_CONNECTED)
            0x8007_0651, // HRESULT_FROM_WIN32(ERROR_DEVICE_REMOVED)
            0x8007_0002, // HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)
            0x8007_0490, // HRESULT_FROM_WIN32(ERROR_NOT_FOUND)
            0xC00D_ABE0, // MF_E_NO_CAPTURE_DEVICES_AVAILABLE
        ] {
            assert_eq!(classify(hr(code)), MfFailure::Gone, "{code:#X}");
            assert_eq!(
                to_camera_error(hr(code)),
                CameraError::NotFound,
                "{code:#X}"
            );
            assert!(is_device_lost(hr(code)), "{code:#X}");
        }
        assert_eq!(
            name(hr(0xC00D_3EA3)),
            Some("MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED")
        );
        assert_eq!(name(hr(0x8007_0005)), Some("E_ACCESSDENIED"));
    }

    #[test]
    fn unknown_hresult_is_backend_error() {
        // E_FAIL: not in the table.
        assert_eq!(classify(hr(0x8000_4005)), MfFailure::Other);
        assert_eq!(name(hr(0x8000_4005)), None);
        assert_eq!(
            to_camera_error(hr(0x8000_4005)),
            CameraError::Backend("Media Foundation error 0x80004005".into())
        );
        assert!(!is_device_lost(hr(0x8000_4005)));
        // A known code that means none of the three keeps its name in the text.
        assert_eq!(classify(hr(0xC00D_3E85)), MfFailure::Other);
        assert_eq!(
            to_camera_error(hr(0xC00D_3E85)),
            CameraError::Backend("Media Foundation error 0xC00D3E85 (MF_E_SHUTDOWN)".into())
        );
        // A success code is not an error the table knows.
        assert_eq!(classify(0), MfFailure::Other);
    }

    #[test]
    fn table_has_no_duplicate_codes() {
        let mut codes: Vec<u32> = TABLE.iter().map(|row| row.code).collect();
        codes.sort_unstable();
        let len = codes.len();
        codes.dedup();
        assert_eq!(codes.len(), len);
        assert_eq!(from_win32(5), 0x8007_0005);
    }

    /// The numbers above are the SDK's: checked against the `windows` crate where it exists.
    #[cfg(windows)]
    #[test]
    fn table_codes_are_the_sdks() {
        use windows::Win32::Foundation::{
            E_ACCESSDENIED, ERROR_BUSY, ERROR_DEVICE_IN_USE, ERROR_DEVICE_NOT_CONNECTED,
            ERROR_DEVICE_REMOVED, ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND, ERROR_SHARING_VIOLATION,
        };
        use windows::Win32::Media::MediaFoundation::{
            MF_E_HW_MFT_FAILED_START_STREAMING, MF_E_NO_CAPTURE_DEVICES_AVAILABLE, MF_E_SHUTDOWN,
            MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED, MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED,
        };
        use windows_core::HRESULT;

        let sdk: [(HRESULT, &str); 13] = [
            (E_ACCESSDENIED, "E_ACCESSDENIED"),
            (
                MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED,
                "MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED",
            ),
            (
                MF_E_HW_MFT_FAILED_START_STREAMING,
                "MF_E_HW_MFT_FAILED_START_STREAMING",
            ),
            (
                HRESULT::from_win32(ERROR_SHARING_VIOLATION.0),
                "HRESULT_FROM_WIN32(ERROR_SHARING_VIOLATION)",
            ),
            (
                HRESULT::from_win32(ERROR_DEVICE_IN_USE.0),
                "HRESULT_FROM_WIN32(ERROR_DEVICE_IN_USE)",
            ),
            (
                HRESULT::from_win32(ERROR_BUSY.0),
                "HRESULT_FROM_WIN32(ERROR_BUSY)",
            ),
            (
                MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED,
                "MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED",
            ),
            (
                HRESULT::from_win32(ERROR_DEVICE_NOT_CONNECTED.0),
                "HRESULT_FROM_WIN32(ERROR_DEVICE_NOT_CONNECTED)",
            ),
            (
                HRESULT::from_win32(ERROR_DEVICE_REMOVED.0),
                "HRESULT_FROM_WIN32(ERROR_DEVICE_REMOVED)",
            ),
            (
                HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0),
                "HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)",
            ),
            (
                HRESULT::from_win32(ERROR_NOT_FOUND.0),
                "HRESULT_FROM_WIN32(ERROR_NOT_FOUND)",
            ),
            (
                MF_E_NO_CAPTURE_DEVICES_AVAILABLE,
                "MF_E_NO_CAPTURE_DEVICES_AVAILABLE",
            ),
            (MF_E_SHUTDOWN, "MF_E_SHUTDOWN"),
        ];
        for (code, expected) in sdk {
            assert_eq!(name(code.0), Some(expected), "{:#X}", code.0 as u32);
        }
        assert_eq!(sdk.len(), TABLE.len());
    }
}

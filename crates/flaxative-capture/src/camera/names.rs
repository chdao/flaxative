//! Camera names made presentable (Camera spec §7.2, inventory row 13), as the original cleans
//! its video device labels (`cleanVideoDeviceLabel` and its patterns,
//! `fluxer_app/src/features/voice/utils/VoiceDeviceManager.ts:118-198` in the fork): a USB
//! `(vvvv:pppp)` suffix is removed, and a label that is the device id, contains it, or looks
//! like an id or a path (a bare `vvvv:pppp`, a UUID, an opaque token of 24 characters or
//! more, `\\?\…` or `scheme:/…`) is blanked. A blank name is shown as "Camera" (the
//! original's fallback, `formatFallbackCameraLabel`, `VoiceMessageDescriptors.ts:283`).
//!
//! One addition for a native client: a label that starts with `/` (a Linux device path such
//! as `/dev/video0`) is a path too, and blanked.

/// The name shown for a camera whose own name is blank or looks like an id (the original's
/// `CAMERA_DESCRIPTOR`, "Camera").
pub const FALLBACK: &str = "Camera";

/// `raw` cleaned as the original cleans a video device label, for the device whose id is
/// `id`; empty when the label is blank or looks like an id or a path.
#[must_use]
pub fn clean(raw: &str, id: &str) -> String {
    let label = strip_usb_id_suffix(raw.trim()).trim();
    if label.is_empty() {
        return String::new();
    }
    let id = id.trim();
    if !id.is_empty() && (label == id || (id.chars().count() >= 8 && label.contains(id))) {
        return String::new();
    }
    if is_usb_id(label)
        || is_uuid(label)
        || is_opaque(label)
        || is_device_path(label)
        || label.starts_with('/')
    {
        return String::new();
    }
    label.to_string()
}

/// [`clean`], or [`FALLBACK`] when that is empty: the name a [`super::CameraDevice`] carries.
#[must_use]
pub fn display(raw: &str, id: &str) -> String {
    let name = clean(raw, id);
    if name.is_empty() {
        FALLBACK.to_string()
    } else {
        name
    }
}

/// `vvvv:pppp`, four hex digits each (`USB_HARDWARE_ID_LABEL`).
fn is_usb_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 9
        && b[4] == b':'
        && b[..4].iter().all(u8::is_ascii_hexdigit)
        && b[5..].iter().all(u8::is_ascii_hexdigit)
}

/// `label` without a trailing `(vvvv:pppp)` and the spaces before it
/// (`USB_HARDWARE_ID_SUFFIX`).
fn strip_usb_id_suffix(label: &str) -> &str {
    let Some(rest) = label.strip_suffix(')') else {
        return label;
    };
    let Some(at) = rest.len().checked_sub(10) else {
        return label;
    };
    let (Some(before), Some(tail)) = (rest.get(..at), rest.get(at..)) else {
        return label;
    };
    match tail.strip_prefix('(') {
        Some(id) if is_usb_id(id) => before.trim_end(),
        _ => label,
    }
}

/// A UUID of versions 1 to 5, optionally in braces or parentheses (`UUID_DEVICE_LABEL`).
fn is_uuid(s: &str) -> bool {
    let s = s.strip_prefix(['{', '(']).unwrap_or(s);
    let s = s.strip_suffix([')', '}']).unwrap_or(s);
    let groups: Vec<&str> = s.split('-').collect();
    let hex = |g: &str, n: usize| g.len() == n && g.bytes().all(|b| b.is_ascii_hexdigit());
    groups.len() == 5
        && hex(groups[0], 8)
        && hex(groups[1], 4)
        && hex(groups[2], 4)
        && hex(groups[3], 4)
        && hex(groups[4], 12)
        && matches!(groups[2].as_bytes()[0], b'1'..=b'5')
        && matches!(
            groups[3].as_bytes()[0].to_ascii_lowercase(),
            b'8' | b'9' | b'a' | b'b'
        )
}

/// 24 or more of `[a-z0-9+/=_:-]`, any case (`OPAQUE_DEVICE_LABEL`).
fn is_opaque(s: &str) -> bool {
    s.len() >= 24
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b':' | b'-')
        })
}

/// `\\?\…` or `<letters>:/…` (`DEVICE_PATH_LABEL`).
fn is_device_path(s: &str) -> bool {
    if s.starts_with(r"\\?\") {
        return true;
    }
    let letters = s.bytes().take_while(u8::is_ascii_alphabetic).count();
    letters > 0 && s.as_bytes()[letters..].starts_with(b":/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_suffix_is_removed() {
        assert_eq!(
            clean("HD Pro Webcam C920 (046d:082d)", "x"),
            "HD Pro Webcam C920"
        );
        assert_eq!(clean("  Cam(046D:082D)  ", "x"), "Cam");
        assert_eq!(clean("Cam (046d:082)", "x"), "Cam (046d:082)");
        assert_eq!(clean("Cam (zzzz:082d)", "x"), "Cam (zzzz:082d)");
    }

    #[test]
    fn ids_and_paths_are_blanked() {
        for raw in [
            "",
            "   ",
            "046d:082d",
            "{3f2504e0-4f89-41d3-9a0c-0305e82c3301}",
            "3F2504E0-4F89-41D3-9A0C-0305E82C3301",
            "abcdefghijklmnopqrstuvwxyz012345",
            r"\\?\usb#vid_046d&pid_082d#123#{e5323777}",
            "file:/dev/video0",
            "/dev/video0",
        ] {
            assert_eq!(clean(raw, "some-id"), "", "{raw:?}");
            assert_eq!(display(raw, "some-id"), FALLBACK, "{raw:?}");
        }
        // The label is the id, or contains an id of 8 characters or more.
        assert_eq!(clean("usb-cam-1", "usb-cam-1"), "");
        assert_eq!(clean("Camera usb-cam-12345", "usb-cam-12345"), "");
        assert_eq!(clean("Cam abc", "abc"), "Cam abc");
    }

    #[test]
    fn ordinary_names_are_kept() {
        for raw in [
            "Integrated Camera",
            "Logitech BRIO",
            "USB Video: USB Video",
            "Cam Link 4K",
            "UVC Camera 1234-5678",
            // Not a UUID (version digit 6), and with a space, not an opaque token.
            "3f2504e0-4f89-61d3-9a0c-0305e82c3301 x",
        ] {
            assert_eq!(clean(raw, "/dev/v4l/by-id/x"), raw.trim(), "{raw:?}");
        }
        assert_eq!(display("Integrated Camera", ""), "Integrated Camera");
    }
}

//! Windows: the reduced-motion setting is "Animation effects" (Settings → Accessibility →
//! Visual effects), which is `SPI_GETCLIENTAREAANIMATION`.

use ::windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use ::windows::core::BOOL;

/// Whether motion is reduced: animation effects off. `None` when Windows does not answer.
pub(super) fn reduced_motion() -> Option<bool> {
    let mut animations = BOOL(1);
    // SAFETY: `SPI_GETCLIENTAREAANIMATION` writes one `BOOL` through `pvparam`, which points
    // at `animations`, a live, aligned `BOOL` on this stack frame; `uiparam` is unused (0) and
    // no flag asks for a write to the user's profile.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut animations).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.ok().map(|()| !animations.as_bool())
}

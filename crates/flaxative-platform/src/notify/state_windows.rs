//! Whether Windows lets a notification sound play now (Desktop shell 24, spec §9): the
//! original's `getWindowsNotificationSoundPolicy` (`D/NotificationState.ts:165-175`), which asks
//! `SHQueryUserNotificationState` through the fork's `win-shell` addon
//! (`fluxer_desktop/native/win-shell/src/lib.rs:225-239`, ba98441b4).
//!
//! [`UserNotificationState`] and its mapping are plain data, compiled and tested on every OS;
//! only [`sound_allowed`] calls Windows.

/// `SHQueryUserNotificationState`'s answer, as the fork's `win-shell` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UserNotificationState {
    /// `QUNS_NOT_PRESENT` (1): a screen saver, the lock screen or fast user switching.
    NotPresent,
    /// `QUNS_BUSY` (2): a full-screen application.
    Busy,
    /// `QUNS_RUNNING_D3D_FULL_SCREEN` (3): a full-screen Direct3D application.
    RunningD3dFullScreen,
    /// `QUNS_PRESENTATION_MODE` (4): presentation settings are on.
    PresentationMode,
    /// `QUNS_ACCEPTS_NOTIFICATIONS` (5): nothing in the way.
    AcceptsNotifications,
    /// `QUNS_QUIET_TIME` (6): Focus assist (quiet hours) is on.
    QuietTime,
    /// `QUNS_APP` (7): a Windows Store app is in front.
    App,
    /// Any other value.
    Unknown,
}

impl UserNotificationState {
    /// The state of a `QUERY_USER_NOTIFICATION_STATE` value.
    #[must_use]
    pub fn from_raw(value: i32) -> Self {
        match value {
            1 => Self::NotPresent,
            2 => Self::Busy,
            3 => Self::RunningD3dFullScreen,
            4 => Self::PresentationMode,
            5 => Self::AcceptsNotifications,
            6 => Self::QuietTime,
            7 => Self::App,
            _ => Self::Unknown,
        }
    }

    /// The fork's label (`win-shell`'s `get_user_notification_state`).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::NotPresent => "not-present",
            Self::Busy => "busy",
            Self::RunningD3dFullScreen => "running-d3d-full-screen",
            Self::PresentationMode => "presentation-mode",
            Self::AcceptsNotifications => "accepts-notifications",
            Self::QuietTime => "quiet-time",
            Self::App => "app",
            Self::Unknown => "unknown",
        }
    }

    /// Whether a sound may play: not while away, presenting or in quiet hours
    /// (`WINDOWS_SUPPRESSING_STATES`); every other state, including a full-screen game, lets
    /// it play, as the original.
    #[must_use]
    pub fn allows_sound(self) -> bool {
        !matches!(
            self,
            Self::NotPresent | Self::PresentationMode | Self::QuietTime
        )
    }
}

/// Asks Windows; true when it cannot answer (the original's `!state`).
#[cfg(windows)]
pub(super) fn sound_allowed() -> bool {
    // SAFETY: `SHQueryUserNotificationState` only writes the state it returns; it takes no
    // pointer of ours and has no thread or apartment requirement.
    match unsafe { ::windows::Win32::UI::Shell::SHQueryUserNotificationState() } {
        Ok(state) => UserNotificationState::from_raw(state.0).allows_sound(),
        Err(_) => true,
    }
}

#[cfg(all(test, windows))]
mod tests {
    use ::windows::Win32::UI::Shell::{
        QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE,
        QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN,
    };

    use super::UserNotificationState;

    /// The values `from_raw` maps are the SDK's.
    #[test]
    fn raw_values_are_the_sdks() {
        for (raw, state) in [
            (QUNS_NOT_PRESENT, UserNotificationState::NotPresent),
            (QUNS_BUSY, UserNotificationState::Busy),
            (
                QUNS_RUNNING_D3D_FULL_SCREEN,
                UserNotificationState::RunningD3dFullScreen,
            ),
            (
                QUNS_PRESENTATION_MODE,
                UserNotificationState::PresentationMode,
            ),
            (
                QUNS_ACCEPTS_NOTIFICATIONS,
                UserNotificationState::AcceptsNotifications,
            ),
            (QUNS_QUIET_TIME, UserNotificationState::QuietTime),
            (QUNS_APP, UserNotificationState::App),
        ] {
            assert_eq!(UserNotificationState::from_raw(raw.0), state);
        }
    }

    /// Asks the real system and prints the answer. Opt-in, `FLUXER_DESKTOP_TESTS=1`.
    #[test]
    fn real_notification_state() {
        if std::env::var_os("FLUXER_DESKTOP_TESTS").is_none() {
            return;
        }
        eprintln!("sound allowed: {}", super::sound_allowed());
    }
}

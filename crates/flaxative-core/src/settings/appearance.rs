//! The appearance rules (Settings spec §6.3, §7.1, §7.3): which theme is drawn, how the
//! theme choice is stored, the zoom steps, the chat font size, the space between message
//! groups and the avatars of the dense layout.
//!
//! The rules are pure functions. The page's changes that need one are
//! [`AppearanceAction`]s ([`SettingsAction::Appearance`]); each becomes the ordinary writes
//! of Settings 5 ([`SettingsAction::Write`], [`SettingsAction::WritePrefs`],
//! [`SettingsAction::Local`]), applied after the event that asked for them: there is no
//! second write path.
//!
//! The window's appearance belongs to one account, the appearance account: the first in
//! rail order (multi-instance plan, decision 11). An [`AppearanceAction`] picked on any
//! account comes back from its store as [`MachineRequest::AppearanceWrite`](crate::MachineRequest::AppearanceWrite);
//! the [`Client`](crate::Client) resolves it against the appearance account's settings and
//! sends the synced writes to that account's queue (a store on its own is its own appearance
//! account). What the window draws is [`Resolved`], kept in
//! [`Machine::appearance`](crate::Machine::appearance).

use fluxer_proto::Theme;
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::prefs::{AccessibilityPrefs, AccessibilityValues};

use super::SettingsAction;
use super::local::{AppearanceLocal, LocalChange, ZOOM_DEFAULT, ZOOM_MAX, ZOOM_MIN};
use super::queue::{PrefsChange, SettingsQueue};

/// The desktop's colour scheme, as the UI learns it from the system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SystemScheme {
    Dark,
    Light,
    /// The system says nothing, or prefers neither.
    #[default]
    NoPreference,
}

/// The theme drawn for `choice` (`Theme.resolvePreference`): System is Dark when the
/// desktop prefers dark, else Light (the original's `systemPrefersDark` starts false);
/// every other choice is itself. Never [`Theme::System`].
#[must_use]
pub fn effective(choice: Theme, system: SystemScheme) -> Theme {
    match (choice, system) {
        (Theme::System, SystemScheme::Dark) => Theme::Dark,
        (Theme::System, SystemScheme::Light | SystemScheme::NoPreference) => Theme::Light,
        (choice, _) => choice,
    }
}

/// The theme chosen (`AccountTheme.themePreference`): the account's while "Sync theme
/// across devices" is on, else this machine's.
#[must_use]
pub fn choice(account: Theme, local: &AppearanceLocal) -> Theme {
    if local.theme_sync {
        account
    } else {
        local.local_theme
    }
}

// --- Zoom ---------------------------------------------------------------------------------

/// The step of Ctrl + and Ctrl − (`ZOOM_KEYBOARD_STEP_PCT`, `Accessibility.ts:38`).
pub const ZOOM_STEP: u16 = 10;

/// The zoom after Ctrl + (`up`) or Ctrl − (`nextZoomLevel`, `Accessibility.ts:124-132`): the
/// next multiple of [`ZOOM_STEP`] in that direction, within 50–200.
#[must_use]
pub fn next_zoom(current: u16, up: bool) -> u16 {
    let current = current.clamp(ZOOM_MIN, ZOOM_MAX);
    let target = if up {
        (current + 1).div_ceil(ZOOM_STEP) * ZOOM_STEP
    } else {
        (current - 1) / ZOOM_STEP * ZOOM_STEP
    };
    target.clamp(ZOOM_MIN, ZOOM_MAX)
}

// --- Chat font size -----------------------------------------------------------------------

/// "Chat font size"'s stops, in px (`FONT_SIZE_OPTIONS`, `ScalingTab.tsx:44`).
pub const FONT_SIZE_STOPS: [u8; 7] = [12, 14, 15, 16, 18, 20, 24];
/// The default chat font size (`DEFAULT_FONT_SIZE_PX`, `Accessibility.ts:96`).
pub const FONT_SIZE_DEFAULT: f64 = 16.0;
/// The least font size the account may hold (`FONT_SIZE_MIN`, `Accessibility.ts:94`).
pub const FONT_SIZE_MIN: f64 = 8.0;
/// The greatest (`FONT_SIZE_MAX`, `Accessibility.ts:95`).
pub const FONT_SIZE_MAX: f64 = 48.0;

/// `clampFontSize` (`Accessibility.ts:102-105`): 8–48; not a number is 16.
#[must_use]
pub fn clamp_font_size(size: f64) -> f64 {
    if size.is_finite() {
        size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX)
    } else {
        FONT_SIZE_DEFAULT
    }
}

/// The stop the page's slider shows for `size` (`getNearestFontSize`,
/// `ScalingTab.tsx:46-57`): the nearest of [`FONT_SIZE_STOPS`] to the clamped size, the
/// lower on a tie.
#[must_use]
pub fn font_size_stop(size: f64) -> u8 {
    nearest(&FONT_SIZE_STOPS, clamp_font_size(size))
}

// --- Space between message groups ---------------------------------------------------------

/// "Space between message groups"'s stops, in px (`MESSAGE_GROUP_SPACING_OPTIONS`,
/// `MessagesTab.tsx:91`).
pub const GROUP_SPACING_STOPS: [u8; 5] = [0, 4, 8, 16, 24];
/// Comfy's default spacing (`COMFY_MESSAGE_GROUP_SPACING_DEFAULT`, `MessageGroupSpacing.ts:3`).
pub const COMFY_GROUP_SPACING_DEFAULT: f64 = 16.0;
/// Dense's (`COMPACT_MESSAGE_GROUP_SPACING_DEFAULT`, `MessageGroupSpacing.ts:4`).
pub const DENSE_GROUP_SPACING_DEFAULT: f64 = 0.0;
/// The greatest spacing the account may hold (`MESSAGE_GROUP_SPACING_MAX`,
/// `Accessibility.ts:98`; the least is 0).
pub const GROUP_SPACING_MAX: f64 = 64.0;

/// `clampMessageGroupSpacing` (`Accessibility.ts:107-110`): 0–64; not a number is `fallback`.
#[must_use]
pub fn clamp_group_spacing(spacing: f64, fallback: f64) -> f64 {
    if spacing.is_finite() {
        spacing.clamp(0.0, GROUP_SPACING_MAX)
    } else {
        fallback
    }
}

/// The default spacing of a mode (`getDefaultMessageGroupSpacing`).
#[must_use]
pub const fn default_group_spacing(compact: bool) -> f64 {
    if compact {
        DENSE_GROUP_SPACING_DEFAULT
    } else {
        COMFY_GROUP_SPACING_DEFAULT
    }
}

/// The stop the page's slider shows (`getNearestMessageGroupSpacing`,
/// `MessagesTab.tsx:94-105`): the nearest of [`GROUP_SPACING_STOPS`], the lower on a tie.
#[must_use]
pub fn group_spacing_stop(spacing: f64) -> u8 {
    nearest(&GROUP_SPACING_STOPS, clamp_group_spacing(spacing, 0.0))
}

/// The two modes' spacings as the original reads the block (`applyMessage`,
/// `Accessibility.ts:934-948`): each clamped; a block with Comfy's member and without
/// Dense's holds the legacy single spacing (`migrateLegacyMessageGroupSpacing`,
/// `MessageGroupSpacing.ts:34-49`): at Comfy's default both modes take their defaults,
/// otherwise both take it.
#[must_use]
pub fn group_spacings(prefs: &AccessibilityPrefs) -> (f64, f64) {
    let mut comfy = COMFY_GROUP_SPACING_DEFAULT;
    let mut dense = DENSE_GROUP_SPACING_DEFAULT;
    if let Some(spacing) = prefs.message_group_spacing {
        let spacing = clamp_group_spacing(spacing, comfy);
        if prefs.compact_message_group_spacing.is_none() {
            // `migrateLegacyMessageGroupSpacing(spacing, false)`.
            if (spacing - COMFY_GROUP_SPACING_DEFAULT).abs() >= f64::EPSILON {
                comfy = spacing;
                dense = spacing;
            }
        } else {
            comfy = spacing;
        }
    }
    if let Some(spacing) = prefs.compact_message_group_spacing {
        dense = clamp_group_spacing(spacing, dense);
    }
    (comfy, dense)
}

/// The writes of a new spacing for the mode shown (`getMessageGroupSpacingPatch`): that
/// mode's member, clamped. Over a legacy block (Comfy's member without Dense's), a Comfy
/// write also writes Dense's member as it reads now: the original writes every member it
/// owns, and without it Dense would read the new value as the legacy single spacing.
#[must_use]
pub fn group_spacing_changes(
    compact: bool,
    spacing: f64,
    prefs: &AccessibilityPrefs,
) -> Vec<PrefsChange> {
    let spacing = clamp_group_spacing(spacing, default_group_spacing(compact));
    if compact {
        return vec![PrefsChange::CompactMessageGroupSpacing(spacing)];
    }
    let mut changes = vec![PrefsChange::MessageGroupSpacing(spacing)];
    if prefs.compact_message_group_spacing.is_none() {
        let (_, dense) = group_spacings(prefs);
        changes.push(PrefsChange::CompactMessageGroupSpacing(dense));
    }
    changes
}

// --- Avatars ------------------------------------------------------------------------------

/// Whether message rows draw avatars: always in Comfy; in Dense unless "Hide user avatars"
/// (`show_user_avatars_in_compact_mode` off, its default) (`MessagesTab.tsx:288-300`).
#[must_use]
pub const fn show_avatars(compact: bool, values: &AccessibilityValues) -> bool {
    !compact || values.show_user_avatars_in_compact_mode
}

/// The write of "Hide user avatars" (the switch shows the member's opposite).
#[must_use]
pub const fn hide_avatars_change(hide: bool) -> PrefsChange {
    PrefsChange::ShowUserAvatarsInCompactMode(!hide)
}

// --- What the window draws ----------------------------------------------------------------

/// Everything the appearance rules resolve from an account's synced settings and this
/// machine's `[appearance]` table that changes how the window draws (multi-instance plan,
/// decision 11): the theme, its saturation, the zoom and the message list's display.
///
/// Under a [`Client`](crate::Client) it is the appearance account's (the first in rail
/// order), kept in [`Machine::appearance`](crate::Machine::appearance), so that another
/// account coming to the front changes none of it (multi-instance spec §6.5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    /// The theme chosen ([`choice`]): the account's while "Sync theme across devices" is on,
    /// else this machine's; may be [`Theme::System`], which [`effective`] resolves.
    pub theme: Theme,
    /// The synced preferences' saturation factor (1 while they are not known).
    pub saturation_factor: f64,
    /// `[appearance] zoom`, in percent.
    pub zoom: u16,
    /// Dense (`message_display_compact`) rather than Comfy.
    pub compact: bool,
    /// The chat font size, in px, clamped to 8–48.
    pub font_size: f64,
    /// Comfy's space between message groups, in px ([`group_spacings`]).
    pub message_group_spacing: f64,
    /// Dense's space between message groups, in px.
    pub compact_message_group_spacing: f64,
    /// "Hide user avatars" off: Dense rows draw avatars.
    pub show_user_avatars_in_compact_mode: bool,
}

/// What an account that has said nothing resolves to, on a machine whose table is not
/// read yet.
impl Default for Resolved {
    fn default() -> Self {
        resolved(&SettingsQueue::default(), &AppearanceLocal::default())
    }
}

/// What the window draws for the account whose settings are `queue`, on this machine's
/// `[appearance]` table `local`.
#[must_use]
pub fn resolved(queue: &SettingsQueue, local: &AppearanceLocal) -> Resolved {
    let account = queue
        .settings()
        .map(fluxer_proto::UserSettings::theme)
        .unwrap_or_default();
    let values = super::accessibility::values(queue.prefs().map(|prefs| &prefs.accessibility));
    Resolved {
        theme: choice(account, local),
        saturation_factor: values.saturation_factor,
        zoom: local.zoom,
        compact: queue
            .settings()
            .is_some_and(fluxer_proto::UserSettings::message_display_compact),
        font_size: values.font_size,
        message_group_spacing: values.message_group_spacing,
        compact_message_group_spacing: values.compact_message_group_spacing,
        show_user_avatars_in_compact_mode: values.show_user_avatars_in_compact_mode,
    }
}

// --- Actions ------------------------------------------------------------------------------

/// A change on the Themes and Appearance pages, or a zoom key, that needs a rule to become
/// its writes. Append-only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AppearanceAction {
    /// A swatch: the account's `theme` while syncing, else `[appearance] local_theme`.
    SetTheme(Theme),
    /// "Sync theme across devices". Turning it off keeps the theme shown as this machine's
    /// (`AccountTheme.setSyncAcrossDevices`); on, the account's theme is followed again.
    SetThemeSync(bool),
    /// Ctrl +.
    ZoomIn,
    /// Ctrl −.
    ZoomOut,
    /// Ctrl 0, and the slider's reset.
    ZoomReset,
    /// "Chat font size", in px; clamped to 8–48.
    SetFontSize(f64),
    /// "Space between message groups" of the mode shown, in px; clamped to 0–64.
    SetGroupSpacing(f64),
    /// Appended (multi-instance plan, Task 23): Comfy or Dense, the account's
    /// `message_display_compact`.
    SetCompact(bool),
    /// Appended (multi-instance plan, Task 23): "Hide user avatars" ([`hide_avatars_change`]).
    SetHideAvatars(bool),
    /// Appended (#1391): Accessibility → "Saturation", the factor from 0 to 1; clamped.
    SetSaturation(f64),
}

/// The writes `action` stands for, given the queue's view and this machine's table; none
/// before the local settings are loaded, and none that would change nothing.
pub(crate) fn resolve(
    action: AppearanceAction,
    queue: &SettingsQueue,
    local: Option<&AppearanceLocal>,
) -> Vec<SettingsAction> {
    let account = queue
        .settings()
        .map(fluxer_proto::UserSettings::theme)
        .unwrap_or_default();
    let prefs = queue.prefs().map(|prefs| &prefs.accessibility);
    let compact = queue
        .settings()
        .is_some_and(fluxer_proto::UserSettings::message_display_compact);
    match action {
        AppearanceAction::SetTheme(theme) => match local {
            Some(local) if !local.theme_sync => {
                vec![SettingsAction::Local(LocalChange::LocalTheme(theme))]
            }
            Some(_) => vec![SettingsAction::Write(Box::new(UserSettingsPatch {
                theme: Some(theme),
                ..UserSettingsPatch::default()
            }))],
            None => Vec::new(),
        },
        AppearanceAction::SetThemeSync(on) => match local {
            Some(local) if local.theme_sync == on => Vec::new(),
            Some(local) if !on => vec![
                SettingsAction::Local(LocalChange::LocalTheme(choice(account, local))),
                SettingsAction::Local(LocalChange::ThemeSync(false)),
            ],
            Some(_) => vec![SettingsAction::Local(LocalChange::ThemeSync(true))],
            None => Vec::new(),
        },
        AppearanceAction::ZoomIn | AppearanceAction::ZoomOut | AppearanceAction::ZoomReset => {
            let Some(local) = local else {
                return Vec::new();
            };
            let zoom = match action {
                AppearanceAction::ZoomIn => next_zoom(local.zoom, true),
                AppearanceAction::ZoomOut => next_zoom(local.zoom, false),
                _ => ZOOM_DEFAULT,
            };
            if zoom == local.zoom {
                Vec::new()
            } else {
                vec![SettingsAction::Local(LocalChange::Zoom(zoom))]
            }
        }
        AppearanceAction::SetFontSize(size) => {
            vec![SettingsAction::WritePrefs(vec![PrefsChange::FontSize(
                clamp_font_size(size),
            )])]
        }
        AppearanceAction::SetGroupSpacing(spacing) => {
            let absent = AccessibilityPrefs::default();
            vec![SettingsAction::WritePrefs(group_spacing_changes(
                compact,
                spacing,
                prefs.unwrap_or(&absent),
            ))]
        }
        AppearanceAction::SetCompact(compact) => {
            vec![SettingsAction::Write(Box::new(UserSettingsPatch {
                message_display_compact: Some(compact),
                ..UserSettingsPatch::default()
            }))]
        }
        AppearanceAction::SetHideAvatars(hide) => {
            vec![SettingsAction::WritePrefs(vec![hide_avatars_change(hide)])]
        }
        AppearanceAction::SetSaturation(factor) => {
            let factor = if factor.is_finite() {
                factor.clamp(0.0, 1.0)
            } else {
                1.0
            };
            vec![SettingsAction::WritePrefs(vec![
                PrefsChange::SaturationFactor(factor),
            ])]
        }
    }
}

/// The nearest of `stops` to `value`, the first on a tie.
fn nearest(stops: &[u8], value: f64) -> u8 {
    let mut best = stops[0];
    let mut distance = f64::INFINITY;
    for &stop in stops {
        let d = (f64::from(stop) - value).abs();
        if d < distance {
            best = stop;
            distance = d;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_takes_the_first_on_a_tie() {
        assert_eq!(nearest(&FONT_SIZE_STOPS, 17.0), 16);
        assert_eq!(nearest(&GROUP_SPACING_STOPS, 2.0), 0);
        assert_eq!(nearest(&GROUP_SPACING_STOPS, 20.0), 16);
    }

    #[test]
    fn a_zoom_out_of_range_steps_from_its_bound() {
        assert_eq!(next_zoom(10, true), 60);
        assert_eq!(next_zoom(400, false), 190);
    }

    #[test]
    fn the_spacing_of_a_dense_write_is_clamped() {
        let absent = AccessibilityPrefs::default();
        assert_eq!(
            group_spacing_changes(true, 100.0, &absent),
            vec![PrefsChange::CompactMessageGroupSpacing(64.0)]
        );
        assert_eq!(
            group_spacing_changes(false, f64::NAN, &absent),
            vec![
                PrefsChange::MessageGroupSpacing(16.0),
                PrefsChange::CompactMessageGroupSpacing(0.0)
            ],
            "an absent block reads as the defaults; both are written"
        );
    }
}

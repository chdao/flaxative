//! The overlay's machine-local settings (Overlay spec §5.1, §9): the `[overlay]` table of
//! `settings.toml`, in [`LocalSettings::overlay`](crate::LocalSettings::overlay).
//!
//! There is no original to copy: the defaults are the spec's recommended answers (§18 Q1-Q7).
//! The file is read value by value ([`OverlaySettings::apply_stored`]): a file from before the
//! overlay loads the defaults, a value this version does not know keeps the setting as it was,
//! and the opacity is brought into [`OPACITY_MIN`]`..=`[`OPACITY_MAX`].
//!
//! The registries are append-only (plan Global Constraints): a new setting goes at the end of
//! [`OverlaySettingKey::ALL`], a new value at the end of its enum's `ALL`.

use crate::voice::StoredValue;

/// The lowest opacity, in percent ("Opacity" slider, spec §9).
pub const OPACITY_MIN: u8 = 30;
/// The highest opacity, in percent.
pub const OPACITY_MAX: u8 = 100;
/// The opacity of a fresh profile, in percent.
pub const OPACITY_DEFAULT: u8 = 85;
/// The largest "Horizontal offset" and "Vertical offset", in logical pixels (#1059). The
/// panel never leaves its output whatever the offset: the back ends keep it on.
pub const OFFSET_MAX: u16 = 1000;

/// Generates `ALL`, `as_str` and `parse` for a stored enum.
macro_rules! stored_enum {
    ($name:ident, $count:literal, [$($variant:ident => $text:literal),+ $(,)?]) => {
        impl $name {
            /// Every value, in the order of the settings page (append-only).
            pub const ALL: [Self; $count] = [$(Self::$variant),+];

            /// The value's name in the `[overlay]` table.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            /// The value with this name; `None` for anything else.
            #[must_use]
            pub fn parse(text: &str) -> Option<Self> {
                Self::ALL.into_iter().find(|value| value.as_str() == text)
            }
        }
    };
}

/// The corner of the output the panel sits in ("Position").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OverlayCorner {
    /// Where Discord's sat, and clear of most games' minimaps and kill feeds (spec §18 Q2).
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

stored_enum!(OverlayCorner, 4, [
    TopLeft => "top_left",
    TopRight => "top_right",
    BottomLeft => "bottom_left",
    BottomRight => "bottom_right",
]);

/// The panel's size ("Size"): a factor over the content's own scale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OverlaySize {
    Small,
    #[default]
    Medium,
    Large,
}

stored_enum!(OverlaySize, 3, [
    Small => "small",
    Medium => "medium",
    Large => "large",
]);

impl OverlaySize {
    /// The factor the content is drawn at (spec §5.1): 0.85, 1.0, 1.25.
    #[must_use]
    pub const fn scale(self) -> f32 {
        match self {
            Self::Small => 0.85,
            Self::Medium => 1.0,
            Self::Large => 1.25,
        }
    }
}

/// Who the panel lists ("Show").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OverlayList {
    /// "Everyone in the call" (spec §18 Q3).
    #[default]
    Everyone,
    /// "Only people speaking".
    SpeakingOnly,
}

stored_enum!(OverlayList, 2, [
    Everyone => "everyone",
    SpeakingOnly => "speaking_only",
]);

/// When the panel is shown ("When"). Append-only: game activity added `GameRunning` (Game
/// activity spec §11), not a `GameFocused`, since focus cannot be known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShowWhen {
    /// "Only while Flaxative is not focused" (spec §18 Q4).
    #[default]
    Unfocused,
    /// "Whenever I am in a call". While a game is detected, still only over the game's
    /// window where the window in front is known (#1553).
    Always,
    /// "Only while a game is running" (Game activity spec §11). Needs detection on; without
    /// it, and until Game activity plan Task 6 gives it its row, as [`Self::Unfocused`].
    GameRunning,
}

stored_enum!(ShowWhen, 3, [
    Unfocused => "unfocused",
    Always => "always",
    GameRunning => "game_running",
]);

/// The overlay's settings (spec §5.1). [`Default`] is the spec's defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the page's switches, one field each, as the settings file stores them"
)]
pub struct OverlaySettings {
    /// "Show a voice overlay over games". Off by default (spec §18 Q1).
    pub enabled: bool,
    /// "Position".
    pub corner: OverlayCorner,
    /// "Size".
    pub size: OverlaySize,
    /// "Opacity", in percent, [`OPACITY_MIN`]`..=`[`OPACITY_MAX`].
    pub opacity: u8,
    /// "Show".
    pub list: OverlayList,
    /// "When".
    pub show_when: ShowWhen,
    /// "Show myself".
    pub show_self: bool,
    /// "Show camera and stream marks" (spec §18 Q7).
    pub media_marks: bool,
    /// "Show when someone joins or leaves" (spec §18 Q6).
    pub join_leave_notes: bool,
    /// "Show in screen captures". Off: kept out of captures where the OS can, hidden during
    /// a screen share where it cannot (spec §11, §18 Q5).
    pub in_captures: bool,
    /// "Display": the output's name, `None` for "Automatic".
    pub output: Option<String>,
    /// "Horizontal offset": logical pixels from the corner's side edge, beyond the 16 px
    /// margin, `0..=`[`OFFSET_MAX`] (#1059). Appended.
    pub offset_x: u16,
    /// "Vertical offset": logical pixels from the corner's top or bottom edge, beyond the
    /// margin, `0..=`[`OFFSET_MAX`] (#1059). Appended.
    pub offset_y: u16,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            corner: OverlayCorner::TopLeft,
            size: OverlaySize::Medium,
            opacity: OPACITY_DEFAULT,
            list: OverlayList::Everyone,
            show_when: ShowWhen::Unfocused,
            show_self: true,
            media_marks: true,
            join_leave_notes: true,
            in_captures: false,
            output: None,
            offset_x: 0,
            offset_y: 0,
        }
    }
}

/// One setting of [`OverlaySettings`], by its name in the `[overlay]` table. Append-only: a
/// new setting goes at the end of [`OverlaySettingKey::ALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverlaySettingKey {
    Enabled,
    Corner,
    Size,
    Opacity,
    List,
    ShowWhen,
    ShowSelf,
    MediaMarks,
    JoinLeaveNotes,
    InCaptures,
    Output,
    OffsetX,
    OffsetY,
}

stored_enum!(OverlaySettingKey, 13, [
    Enabled => "enabled",
    Corner => "corner",
    Size => "size",
    Opacity => "opacity",
    List => "list",
    ShowWhen => "show_when",
    ShowSelf => "show_self",
    MediaMarks => "media_marks",
    JoinLeaveNotes => "join_leave_notes",
    InCaptures => "in_captures",
    Output => "output",
    OffsetX => "offset_x",
    OffsetY => "offset_y",
]);

/// A change of one overlay setting, carried by
/// [`OverlayAction::Set`](super::OverlayAction::Set).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlaySettingChange {
    Enabled(bool),
    Corner(OverlayCorner),
    Size(OverlaySize),
    /// In percent; brought into [`OPACITY_MIN`]`..=`[`OPACITY_MAX`].
    Opacity(u8),
    List(OverlayList),
    ShowWhen(ShowWhen),
    ShowSelf(bool),
    MediaMarks(bool),
    JoinLeaveNotes(bool),
    InCaptures(bool),
    /// `None`: "Automatic".
    Output(Option<String>),
    /// In logical pixels; brought into `0..=`[`OFFSET_MAX`].
    OffsetX(u16),
    /// In logical pixels; brought into `0..=`[`OFFSET_MAX`].
    OffsetY(u16),
}

impl OverlaySettingChange {
    /// The setting it changes.
    #[must_use]
    pub const fn key(&self) -> OverlaySettingKey {
        match self {
            Self::Enabled(_) => OverlaySettingKey::Enabled,
            Self::Corner(_) => OverlaySettingKey::Corner,
            Self::Size(_) => OverlaySettingKey::Size,
            Self::Opacity(_) => OverlaySettingKey::Opacity,
            Self::List(_) => OverlaySettingKey::List,
            Self::ShowWhen(_) => OverlaySettingKey::ShowWhen,
            Self::ShowSelf(_) => OverlaySettingKey::ShowSelf,
            Self::MediaMarks(_) => OverlaySettingKey::MediaMarks,
            Self::JoinLeaveNotes(_) => OverlaySettingKey::JoinLeaveNotes,
            Self::InCaptures(_) => OverlaySettingKey::InCaptures,
            Self::Output(_) => OverlaySettingKey::Output,
            Self::OffsetX(_) => OverlaySettingKey::OffsetX,
            Self::OffsetY(_) => OverlaySettingKey::OffsetY,
        }
    }
}

impl OverlaySettings {
    /// Takes one change in, then [`normalizes`](Self::normalize).
    pub fn apply(&mut self, change: OverlaySettingChange) {
        match change {
            OverlaySettingChange::Enabled(on) => self.enabled = on,
            OverlaySettingChange::Corner(corner) => self.corner = corner,
            OverlaySettingChange::Size(size) => self.size = size,
            OverlaySettingChange::Opacity(opacity) => self.opacity = opacity,
            OverlaySettingChange::List(list) => self.list = list,
            OverlaySettingChange::ShowWhen(when) => self.show_when = when,
            OverlaySettingChange::ShowSelf(on) => self.show_self = on,
            OverlaySettingChange::MediaMarks(on) => self.media_marks = on,
            OverlaySettingChange::JoinLeaveNotes(on) => self.join_leave_notes = on,
            OverlaySettingChange::InCaptures(on) => self.in_captures = on,
            OverlaySettingChange::Output(output) => self.output = output,
            OverlaySettingChange::OffsetX(offset) => self.offset_x = offset,
            OverlaySettingChange::OffsetY(offset) => self.offset_y = offset,
        }
        self.normalize();
    }

    /// The opacity brought into [`OPACITY_MIN`]`..=`[`OPACITY_MAX`], the offsets into
    /// `0..=`[`OFFSET_MAX`]; an empty output name is "Automatic".
    pub fn normalize(&mut self) {
        self.opacity = self.opacity.clamp(OPACITY_MIN, OPACITY_MAX);
        self.offset_x = self.offset_x.min(OFFSET_MAX);
        self.offset_y = self.offset_y.min(OFFSET_MAX);
        if self.output.as_deref() == Some("") {
            self.output = None;
        }
    }

    /// One setting's value, as the settings file stores it. "Automatic" is an empty name.
    #[must_use]
    pub fn get(&self, key: OverlaySettingKey) -> StoredValue {
        let text = |text: &str| StoredValue::Text(text.to_owned());
        match key {
            OverlaySettingKey::Enabled => StoredValue::Bool(self.enabled),
            OverlaySettingKey::Corner => text(self.corner.as_str()),
            OverlaySettingKey::Size => text(self.size.as_str()),
            OverlaySettingKey::Opacity => StoredValue::Int(i64::from(self.opacity)),
            OverlaySettingKey::List => text(self.list.as_str()),
            OverlaySettingKey::ShowWhen => text(self.show_when.as_str()),
            OverlaySettingKey::ShowSelf => StoredValue::Bool(self.show_self),
            OverlaySettingKey::MediaMarks => StoredValue::Bool(self.media_marks),
            OverlaySettingKey::JoinLeaveNotes => StoredValue::Bool(self.join_leave_notes),
            OverlaySettingKey::InCaptures => StoredValue::Bool(self.in_captures),
            OverlaySettingKey::Output => text(self.output.as_deref().unwrap_or_default()),
            OverlaySettingKey::OffsetX => StoredValue::Int(i64::from(self.offset_x)),
            OverlaySettingKey::OffsetY => StoredValue::Int(i64::from(self.offset_y)),
        }
    }

    /// The settings as names and values, for the `[overlay]` table: one entry per
    /// [`OverlaySettingKey`], in the order of [`OverlaySettingKey::ALL`].
    #[must_use]
    pub fn stored(&self) -> Vec<(&'static str, StoredValue)> {
        OverlaySettingKey::ALL
            .into_iter()
            .map(|key| (key.as_str(), self.get(key)))
            .collect()
    }

    /// Takes in what the file holds, value by value: a name that is not known (a newer
    /// version's), a value of the wrong type or an enum value this version does not know
    /// leaves that setting as it was, never the others. The opacity and offsets are clamped.
    pub fn apply_stored<'a>(&mut self, entries: impl IntoIterator<Item = (&'a str, StoredValue)>) {
        for (name, value) in entries {
            let Some(key) = OverlaySettingKey::parse(name) else {
                continue;
            };
            match change_from(key, &value) {
                Some(change) => self.apply(change),
                None => tracing::warn!(
                    setting = key.as_str(),
                    "overlay setting with an unusable value; keeping the current one"
                ),
            }
        }
        self.normalize();
    }
}

/// The change a stored value makes to `key`; `None` when the value has the wrong type or an
/// unknown name.
fn change_from(key: OverlaySettingKey, value: &StoredValue) -> Option<OverlaySettingChange> {
    let text = || match value {
        StoredValue::Text(text) => Some(text.as_str()),
        _ => None,
    };
    let offset = || match *value {
        StoredValue::Int(offset) => u16::try_from(offset.clamp(0, i64::from(OFFSET_MAX))).ok(),
        _ => None,
    };
    let switch = || match value {
        StoredValue::Bool(on) => Some(*on),
        _ => None,
    };
    Some(match key {
        OverlaySettingKey::Enabled => OverlaySettingChange::Enabled(switch()?),
        OverlaySettingKey::Corner => OverlaySettingChange::Corner(OverlayCorner::parse(text()?)?),
        OverlaySettingKey::Size => OverlaySettingChange::Size(OverlaySize::parse(text()?)?),
        OverlaySettingKey::Opacity => {
            let StoredValue::Int(opacity) = *value else {
                return None;
            };
            let clamped = opacity.clamp(i64::from(OPACITY_MIN), i64::from(OPACITY_MAX));
            OverlaySettingChange::Opacity(u8::try_from(clamped).ok()?)
        }
        OverlaySettingKey::List => OverlaySettingChange::List(OverlayList::parse(text()?)?),
        OverlaySettingKey::ShowWhen => OverlaySettingChange::ShowWhen(ShowWhen::parse(text()?)?),
        OverlaySettingKey::ShowSelf => OverlaySettingChange::ShowSelf(switch()?),
        OverlaySettingKey::MediaMarks => OverlaySettingChange::MediaMarks(switch()?),
        OverlaySettingKey::JoinLeaveNotes => OverlaySettingChange::JoinLeaveNotes(switch()?),
        OverlaySettingKey::InCaptures => OverlaySettingChange::InCaptures(switch()?),
        OverlaySettingKey::Output => {
            let name = text()?;
            OverlaySettingChange::Output((!name.is_empty()).then(|| name.to_owned()))
        }
        OverlaySettingKey::OffsetX => OverlaySettingChange::OffsetX(offset()?),
        OverlaySettingKey::OffsetY => OverlaySettingChange::OffsetY(offset()?),
    })
}

//! Game activity's machine-local settings (Game activity spec §9.2): the `[games]` table of
//! `settings.toml`, in [`LocalSettings::games`](crate::LocalSettings::games).
//!
//! There is no original to copy: the defaults are the spec's recommended answers (§19). The
//! switches are read value by value ([`GamesSettings::apply_stored`]) like the overlay's; the
//! two lists, `hidden` (stored as [`GameKey`] texts) and `added` (`{ exe, name }`), have
//! their own readers ([`GamesSettings::apply_hidden_stored`],
//! [`GamesSettings::apply_added_stored`]) that skip what they cannot read. A file from before
//! game activity loads the defaults. No history of what was played is stored.
//!
//! The registries are append-only (plan Global Constraints): a new setting goes at the end of
//! [`GamesSettingKey::ALL`], a new value at the end of its enum's `ALL`.
//!
//! Nothing here names a game in `Debug`: [`GameKey`] and [`AddedGame`] print their kind only,
//! and [`GamesSettings`] prints counts for its lists.

use std::fmt;

use crate::voice::StoredValue;

/// The longest display name kept, in characters (the server's limit for an activity's name,
/// `ACTIVITY_NAME_LIMIT` of `fluxer-proto`, Game activity spec §5.1).
pub const NAME_LIMIT: usize = 128;
/// The longest executable name kept, in characters.
pub const EXE_LIMIT: usize = 255;
/// The most hidden games and added games each list keeps: a hand-edited file cannot make
/// them grow without bound.
pub const LIST_LIMIT: usize = 512;

/// Generates `ALL`, `as_str` and `parse` for a stored enum.
macro_rules! stored_enum {
    ($name:ident, $count:literal, [$($variant:ident => $text:literal),+ $(,)?]) => {
        impl $name {
            /// Every value, in the order of the settings page (append-only).
            pub const ALL: [Self; $count] = [$(Self::$variant),+];

            /// The value's name in the `[games]` table.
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

/// A game, as the settings and the detector name it: a Steam app id, or the executable name
/// of a game the user added (lower-cased; two programs with the same file name are the same
/// game, spec §7). Stored as `steam:<appid>` or `exe:<name>` ([`GameKey::to_stored`]). Its
/// `Debug` prints the kind only.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GameKey {
    /// A Steam app id; never zero.
    Steam(u32),
    /// An executable's file name, lower-cased and trimmed; never empty.
    Exe(String),
}

impl fmt::Debug for GameKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Steam(_) => f.write_str("GameKey::Steam(..)"),
            Self::Exe(_) => f.write_str("GameKey::Exe(..)"),
        }
    }
}

impl GameKey {
    /// The key of an executable name: trimmed and lower-cased; `None` when that leaves
    /// nothing, or more than [`EXE_LIMIT`] characters, or a control character.
    #[must_use]
    pub fn exe(name: &str) -> Option<Self> {
        normalized_exe(name).map(Self::Exe)
    }

    /// The stored text form: `steam:<appid>` or `exe:<name>`.
    #[must_use]
    pub fn to_stored(&self) -> String {
        match self {
            Self::Steam(id) => format!("steam:{id}"),
            Self::Exe(name) => format!("exe:{name}"),
        }
    }

    /// Reads the stored text form; `None` for anything else (an app id of zero or out of
    /// range, an empty name, an unknown kind). Never panics.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (kind, value) = text.split_once(':')?;
        match kind {
            "steam" => {
                // `u32::from_str` takes a leading `+`; the stored form never has one.
                if !value.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                value
                    .parse::<u32>()
                    .ok()
                    .filter(|id| *id != 0)
                    .map(Self::Steam)
            }
            "exe" => Self::exe(value),
            _ => None,
        }
    }
}

/// The executable name as keys hold it; `None` when unusable.
fn normalized_exe(name: &str) -> Option<String> {
    let name = name.trim().to_lowercase();
    let usable = !name.is_empty()
        && name.chars().count() <= EXE_LIMIT
        && !name.chars().any(char::is_control);
    usable.then_some(name)
}

/// A display name trimmed and cut to [`NAME_LIMIT`] characters (an ellipsis as the last one
/// when cut); `None` when nothing is left.
fn normalized_name(name: &str) -> Option<String> {
    let name: String = name
        .trim()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if name.chars().count() <= NAME_LIMIT {
        return Some(name.to_owned());
    }
    let mut cut: String = name.chars().take(NAME_LIMIT - 1).collect();
    cut.push('…');
    Some(cut)
}

/// A game the user added by hand ("Add a game", spec §7): matched by executable name, shown
/// with the name the user typed. Its `Debug` prints neither.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct AddedGame {
    /// The executable's file name, lower-cased.
    pub exe: String,
    /// The name to show, trimmed, at most [`NAME_LIMIT`] characters.
    pub name: String,
}

impl fmt::Debug for AddedGame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AddedGame(..)")
    }
}

impl AddedGame {
    /// An added game from what the user typed: the executable name normalized as
    /// [`GameKey::exe`], the name trimmed and cut to [`NAME_LIMIT`]. `None` when either is
    /// unusable.
    #[must_use]
    pub fn new(exe: &str, name: &str) -> Option<Self> {
        Some(Self {
            exe: normalized_exe(exe)?,
            name: normalized_name(name)?,
        })
    }

    /// The game's key.
    #[must_use]
    pub fn key(&self) -> GameKey {
        GameKey::Exe(self.exe.clone())
    }
}

/// What "Stream with" picks for quick share (spec §10, §19 Q10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum QuickShareProfile {
    /// "Gaming preset": `StreamingMode::Gaming` and the motion hint, for that stream only.
    #[default]
    Gaming,
    /// "My current stream settings".
    Current,
}

stored_enum!(QuickShareProfile, 2, [
    Gaming => "gaming",
    Current => "current",
]);

/// Game activity's settings (spec §9.2). [`Default`] is the spec's defaults: detection off.
#[derive(Clone, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the page's switches, one field each, as the settings file stores them"
)]
pub struct GamesSettings {
    /// "Detect the games I run". Off: no scan at all (spec §19 Q4).
    pub detect: bool,
    /// "Show what I'm playing to others".
    pub share: bool,
    /// "Show how long I've been playing": off sends the name without a start time.
    pub show_elapsed: bool,
    /// The games never shown as activity ("Show as activity" off), in the order hidden.
    pub hidden: Vec<GameKey>,
    /// The games added by hand, one per executable name.
    pub added: Vec<AddedGame>,
    /// "Stream button": offer "Stream <game>" while in voice.
    pub quick_share: bool,
    /// "Stream with".
    pub quick_share_profile: QuickShareProfile,
    /// The one-time notice was answered (spec §9.2 "First run").
    pub notice_seen: bool,
}

impl fmt::Debug for GamesSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GamesSettings")
            .field("detect", &self.detect)
            .field("share", &self.share)
            .field("show_elapsed", &self.show_elapsed)
            .field("hidden", &self.hidden.len())
            .field("added", &self.added.len())
            .field("quick_share", &self.quick_share)
            .field("quick_share_profile", &self.quick_share_profile)
            .field("notice_seen", &self.notice_seen)
            .finish()
    }
}

impl Default for GamesSettings {
    fn default() -> Self {
        Self {
            detect: false,
            share: true,
            show_elapsed: true,
            hidden: Vec::new(),
            added: Vec::new(),
            quick_share: true,
            quick_share_profile: QuickShareProfile::Gaming,
            notice_seen: false,
        }
    }
}

/// One switch of [`GamesSettings`], by its name in the `[games]` table. The lists `hidden`
/// and `added` are stored beside them under those names. Append-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GamesSettingKey {
    Detect,
    Share,
    ShowElapsed,
    QuickShare,
    QuickShareProfile,
    NoticeSeen,
}

stored_enum!(GamesSettingKey, 6, [
    Detect => "detect",
    Share => "share",
    ShowElapsed => "show_elapsed",
    QuickShare => "quick_share",
    QuickShareProfile => "quick_share_profile",
    NoticeSeen => "notice_seen",
]);

/// A change of one switch, carried by [`GamesAction::Set`](super::GamesAction::Set).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GamesSettingChange {
    Detect(bool),
    Share(bool),
    ShowElapsed(bool),
    QuickShare(bool),
    QuickShareProfile(QuickShareProfile),
    NoticeSeen(bool),
}

impl GamesSettingChange {
    /// The setting it changes.
    #[must_use]
    pub const fn key(self) -> GamesSettingKey {
        match self {
            Self::Detect(_) => GamesSettingKey::Detect,
            Self::Share(_) => GamesSettingKey::Share,
            Self::ShowElapsed(_) => GamesSettingKey::ShowElapsed,
            Self::QuickShare(_) => GamesSettingKey::QuickShare,
            Self::QuickShareProfile(_) => GamesSettingKey::QuickShareProfile,
            Self::NoticeSeen(_) => GamesSettingKey::NoticeSeen,
        }
    }
}

impl GamesSettings {
    /// Takes one change in.
    pub fn apply(&mut self, change: GamesSettingChange) {
        match change {
            GamesSettingChange::Detect(on) => self.detect = on,
            GamesSettingChange::Share(on) => self.share = on,
            GamesSettingChange::ShowElapsed(on) => self.show_elapsed = on,
            GamesSettingChange::QuickShare(on) => self.quick_share = on,
            GamesSettingChange::QuickShareProfile(profile) => self.quick_share_profile = profile,
            GamesSettingChange::NoticeSeen(seen) => self.notice_seen = seen,
        }
    }

    /// Whether the game is hidden from the activity.
    #[must_use]
    pub fn is_hidden(&self, key: &GameKey) -> bool {
        self.hidden.contains(key)
    }

    /// Hides a game ("Show as activity" off, "Don't show <game>"). No change when it is
    /// already hidden or the list is full.
    pub fn hide(&mut self, key: GameKey) {
        if !self.is_hidden(&key) && self.hidden.len() < LIST_LIMIT {
            self.hidden.push(key);
        }
    }

    /// Shows a hidden game again.
    pub fn unhide(&mut self, key: &GameKey) {
        self.hidden.retain(|hidden| hidden != key);
    }

    /// Adds a game by hand; one with the same executable name is replaced in place.
    pub fn add(&mut self, game: AddedGame) {
        if let Some(known) = self.added.iter_mut().find(|known| known.exe == game.exe) {
            *known = game;
        } else if self.added.len() < LIST_LIMIT {
            self.added.push(game);
        }
    }

    /// Removes an added game ("Remove"), and its hide with it. A Steam key removes nothing.
    pub fn remove(&mut self, key: &GameKey) {
        if let GameKey::Exe(exe) = key {
            self.added.retain(|game| &game.exe != exe);
            self.unhide(key);
        }
    }

    /// The lists without duplicates (the first hide, the last addition of an executable
    /// wins), unusable entries dropped, each at most [`LIST_LIMIT`] long.
    pub fn normalize(&mut self) {
        let hidden = std::mem::take(&mut self.hidden);
        for key in hidden {
            if let Some(key) = GameKey::parse(&key.to_stored()) {
                self.hide(key);
            }
        }
        let added = std::mem::take(&mut self.added);
        for game in added {
            if let Some(game) = AddedGame::new(&game.exe, &game.name) {
                self.add(game);
            }
        }
    }

    /// One switch's value, as the settings file stores it.
    #[must_use]
    pub fn get(&self, key: GamesSettingKey) -> StoredValue {
        match key {
            GamesSettingKey::Detect => StoredValue::Bool(self.detect),
            GamesSettingKey::Share => StoredValue::Bool(self.share),
            GamesSettingKey::ShowElapsed => StoredValue::Bool(self.show_elapsed),
            GamesSettingKey::QuickShare => StoredValue::Bool(self.quick_share),
            GamesSettingKey::QuickShareProfile => {
                StoredValue::Text(self.quick_share_profile.as_str().to_owned())
            }
            GamesSettingKey::NoticeSeen => StoredValue::Bool(self.notice_seen),
        }
    }

    /// The switches as names and values, for the `[games]` table: one entry per
    /// [`GamesSettingKey`], in the order of [`GamesSettingKey::ALL`]. The lists are
    /// [`hidden_stored`](Self::hidden_stored) and [`added`](Self::added).
    #[must_use]
    pub fn stored(&self) -> Vec<(&'static str, StoredValue)> {
        GamesSettingKey::ALL
            .into_iter()
            .map(|key| (key.as_str(), self.get(key)))
            .collect()
    }

    /// Takes in the switches the file holds, value by value: a name that is not known (a
    /// newer version's, or one of the lists), a value of the wrong type or an enum value this
    /// version does not know leaves that setting as it was, never the others.
    pub fn apply_stored<'a>(&mut self, entries: impl IntoIterator<Item = (&'a str, StoredValue)>) {
        for (name, value) in entries {
            let Some(key) = GamesSettingKey::parse(name) else {
                continue;
            };
            match change_from(key, &value) {
                Some(change) => self.apply(change),
                None => tracing::warn!(
                    setting = key.as_str(),
                    "game activity setting with an unusable value; keeping the current one"
                ),
            }
        }
    }

    /// The `hidden` list as the file stores it: the [`GameKey`] texts, in order.
    #[must_use]
    pub fn hidden_stored(&self) -> Vec<String> {
        self.hidden.iter().map(GameKey::to_stored).collect()
    }

    /// Takes in the `hidden` list the file holds: replaces the list with the keys it can
    /// read, in order, without duplicates. What it cannot read is skipped (counted in a
    /// warning, never named).
    pub fn apply_hidden_stored<'a>(&mut self, entries: impl IntoIterator<Item = &'a str>) {
        self.hidden.clear();
        let mut skipped = 0_usize;
        for text in entries {
            match GameKey::parse(text) {
                Some(key) => self.hide(key),
                None => skipped += 1,
            }
        }
        if skipped > 0 {
            tracing::warn!(
                skipped,
                "hidden games the settings file holds but cannot read"
            );
        }
    }

    /// Takes in the `added` list the file holds, as `(exe, name)` pairs: replaces the list
    /// with the games it can read, in order, one per executable (the last wins). What it
    /// cannot read is skipped (counted in a warning, never named).
    pub fn apply_added_stored<'a>(
        &mut self,
        entries: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) {
        self.added.clear();
        let mut skipped = 0_usize;
        for (exe, name) in entries {
            match AddedGame::new(exe, name) {
                Some(game) => self.add(game),
                None => skipped += 1,
            }
        }
        if skipped > 0 {
            tracing::warn!(
                skipped,
                "added games the settings file holds but cannot read"
            );
        }
    }
}

/// The change a stored value makes to `key`; `None` when the value has the wrong type or an
/// unknown name.
fn change_from(key: GamesSettingKey, value: &StoredValue) -> Option<GamesSettingChange> {
    let switch = || match value {
        StoredValue::Bool(on) => Some(*on),
        _ => None,
    };
    Some(match key {
        GamesSettingKey::Detect => GamesSettingChange::Detect(switch()?),
        GamesSettingKey::Share => GamesSettingChange::Share(switch()?),
        GamesSettingKey::ShowElapsed => GamesSettingChange::ShowElapsed(switch()?),
        GamesSettingKey::QuickShare => GamesSettingChange::QuickShare(switch()?),
        GamesSettingKey::QuickShareProfile => {
            let StoredValue::Text(text) = value else {
                return None;
            };
            GamesSettingChange::QuickShareProfile(QuickShareProfile::parse(text)?)
        }
        GamesSettingKey::NoticeSeen => GamesSettingChange::NoticeSeen(switch()?),
    })
}

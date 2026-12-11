//! What the overlay draws (Overlay spec §5.1, §8.1-§8.2): an [`OverlayFrame`] of rows, notes
//! and a banner, with the layout settings it is drawn at. The [`Presenter`](super::Presenter)
//! makes it; `flaxative-ui`'s overlay renderer turns it into pixels.
//!
//! Everything here is `PartialEq`: an unchanged frame is never drawn again (spec §8.4). The
//! texts are new (there is no original overlay to copy): "+N more", "Ada joined", "Ada left",
//! "Reconnecting…".

use flaxative_i18n::{msg, t, tf};

use super::settings::{OverlayCorner, OverlaySize};

/// The most rows the panel lists; beyond them the last line is "+N more" (spec §8.1).
pub const MAX_ROWS: usize = 10;
/// The most join and leave notes shown at once (spec §8.2).
pub const MAX_NOTES: usize = 3;
/// How long a note stays, in milliseconds.
pub const NOTE_MS: u64 = 4000;
/// How long a row stays after its user stopped speaking, in "only people speaking" mode and
/// for a promoted speaker, in milliseconds.
pub const LINGER_MS: u64 = 1500;
/// How long "Show a preview" shows the sample rows, in milliseconds (spec §9).
pub const PREVIEW_MS: u64 = 10_000;
/// More users than this changing in one snapshot is a reconnect, not joins and leaves: no
/// note (spec §8.2). The runtime hands the presenter one snapshot per batch of the store's
/// loop, so separate voice state events of one burst count together (#1083).
pub const NOTE_STORM: usize = 5;

/// One picture of the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayFrame {
    /// At most [`MAX_ROWS`], in the snapshot's order (a promoted speaker in the place of the
    /// last quiet row).
    pub rows: Vec<OverlayRow>,
    /// How many users the rows leave out ("+N more"); 0 for none.
    pub more: u16,
    /// The join and leave notes under the rows, oldest first, at most [`MAX_NOTES`].
    pub notes: Vec<OverlayNote>,
    /// The line above the rows.
    pub banner: Option<Banner>,
    /// Where the panel sits.
    pub corner: OverlayCorner,
    /// The factor it is drawn at.
    pub size: OverlaySize,
    /// The pills' opacity, in percent.
    pub opacity: u8,
    /// The surface cannot blend (an X11 session without a compositing manager): the panel is
    /// drawn on an opaque background.
    pub opaque: bool,
}

impl OverlayFrame {
    /// The last line's text, "+N more"; `None` when no one is left out.
    #[must_use]
    pub fn more_text(&self) -> Option<String> {
        (self.more > 0).then(|| tf!("+{count} more", count = self.more))
    }
}

/// One user of the call: the channel sidebar's voice row (spec §8.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayRow {
    pub user_id: String,
    /// The display name, as the sidebar shows it.
    pub name: String,
    pub avatar: AvatarRef,
    /// The speaking ring. Never while the row shows as muted or deafened.
    pub speaking: bool,
    /// [`MuteMark::Unmuted`] whenever `deaf` shows a mark: deafened replaces muted.
    pub mute: MuteMark,
    pub deaf: DeafMark,
    /// The "LIVE" pill (with the media marks on).
    pub live: bool,
    /// The camera icon (with the media marks on, and not while `live`).
    pub camera: bool,
    pub is_self: bool,
}

/// The mute mark of a row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MuteMark {
    #[default]
    Unmuted,
    /// The user muted themselves, or may not speak in the channel.
    Muted,
    /// A moderator muted them (the danger colour).
    ServerMuted,
}

/// The deafen mark of a row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DeafMark {
    #[default]
    Hearing,
    /// The user deafened themselves.
    Deafened,
    /// A moderator deafened them (the danger colour).
    ServerDeafened,
}

/// The avatar a row shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AvatarRef {
    /// The user's (or member's) avatar, to load.
    Url(String),
    /// One of the bundled default avatars, by index
    /// ([`default_avatar_index`](crate::media_urls::default_avatar_index) of the user id).
    Default(u8),
}

/// "Ada joined" or "Ada left", a row-shaped line under the rows for [`NOTE_MS`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayNote {
    pub user_id: String,
    /// The display name, as the snapshot that made the note named the user.
    pub name: String,
    pub avatar: AvatarRef,
    pub kind: NoteKind,
}

impl OverlayNote {
    /// What the line says.
    #[must_use]
    pub fn text(&self) -> String {
        match self.kind {
            NoteKind::Joined => tf!("{name} joined", name = self.name),
            NoteKind::Left => tf!("{name} left", name = self.name),
        }
    }
}

/// Whether a note is a join or a leave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoteKind {
    Joined,
    Left,
}

/// The line above the rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Banner {
    /// The voice connection is being restored; the rows are the last known.
    Reconnecting,
}

impl Banner {
    /// What the line says.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Reconnecting => t(msg!("Reconnecting…")),
        }
    }
}

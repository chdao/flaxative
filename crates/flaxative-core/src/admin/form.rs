//! The unsaved-changes machinery every settings tab shares (spec §3.2, §6.2 "Forms";
//! `UnsavedChanges.ts`, `lib/forms/RemoteFormReset.ts`): a draft over the server's value,
//! the dirty test, reset, save in flight, re-sync while clean, and the flash when navigation
//! is blocked.
//!
//! A [`Form`] never sends anything itself: the tab's reducer builds the request from the
//! fields where [`Form::draft`] differs from [`Form::server`], calls [`Form::begin_save`],
//! and settles it with [`Form::saved`] or [`Form::failed`]. A gateway update calls
//! [`Form::resync`]: a clean form follows the server; a dirty one keeps every field the user
//! changed and follows the server on the others ([`Rebase`]), so a later save never sends a
//! stale value of a field the user did not touch.

use fluxer_proto::models::MessageNotifications;
use fluxer_proto::{ExplicitContentFilter, Snowflake, VerificationLevel};

use super::channel::{ChannelDraft, ChannelSettings, ChannelTab};
use crate::chat::port::FileRef;

/// A draft over the server's last word.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form<T> {
    /// What the server last said.
    pub server: T,
    /// What the fields show.
    pub draft: T,
    /// "Save changes" was pressed and not answered yet.
    pub saving: bool,
    /// The failure of the last save, in the original's words.
    pub error: Option<String>,
    /// The draft as it was when "Save changes" was pressed, while the save is out: the
    /// answer replaces the draft only where the user has not edited it since.
    pub sent: Option<T>,
}

impl<T: Clone + PartialEq> Form<T> {
    /// A clean form over `server`.
    #[must_use]
    pub fn new(server: T) -> Self {
        Self {
            draft: server.clone(),
            server,
            saving: false,
            error: None,
            sent: None,
        }
    }

    /// Whether the fields differ from what the server said: the bar shows.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.draft != self.server
    }

    /// "Reset": the fields show the server's value again and the last failure goes.
    pub fn reset(&mut self) {
        self.draft = self.server.clone();
        self.error = None;
    }

    /// "Save changes" was pressed and its request is out: the bar's Save spins, the last
    /// failure goes. Returns `false` (and changes nothing) while a save is already out.
    pub fn begin_save(&mut self) -> bool {
        if self.saving {
            return false;
        }
        self.saving = true;
        self.error = None;
        self.sent = Some(self.draft.clone());
        true
    }

    /// The save failed: the draft stays, the bar shows `message`.
    pub fn failed(&mut self, message: impl Into<String>) {
        self.saving = false;
        self.sent = None;
        self.error = Some(message.into());
    }

    /// The save was dropped without a word (the identity check was cancelled): the draft
    /// stays, nothing is shown.
    pub fn abandon(&mut self) {
        self.saving = false;
        self.sent = None;
    }
}

impl<T: Rebase> Form<T> {
    /// The save went through and the server answered `new_server`: it becomes the server's
    /// word, and the draft follows it except in the fields edited since "Save changes".
    pub fn saved(&mut self, new_server: T) {
        let base = self.sent.take().unwrap_or_else(|| self.server.clone());
        if self.draft == base {
            self.draft = new_server.clone();
        } else {
            self.draft.rebase(&base, &new_server);
        }
        self.server = new_server;
        self.saving = false;
        self.error = None;
    }

    /// The server's value changed elsewhere (a gateway update): a clean form shows it; a
    /// dirty one keeps what the user changed and takes the new value everywhere else
    /// (`RemoteFormReset`: a dirty form is never overwritten).
    pub fn resync(&mut self, new_server: T) {
        let before = self.draft.clone();
        if self.draft == self.server {
            self.draft = new_server.clone();
        } else {
            self.draft.rebase(&self.server, &new_server);
        }
        if let Some(sent) = &mut self.sent {
            // A field edited since "Save changes" stays the user's, even where it is back to
            // the server's old value (found by Profile plan Task 5's property test).
            let mut kept = before;
            kept.rebase(sent, &self.draft);
            self.draft = kept;
            sent.rebase(&self.server, &new_server);
        }
        self.server = new_server;
    }
}

/// A draft whose untouched fields can follow the server: each field still equal to `old`
/// takes its value from `new`; a field the user changed keeps theirs.
pub trait Rebase: Clone + PartialEq {
    fn rebase(&mut self, old: &Self, new: &Self);
}

/// Copies from `new` each listed field of `draft` that still equals `old`'s.
macro_rules! rebase_fields {
    ($draft:ident, $old:ident, $new:ident; $($field:ident),+ $(,)?) => {
        $(
            if $draft.$field == $old.$field {
                $draft.$field = $new.$field.clone();
            }
        )+
    };
}
pub(crate) use rebase_fields;

impl Rebase for ChannelDraft {
    fn rebase(&mut self, old: &Self, new: &Self) {
        rebase_fields!(self, old, new; name, topic, slowmode, url, bitrate, user_limit,
            connection_limit, rtc_region, announcement, require_tag, hide_media_download,
            default_reaction, sort_order, layout, auto_archive, thread_slowmode, nsfw_override,
            content_warning, content_warning_text, message_retention);
    }
}

/// Whether leaving the open tab is allowed, or flashes the bar (`UnsavedChanges.ts`,
/// `checkUnsavedChanges`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Guard {
    Allow,
    Flash,
}

/// A settings screen whose open tab may hold unsaved changes.
pub trait Unsaved {
    /// Whether the open tab has changes: the bar shows.
    fn unsaved(&self) -> bool;
    /// The counter the bar flashes on.
    fn flash_counter(&mut self) -> &mut u32;
}

/// Whether the user may switch tab, close the settings or open a danger action: while the
/// open tab is dirty, the bar flashes (its counter goes up by one) and nothing else
/// happens.
pub fn guard(settings: &mut impl Unsaved) -> Guard {
    if settings.unsaved() {
        let flash = settings.flash_counter();
        *flash = flash.wrapping_add(1);
        Guard::Flash
    } else {
        Guard::Allow
    }
}

impl Unsaved for ChannelSettings {
    /// The Overview's form, or the Permissions tab's overrides.
    fn unsaved(&self) -> bool {
        match self.tab {
            ChannelTab::Overview => self.overview.dirty(),
            ChannelTab::Permissions => self.overwrites.dirty(),
            ChannelTab::Invites => false,
        }
    }

    fn flash_counter(&mut self) -> &mut u32 {
        &mut self.flash
    }
}

/// The open tab's form and the bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormAction {
    /// A field changed.
    Edit(FieldEdit),
    /// "Reset".
    Reset,
    /// "Save changes".
    Save,
}

/// One field of a community or channel Overview, or of Moderation (spec §3.3, §3.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldEdit {
    /// The community, channel or category name.
    Name(String),
    /// A picked icon, or (`None`) "Remove".
    Icon(Option<FileRef>),
    /// A picked banner, or (`None`) "Remove".
    Banner(Option<FileRef>),
    /// The `DETACHED_BANNER` feature switch.
    DetachedBanner(bool),
    /// The idle channel; `None` is "No AFK channel".
    AfkChannel(Option<Snowflake>),
    /// The idle timeout, in seconds.
    AfkTimeout(u32),
    /// The system channel; `None` is none.
    SystemChannel(Option<Snowflake>),
    /// "Hide join messages" (`SUPPRESS_JOIN_NOTIFICATIONS`).
    HideJoinMessages(bool),
    DefaultNotifications(MessageNotifications),
    /// The `TEXT_CHANNEL_FLEXIBLE_NAMES` feature switch.
    FlexibleChannelNames(bool),
    /// The `HIDE_OWNER_CROWN` feature switch.
    HideOwnerCrown(bool),
    VerificationLevel(VerificationLevel),
    ContentFilter(ExplicitContentFilter),
    /// The 2FA requirement for moderators (`mfa_level`, owner only).
    RequireTwoFactor(bool),
    /// A channel's topic.
    Topic(String),
    /// Slowmode, in seconds.
    Slowmode(u32),
    /// A link channel's URL.
    Url(String),
    /// A voice channel's bitrate, in bit/s.
    Bitrate(u32),
    /// A voice channel's participant limit; 0 is none.
    UserLimit(u16),
    /// A voice channel's connection limit.
    ConnectionLimit(u16),
    /// A voice channel's region; `None` is "Automatic".
    Region(Option<String>),
    /// A forum's "Require people to select tags when posting".
    RequireTag(bool),
    /// A media channel's "Hide media download options".
    HideMediaDownload(bool),
    /// A forum's default reaction; `None` is "Remove".
    DefaultReaction(Option<fluxer_proto::models::DefaultReaction>),
    /// A forum's default sort order.
    SortOrder(fluxer_proto::ForumSortOrder),
    /// A forum's default layout (`List` or `Grid`; not a media channel's).
    Layout(fluxer_proto::ForumLayout),
    /// A thread parent's "Default hide after inactivity", in minutes.
    AutoArchive(u32),
    /// A thread parent's "Default thread slowmode", in seconds.
    ThreadSlowmode(u32),
    /// The 18+ choice: `None` is the same as the category, then the community.
    AgeRestriction(Option<bool>),
    /// The channel's own content warning on or off.
    ContentWarning(bool),
    /// Its text.
    ContentWarningText(String),
    /// Moderation's "Show members' own banners" (personal name banners spec §8.3): bit 0 of
    /// the community's `nameplate_flags`, cleared when on. Only with `personal_nameplates`.
    ShowPersonalBanners(bool),
    /// Moderation's "Show flag banners" (flag banners, #1528): bit 2 of the community's
    /// `nameplate_flags`, cleared when on. Only with `flag_banners`.
    ShowFlagBanners(bool),
    /// Moderation's "Show other communities' tags" (community tags, #1530): bit 3 of the
    /// community's `nameplate_flags`, cleared when on. Only with `guild_tags`.
    ShowOtherTags(bool),
    /// Moderation's "Show banners from other communities" (#1541): bit 1 of the community's
    /// `nameplate_flags`, cleared when on. Only with `nameplate_switches_external`.
    ShowExternalBanners(bool),
    /// Moderation's "Members may wear this community's banners in other communities" (#1541):
    /// bit 4 of the community's `nameplate_flags`, cleared when on. Only with
    /// `nameplate_switches_external`.
    ShareBanners(bool),
    /// "Message retention" (#1589), in seconds. On a community `None` (or 0) is off; on a
    /// channel `None` is the community's setting and `Some(0)` off. Only on a server with
    /// `message_retention`, and only one of the durations offered (or the value the server
    /// holds).
    MessageRetention(Option<u32>),
}

/// An image field's value: the server's (an image hash, or none), or a file just picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageValue {
    Server(Option<String>),
    Picked(FileRef),
}

impl Default for ImageValue {
    fn default() -> Self {
        Self::Server(None)
    }
}

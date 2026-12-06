//! The chat settings (Text chat spec §3.8, §6.2 "Settings"): the machine-local ones, kept in
//! [`LocalSettings::chat`](crate::LocalSettings::chat), and the changes the settings screen
//! makes. The synced display settings (`render_embeds`, `inline_attachment_media`,
//! `inline_embed_media`, `render_reactions`, `render_spoilers`, `sanitize_urls`) and "Hide
//! muted channels by default" (`default_hide_muted_channels`, Daily use 22c) belong to the
//! account: they are read from its user settings (`sanitize_urls` from its synced
//! preferences) and written with `PATCH /users/@me/settings`, only the field that changed.
//! [`UserAction::SetDefaultHideMutedChannels`] with `apply_to_all` also sets
//! `hide_muted_channels` of every guild, through [`UserAction::SetHideMutedChannels`]
//! (`AdvancedChatControls.tsx:650-710`). "Trust all external links"
//! ([`ChatSettingChange::TrustAllLinks`]) is the account's trusted domains, which
//! [`Links`](super::Links) keeps.
//! A change shows at once ([`SyncedDisplay`]); a failed write goes back to what the account
//! has, and the account's settings (`READY`, `USER_SETTINGS_UPDATE`, the answer to a write)
//! replace everything shown.
//!
//! `sanitize_urls` is a member of the synced preferences: it is handed to the settings write
//! queue ([`PrefsChange::SanitizeUrls`], [`hand_prefs_writes`]), the snapshot's only writer,
//! which builds the snapshot at send time on the newest one with its base, shows the change
//! at once and drops it again when refused (#1212). A snapshot that does not decode is
//! never written over.

use std::collections::BTreeMap;

use fluxer_proto::models::{RenderSpoilers, UserSettingsPatch};
use fluxer_proto::{GatewayEvent, Snowflake, UserSettings};

use super::search::RecentSearches;
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::effect::ApiRequest;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::settings::{PrefsChange, SettingsQueue};
use crate::voice::StoredValue;

/// The local chat settings, with the original's defaults (`Accessibility.ts`,
/// `ChatInputSettings.ts`, `AdvancedSettings.ts`, `FavoriteGif.ts`, `Inbox.ts` of the fork's
/// `fluxer_app/src/features`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one switch per setting of the original"
)]
pub struct ChatSettings {
    /// "Turn text smileys into emoji" (`ChatInputSettings.convertEmoticons`).
    pub convert_emoticons: bool,
    /// Jump to the newest message after sending (`scrollToBottomOnMessageSend`).
    pub scroll_to_bottom_on_send: bool,
    /// Send a GIF as soon as it is picked; Shift inserts it instead (`autoSendKlipyGifs`).
    pub auto_send_gifs: bool,
    /// Starring a GIF also saves it as media (`saveGifFavoritesAsSavedMedia`).
    pub save_gif_favorites_as_saved_media: bool,
    /// An edit emptied of text keeps the attachments instead of asking to delete (`keepAttachmentsOnEmptyMessageEdit`).
    pub keep_attachments_on_empty_edit: bool,
    /// Double-click a message to edit it (own) or reply (`messageDoubleClickActions`).
    pub message_double_click_actions: bool,
    /// The hover bar (`showMessageActionBar`).
    pub show_message_action_bar: bool,
    /// The hover bar shows only More (`showMessageActionBarOnlyMoreButton`).
    pub show_message_action_bar_only_more: bool,
    /// Quick reactions in the hover bar (`showMessageActionBarQuickReactions`).
    pub show_message_action_bar_quick_reactions: bool,
    /// Shift expands the hover bar (`showMessageActionBarShiftExpand`).
    pub show_message_action_bar_shift_expand: bool,
    /// Composer button (`showGifButton`).
    pub show_gif_button: bool,
    /// Composer button (`showMemesButton`).
    pub show_memes_button: bool,
    /// Composer button (`showStickersButton`).
    pub show_stickers_button: bool,
    /// Composer button (`showEmojiButton`).
    pub show_emoji_button: bool,
    /// Composer button (`showMessageSendButton`).
    pub show_send_button: bool,
    /// Media button (`showGifIndicator`).
    pub show_gif_indicator: bool,
    /// Media button (`showAttachmentExpiryIndicator`).
    pub show_attachment_expiry_indicator: bool,
    /// Media button (`showMediaDeleteButton`).
    pub show_media_delete_button: bool,
    /// Media button (`showMediaDownloadButton`).
    pub show_media_download_button: bool,
    /// Media button (`showMediaFavoriteButton`).
    pub show_media_favorite_button: bool,
    /// Media button (`showSuppressEmbedsButton`).
    pub show_suppress_embeds_button: bool,
    /// Expression autocomplete source (`showDefaultEmojisInExpressionAutocomplete`).
    pub autocomplete_default_emojis: bool,
    /// Expression autocomplete source (`showCustomEmojisInExpressionAutocomplete`).
    pub autocomplete_custom_emojis: bool,
    /// Expression autocomplete source (`showStickersInExpressionAutocomplete`).
    pub autocomplete_stickers: bool,
    /// Expression autocomplete source (`showMemesInExpressionAutocomplete`).
    pub autocomplete_memes: bool,
    /// Skip the "Mark all as read" confirm (`Inbox.skipMarkAllAsReadConfirmation`).
    pub skip_mark_all_read_confirmation: bool,
    /// "Upload attachments before sending" (`PrivacyPreferences.preuploadMessageAttachments`);
    /// `None` until chosen, which follows the account's age
    /// ([`uploads_before_sending`](Self::uploads_before_sending)).
    pub upload_attachments_before_sending: Option<bool>,
}

impl Default for ChatSettings {
    fn default() -> Self {
        Self {
            convert_emoticons: false,
            scroll_to_bottom_on_send: true,
            auto_send_gifs: true,
            save_gif_favorites_as_saved_media: false,
            keep_attachments_on_empty_edit: false,
            message_double_click_actions: false,
            show_message_action_bar: true,
            show_message_action_bar_only_more: false,
            show_message_action_bar_quick_reactions: true,
            show_message_action_bar_shift_expand: true,
            show_gif_button: true,
            show_memes_button: true,
            show_stickers_button: true,
            show_emoji_button: true,
            show_send_button: false,
            show_gif_indicator: true,
            show_attachment_expiry_indicator: true,
            show_media_delete_button: true,
            show_media_download_button: true,
            show_media_favorite_button: true,
            show_suppress_embeds_button: true,
            autocomplete_default_emojis: true,
            autocomplete_custom_emojis: true,
            autocomplete_stickers: true,
            autocomplete_memes: true,
            skip_mark_all_read_confirmation: false,
            upload_attachments_before_sending: None,
        }
    }
}

/// Accounts created at or after this instant (2026-06-04T16:10:00.000Z, Unix ms) upload
/// attachments when they are added unless they chose otherwise
/// (`PREUPLOAD_MESSAGE_ATTACHMENTS_DEFAULT_ON_AFTER`, `PrivacyPreferences.ts`).
pub const UPLOAD_BEFORE_SENDING_DEFAULT_ON_AFTER_MS: u64 = 1_780_589_400_000;

/// The `chat` section of the local settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalChatSettings {
    pub settings: ChatSettings,
    /// Unsent drafts by channel (Text chat 11 writes them, 400 ms after the last edit).
    pub drafts: BTreeMap<Snowflake, String>,
    /// The recent searches by scope, newest first (at most 10 each; Text chat 17, Daily
    /// use 7).
    pub recent_searches: RecentSearches,
    /// The hosts and patterns an earlier version trusted locally, oldest first. Since Daily
    /// use 22c the account's list ([`Links`](super::Links)) is the one used: this one is
    /// merged into it once, on `READY`, and then written empty. Empty in a file from before
    /// Text chat 38.
    pub trusted_domains: Vec<String>,
    /// "Don't show again" on the announcement publish nudge (Text chat 38, 40). Off in a
    /// file from before it.
    pub hide_crosspost_nudge: bool,
    /// The archived-post filter chosen per forum (#780), most recent first. Empty in a file
    /// from before it.
    pub forum_filters: super::forums::ForumFilters,
}

/// One change on the chat settings screens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatSettingChange {
    // Synced with the account (`PATCH /users/@me/settings`).
    RenderEmbeds(bool),
    InlineAttachmentMedia(bool),
    InlineEmbedMedia(bool),
    RenderReactions(bool),
    RenderSpoilers(RenderSpoilers),
    /// In the synced preferences.
    SanitizeUrls(bool),
    // Local.
    ConvertEmoticons(bool),
    ScrollToBottomOnSend(bool),
    AutoSendGifs(bool),
    SaveGifFavoritesAsSavedMedia(bool),
    KeepAttachmentsOnEmptyEdit(bool),
    MessageDoubleClickActions(bool),
    ShowMessageActionBar(bool),
    ShowMessageActionBarOnlyMore(bool),
    ShowMessageActionBarQuickReactions(bool),
    ShowMessageActionBarShiftExpand(bool),
    ShowGifButton(bool),
    ShowMemesButton(bool),
    ShowStickersButton(bool),
    ShowEmojiButton(bool),
    ShowSendButton(bool),
    ShowGifIndicator(bool),
    ShowAttachmentExpiryIndicator(bool),
    ShowMediaDeleteButton(bool),
    ShowMediaDownloadButton(bool),
    ShowMediaFavoriteButton(bool),
    ShowSuppressEmbedsButton(bool),
    AutocompleteDefaultEmojis(bool),
    AutocompleteCustomEmojis(bool),
    AutocompleteStickers(bool),
    AutocompleteMemes(bool),
    SkipMarkAllReadConfirmation(bool),
    UploadAttachmentsBeforeSending(bool),
    // Synced (Daily use 22c).
    /// "Hide muted channels by default" for new communities only (the account's
    /// `default_hide_muted_channels`); [`UserAction::SetDefaultHideMutedChannels`] also
    /// chooses whether every community follows.
    HideMutedChannelsByDefault(bool),
    /// "Trust all external links": the account's trusted domains become `["*"]`, or empty
    /// (`TrustedDomain.setTrustAllDomains`).
    TrustAllLinks(bool),
}

impl ChatSettings {
    /// The settings as named values, for the settings file's `[chat.settings]` table (like
    /// [`VoiceSettings::stored`](crate::voice::VoiceSettings::stored)): one entry per
    /// setting, named after its field. "Upload attachments before sending" is left out
    /// until it is chosen. "Hide muted channels by default" is the account's since Daily use
    /// 22c: a file that still has it loads, and the value is ignored.
    #[must_use]
    pub fn stored(&self) -> Vec<(&'static str, StoredValue)> {
        let mut entries: Vec<(&'static str, StoredValue)> = self
            .switches()
            .into_iter()
            .map(|(name, value)| (name, StoredValue::Bool(value)))
            .collect();
        if let Some(value) = self.upload_attachments_before_sending {
            entries.push((
                "upload_attachments_before_sending",
                StoredValue::Bool(value),
            ));
        }
        entries
    }

    /// The settings from named values; a missing one, an unknown name or a value of the
    /// wrong type leaves that setting at its default, never the others.
    #[must_use]
    pub fn from_stored<'a>(entries: impl IntoIterator<Item = (&'a str, StoredValue)>) -> Self {
        let mut settings = Self::default();
        for (name, value) in entries {
            let StoredValue::Bool(value) = value else {
                tracing::warn!(
                    setting = name,
                    "chat setting of the wrong type; using the default"
                );
                continue;
            };
            if name == "upload_attachments_before_sending" {
                settings.upload_attachments_before_sending = Some(value);
            } else if let Some(slot) = settings.switch_mut(name) {
                *slot = value;
            }
        }
        settings
    }

    /// The on/off settings by stored name.
    fn switches(&self) -> [(&'static str, bool); 26] {
        [
            ("convert_emoticons", self.convert_emoticons),
            ("scroll_to_bottom_on_send", self.scroll_to_bottom_on_send),
            ("auto_send_gifs", self.auto_send_gifs),
            (
                "save_gif_favorites_as_saved_media",
                self.save_gif_favorites_as_saved_media,
            ),
            (
                "keep_attachments_on_empty_edit",
                self.keep_attachments_on_empty_edit,
            ),
            (
                "message_double_click_actions",
                self.message_double_click_actions,
            ),
            ("show_message_action_bar", self.show_message_action_bar),
            (
                "show_message_action_bar_only_more",
                self.show_message_action_bar_only_more,
            ),
            (
                "show_message_action_bar_quick_reactions",
                self.show_message_action_bar_quick_reactions,
            ),
            (
                "show_message_action_bar_shift_expand",
                self.show_message_action_bar_shift_expand,
            ),
            ("show_gif_button", self.show_gif_button),
            ("show_memes_button", self.show_memes_button),
            ("show_stickers_button", self.show_stickers_button),
            ("show_emoji_button", self.show_emoji_button),
            ("show_send_button", self.show_send_button),
            ("show_gif_indicator", self.show_gif_indicator),
            (
                "show_attachment_expiry_indicator",
                self.show_attachment_expiry_indicator,
            ),
            ("show_media_delete_button", self.show_media_delete_button),
            (
                "show_media_download_button",
                self.show_media_download_button,
            ),
            (
                "show_media_favorite_button",
                self.show_media_favorite_button,
            ),
            (
                "show_suppress_embeds_button",
                self.show_suppress_embeds_button,
            ),
            (
                "autocomplete_default_emojis",
                self.autocomplete_default_emojis,
            ),
            (
                "autocomplete_custom_emojis",
                self.autocomplete_custom_emojis,
            ),
            ("autocomplete_stickers", self.autocomplete_stickers),
            ("autocomplete_memes", self.autocomplete_memes),
            (
                "skip_mark_all_read_confirmation",
                self.skip_mark_all_read_confirmation,
            ),
        ]
    }

    /// The on/off setting stored under `name`.
    fn switch_mut(&mut self, name: &str) -> Option<&mut bool> {
        Some(match name {
            "convert_emoticons" => &mut self.convert_emoticons,
            "scroll_to_bottom_on_send" => &mut self.scroll_to_bottom_on_send,
            "auto_send_gifs" => &mut self.auto_send_gifs,
            "save_gif_favorites_as_saved_media" => &mut self.save_gif_favorites_as_saved_media,
            "keep_attachments_on_empty_edit" => &mut self.keep_attachments_on_empty_edit,
            "message_double_click_actions" => &mut self.message_double_click_actions,
            "show_message_action_bar" => &mut self.show_message_action_bar,
            "show_message_action_bar_only_more" => &mut self.show_message_action_bar_only_more,
            "show_message_action_bar_quick_reactions" => {
                &mut self.show_message_action_bar_quick_reactions
            }
            "show_message_action_bar_shift_expand" => {
                &mut self.show_message_action_bar_shift_expand
            }
            "show_gif_button" => &mut self.show_gif_button,
            "show_memes_button" => &mut self.show_memes_button,
            "show_stickers_button" => &mut self.show_stickers_button,
            "show_emoji_button" => &mut self.show_emoji_button,
            "show_send_button" => &mut self.show_send_button,
            "show_gif_indicator" => &mut self.show_gif_indicator,
            "show_attachment_expiry_indicator" => &mut self.show_attachment_expiry_indicator,
            "show_media_delete_button" => &mut self.show_media_delete_button,
            "show_media_download_button" => &mut self.show_media_download_button,
            "show_media_favorite_button" => &mut self.show_media_favorite_button,
            "show_suppress_embeds_button" => &mut self.show_suppress_embeds_button,
            "autocomplete_default_emojis" => &mut self.autocomplete_default_emojis,
            "autocomplete_custom_emojis" => &mut self.autocomplete_custom_emojis,
            "autocomplete_stickers" => &mut self.autocomplete_stickers,
            "autocomplete_memes" => &mut self.autocomplete_memes,
            "skip_mark_all_read_confirmation" => &mut self.skip_mark_all_read_confirmation,
            _ => return None,
        })
    }

    /// Whether attachments upload as soon as they are added: the user's choice, or else on
    /// for accounts created at or after [`UPLOAD_BEFORE_SENDING_DEFAULT_ON_AFTER_MS`] (off
    /// when the account is not known).
    #[must_use]
    pub fn uploads_before_sending(&self, user_id: Option<Snowflake>) -> bool {
        self.upload_attachments_before_sending.unwrap_or_else(|| {
            user_id.is_some_and(|id| {
                id.timestamp_millis() >= UPLOAD_BEFORE_SENDING_DEFAULT_ON_AFTER_MS
            })
        })
    }

    /// Applies a local change; `false` for a synced one, which is not kept here.
    pub fn apply(&mut self, change: &ChatSettingChange) -> bool {
        let (field, value) = match change {
            ChatSettingChange::UploadAttachmentsBeforeSending(value) => {
                self.upload_attachments_before_sending = Some(*value);
                return true;
            }
            ChatSettingChange::ConvertEmoticons(value) => (&mut self.convert_emoticons, *value),
            ChatSettingChange::ScrollToBottomOnSend(value) => {
                (&mut self.scroll_to_bottom_on_send, *value)
            }
            ChatSettingChange::AutoSendGifs(value) => (&mut self.auto_send_gifs, *value),
            ChatSettingChange::SaveGifFavoritesAsSavedMedia(value) => {
                (&mut self.save_gif_favorites_as_saved_media, *value)
            }
            ChatSettingChange::KeepAttachmentsOnEmptyEdit(value) => {
                (&mut self.keep_attachments_on_empty_edit, *value)
            }
            ChatSettingChange::MessageDoubleClickActions(value) => {
                (&mut self.message_double_click_actions, *value)
            }
            ChatSettingChange::ShowMessageActionBar(value) => {
                (&mut self.show_message_action_bar, *value)
            }
            ChatSettingChange::ShowMessageActionBarOnlyMore(value) => {
                (&mut self.show_message_action_bar_only_more, *value)
            }
            ChatSettingChange::ShowMessageActionBarQuickReactions(value) => {
                (&mut self.show_message_action_bar_quick_reactions, *value)
            }
            ChatSettingChange::ShowMessageActionBarShiftExpand(value) => {
                (&mut self.show_message_action_bar_shift_expand, *value)
            }
            ChatSettingChange::ShowGifButton(value) => (&mut self.show_gif_button, *value),
            ChatSettingChange::ShowMemesButton(value) => (&mut self.show_memes_button, *value),
            ChatSettingChange::ShowStickersButton(value) => {
                (&mut self.show_stickers_button, *value)
            }
            ChatSettingChange::ShowEmojiButton(value) => (&mut self.show_emoji_button, *value),
            ChatSettingChange::ShowSendButton(value) => (&mut self.show_send_button, *value),
            ChatSettingChange::ShowGifIndicator(value) => (&mut self.show_gif_indicator, *value),
            ChatSettingChange::ShowAttachmentExpiryIndicator(value) => {
                (&mut self.show_attachment_expiry_indicator, *value)
            }
            ChatSettingChange::ShowMediaDeleteButton(value) => {
                (&mut self.show_media_delete_button, *value)
            }
            ChatSettingChange::ShowMediaDownloadButton(value) => {
                (&mut self.show_media_download_button, *value)
            }
            ChatSettingChange::ShowMediaFavoriteButton(value) => {
                (&mut self.show_media_favorite_button, *value)
            }
            ChatSettingChange::ShowSuppressEmbedsButton(value) => {
                (&mut self.show_suppress_embeds_button, *value)
            }
            ChatSettingChange::AutocompleteDefaultEmojis(value) => {
                (&mut self.autocomplete_default_emojis, *value)
            }
            ChatSettingChange::AutocompleteCustomEmojis(value) => {
                (&mut self.autocomplete_custom_emojis, *value)
            }
            ChatSettingChange::AutocompleteStickers(value) => {
                (&mut self.autocomplete_stickers, *value)
            }
            ChatSettingChange::AutocompleteMemes(value) => (&mut self.autocomplete_memes, *value),
            ChatSettingChange::SkipMarkAllReadConfirmation(value) => {
                (&mut self.skip_mark_all_read_confirmation, *value)
            }
            ChatSettingChange::RenderEmbeds(_)
            | ChatSettingChange::InlineAttachmentMedia(_)
            | ChatSettingChange::InlineEmbedMedia(_)
            | ChatSettingChange::RenderReactions(_)
            | ChatSettingChange::RenderSpoilers(_)
            | ChatSettingChange::SanitizeUrls(_)
            | ChatSettingChange::HideMutedChannelsByDefault(_)
            | ChatSettingChange::TrustAllLinks(_) => return false,
        };
        *field = value;
        true
    }
}

/// The synced display settings (Settings → Chat settings → Display and Links), with the
/// original's defaults (`UserSettings.ts:309-316`; `sanitize_urls` off).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one switch per setting of the original"
)]
pub struct DisplaySettings {
    /// "Show embeds and preview website links".
    pub render_embeds: bool,
    /// Media display "When uploaded directly to Fluxer".
    pub inline_attachment_media: bool,
    /// Media display "When posted as links in chat".
    pub inline_embed_media: bool,
    /// "Show emoji reactions on messages".
    pub render_reactions: bool,
    /// Spoiler content.
    pub render_spoilers: RenderSpoilers,
    /// "Strip tracking parameters from URLs" (synced preference field 82).
    pub sanitize_urls: bool,
    /// "Hide muted channels by default" (`default_hide_muted_channels`,
    /// `S/user/UserRequestSchemas.ts:387`): the server copies it into a new guild's settings
    /// on join.
    pub default_hide_muted_channels: bool,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            render_embeds: true,
            inline_attachment_media: true,
            inline_embed_media: true,
            render_reactions: true,
            render_spoilers: RenderSpoilers::OnClick,
            sanitize_urls: false,
            default_hide_muted_channels: false,
        }
    }
}

impl DisplaySettings {
    /// What the account's settings say, the defaults for what they leave out.
    #[must_use]
    pub fn from_user_settings(settings: &UserSettings) -> Self {
        Self {
            render_embeds: settings.render_embeds(),
            inline_attachment_media: settings.inline_attachment_media(),
            inline_embed_media: settings.inline_embed_media(),
            render_reactions: settings.render_reactions(),
            render_spoilers: settings.render_spoilers(),
            sanitize_urls: settings.sanitize_urls(),
            default_hide_muted_channels: settings.default_hide_muted_channels(),
        }
    }

    /// Applies a synced change; `false` for a local one.
    pub fn apply(&mut self, change: &ChatSettingChange) -> bool {
        match change {
            ChatSettingChange::RenderEmbeds(value) => self.render_embeds = *value,
            ChatSettingChange::InlineAttachmentMedia(value) => {
                self.inline_attachment_media = *value;
            }
            ChatSettingChange::InlineEmbedMedia(value) => self.inline_embed_media = *value,
            ChatSettingChange::RenderReactions(value) => self.render_reactions = *value,
            ChatSettingChange::RenderSpoilers(value) => self.render_spoilers = *value,
            ChatSettingChange::SanitizeUrls(value) => self.sanitize_urls = *value,
            ChatSettingChange::HideMutedChannelsByDefault(value) => {
                self.default_hide_muted_channels = *value;
            }
            _ => return false,
        }
        true
    }
}

/// The synced display settings as shown: the account's, with the changes still on their
/// way on top (`app.chat.display`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncedDisplay {
    /// What the account's settings last said.
    pub account: DisplaySettings,
    /// Changes sent and not answered yet, oldest first.
    pub pending: Vec<(EffectId, ChatSettingChange)>,
    /// The guilds' "Hide muted channels" an "apply to all communities" sets, applied after
    /// the event (Daily use 22c).
    hide_muted_follow_ups: Vec<(Snowflake, bool)>,
    /// The `sanitize_urls` to hand to the settings queue after the event (#1212):
    /// [`hand_prefs_writes`].
    sanitize_write: Option<bool>,
}

impl SyncedDisplay {
    /// The settings to show.
    #[must_use]
    pub fn current(&self) -> DisplaySettings {
        let mut shown = self.account;
        for (_, change) in &self.pending {
            shown.apply(change);
        }
        shown
    }

    /// The events this one leads to, for [`App::apply`] to apply after it.
    pub(crate) fn take_follow_ups(&mut self) -> Vec<CoreEvent> {
        self.hide_muted_follow_ups
            .drain(..)
            .map(|(guild_id, hide)| {
                CoreEvent::User(UserAction::SetHideMutedChannels { guild_id, hide })
            })
            .collect()
    }

    /// `SetDefaultHideMutedChannels`: the account's default, and with `apply_to_all` every
    /// guild's `hide_muted_channels` (`AdvancedChatControls.tsx:650-710`).
    fn set_default_hide_muted(
        &mut self,
        hide: bool,
        apply_to_all: bool,
        guilds: impl IntoIterator<Item = Snowflake>,
        effects: &mut Effects<'_>,
    ) {
        self.write(
            &ChatSettingChange::HideMutedChannelsByDefault(hide),
            effects,
        );
        if apply_to_all {
            let mut guilds: Vec<Snowflake> = guilds.into_iter().collect();
            guilds.sort_unstable();
            self.hide_muted_follow_ups
                .extend(guilds.into_iter().map(|guild_id| (guild_id, hide)));
        }
    }

    /// The account's settings arrived: they are what is shown now.
    fn take_account(&mut self, settings: &UserSettings) {
        self.account = DisplaySettings::from_user_settings(settings);
        self.pending.clear();
    }

    /// Sends `change` (a synced one) unless it is what is shown already.
    fn write(&mut self, change: &ChatSettingChange, effects: &mut Effects<'_>) {
        // A synced preference: the settings queue writes it, and shows it until then.
        if let ChatSettingChange::SanitizeUrls(value) = change {
            self.sanitize_write = Some(*value);
            return;
        }
        let mut wanted = self.current();
        if !wanted.apply(change) || wanted == self.current() {
            return;
        }
        let mut patch = UserSettingsPatch::default();
        match change {
            ChatSettingChange::RenderEmbeds(value) => patch.render_embeds = Some(*value),
            ChatSettingChange::InlineAttachmentMedia(value) => {
                patch.inline_attachment_media = Some(*value);
            }
            ChatSettingChange::InlineEmbedMedia(value) => patch.inline_embed_media = Some(*value),
            ChatSettingChange::RenderReactions(value) => patch.render_reactions = Some(*value),
            ChatSettingChange::RenderSpoilers(value) => patch.render_spoilers = Some(*value),
            ChatSettingChange::HideMutedChannelsByDefault(value) => {
                patch.default_hide_muted_channels = Some(*value);
            }
            _ => return,
        }
        let id = effects.api(ApiRequest::PatchUserSettings(Box::new(patch)));
        self.pending.push((id, change.clone()));
    }
}

/// The synced display settings to show (`app.chat.display`); `sanitize_urls` as the settings
/// queue shows the synced preferences, with its write on its way (#1212).
#[must_use]
pub fn display(app: &App) -> DisplaySettings {
    let mut shown = app.chat.display.current();
    if let Some(prefs) = app.user_settings.queue.prefs() {
        shown.sanitize_urls = prefs.sanitize_urls;
    }
    shown
}

/// Hands the synced-preferences members the chat settings changed on this event to the
/// settings queue (#1212), which is the only writer of the snapshot. A value the queue
/// already shows is not written; nothing is written over a snapshot that does not decode.
pub(crate) fn hand_prefs_writes(
    display: &mut SyncedDisplay,
    queue: &mut SettingsQueue,
    effects: &mut Effects<'_>,
) {
    let Some(value) = display.sanitize_write.take() else {
        return;
    };
    match queue.prefs() {
        Some(prefs) if prefs.sanitize_urls == value => {}
        Some(_) => queue.change_prefs(&[PrefsChange::SanitizeUrls(value)], effects),
        None => tracing::warn!("not writing sanitize_urls over unreadable synced preferences"),
    }
}

/// `SetChatSetting`: a local change is kept in [`ChatSettings`] (the persist reducer saves
/// it), a synced one is shown at once and written to the account.
pub(crate) fn reduce(
    settings: &mut ChatSettings,
    display: &mut SyncedDisplay,
    event: &CoreEvent,
    ctx: &ChatCtx<'_>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(UserAction::SetChatSetting(change)) => {
            if !settings.apply(change) {
                display.write(change, effects);
            }
        }
        CoreEvent::User(UserAction::SetDefaultHideMutedChannels { hide, apply_to_all }) => {
            display.set_default_hide_muted(
                *hide,
                *apply_to_all,
                ctx.guilds.by_id.keys().copied(),
                effects,
            );
        }
        CoreEvent::Gateway(GatewayEvent::Ready(ready)) => {
            display.take_account(&ready.user_settings)
        }
        CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(user_settings)) => {
            display.take_account(user_settings);
        }
        CoreEvent::Api(ApiResult::UserSettingsPatched {
            settings: user_settings,
            ..
        }) => {
            display.take_account(user_settings);
        }
        CoreEvent::EffectFailed { id, .. } => display.pending.retain(|(sent, _)| sent != id),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Apply to all communities" leads to one `SetHideMutedChannels` per guild, in id order,
    /// after the default is written; "new communities only" to none (Daily use 22c).
    #[test]
    fn default_hide_muted_apply_to_all_follow_ups() {
        let mut next_id = 1;
        let mut effects = Effects::new(&mut next_id);
        let mut display = SyncedDisplay::default();
        let guilds = [Snowflake(30), Snowflake(10), Snowflake(20)];
        display.set_default_hide_muted(true, true, guilds, &mut effects);
        let follow_ups: Vec<_> = display
            .take_follow_ups()
            .into_iter()
            .map(|event| match event {
                CoreEvent::User(UserAction::SetHideMutedChannels { guild_id, hide }) => {
                    (guild_id, hide)
                }
                other => panic!("unexpected follow-up {other:?}"),
            })
            .collect();
        assert_eq!(follow_ups, [10, 20, 30].map(|id| (Snowflake(id), true)));
        assert!(display.take_follow_ups().is_empty(), "taken once");

        display.set_default_hide_muted(false, false, guilds, &mut effects);
        assert!(display.take_follow_ups().is_empty());
        // Both wrote the default: on, then off again.
        assert_eq!(effects.finish().len(), 2);
    }
}

//! Selectors: data the UI needs that is derived from the store on demand instead of being
//! stored twice. They take `&App` and never change it.

pub mod accounts;
pub mod composer;
pub mod content;
pub mod cosmetics;
pub mod keep_awake;
// i18n Task 6.
pub mod language_page;
pub mod members;
pub mod messages;
pub mod profile;
pub mod profile_edit;
pub mod settings_pages;
pub mod sidebar;
pub mod storage;
pub mod streams;
pub mod update;
pub mod voice;
pub mod voice_note;
pub mod voice_status;

pub use crate::chat::actions::message_actions;
pub use crate::presence::{
    CustomStatusModalModel, CustomStatusView, StatusPopoutModel, custom_status,
    custom_status_modal, status_popout,
};
pub use accounts::group_label;
pub use composer::{ComposerModel, Counter, EditingModel, ReplyModel, Slowmode, composer};
pub use keep_awake::{
    AwakeReason, KeepAwakeDemand, ShareStage, keep_awake_demand, keep_awake_reasons,
    keep_display_awake,
};
pub use messages::{
    MessageListItem, TimelineItem, blocked_group_label, message_list, message_list_with_offset,
    timeline, timeline_with_offset,
};
pub use settings_pages::spellcheck;
pub use sidebar::{
    ChannelIcon, DmAvatar, DmRowModel, DmWelcome, FriendPickerModel, FriendRow, RowClick,
    SidebarSection, can_view, channel_tree, dm_list, dm_name, dm_row, dm_welcome, drop_accepted,
    friend_picker, guild_order, personal_notes, rail_dms, row_click, row_icon, sidebar_threads,
};
pub use storage::{ACCOUNT_FILE_NOTICE, UNREADABLE_NOTICE, UPGRADE_FAILED_NOTICE, storage_notice};
pub use streams::{Spectator, StreamRow, is_streaming, spectators, stream_of, streams_in_channel};
pub use update::{
    ChangeLine, SHOW_ALL_CHANGES, SHOW_FEWER_CHANGES, UpdateButtonModel, UpdateIcon,
    UpdateSettingsModel, WHATS_NEW_FOLDED, WhatsNew, client_info, update_button, update_settings,
    whats_new,
};
pub use voice::{
    VoiceBadge, VoiceParticipantRow, dm_voice_badge, guild_voice_badge, is_speaking, self_speaking,
    voice_channel_participants, voice_channel_user_count, voice_channels_participants, voice_ping,
};
pub use voice_status::{client_voice_status, voice_status};

pub use crate::chat::expressions::{
    EmojiCell, EmojiPickerModel, EmojiSection, GifPickerModel, MemePickerModel, PickerFilter,
    SectionIcon, StickerPickerModel, StickerSection, Usability, emoji_picker, gif_picker,
    meme_picker, sticker_picker, usable,
};
pub use crate::chat::reactions::{ReactionModel, quick_reactions, reactions};
// Search's selectors live with its reducer (Text chat 17).
pub use crate::chat::announcements::{
    announcement_actions, can_crosspost, can_follow, crosspost_card, crosspost_nudge,
    follow_targets,
};
pub use crate::chat::search::{
    ResultGroup, SearchResultsModel, SearchResultsState, Suggestion, SuggestionKind,
    SuggestionSection, search_results, search_suggestions,
};
pub use crate::chat::thread_admin::{
    MenuItem as ThreadMenuItem, thread_browser, thread_composer_notice, thread_header, thread_link,
    thread_members, thread_menu, thread_starter, thread_welcome,
};
pub use crate::chat::threads::{
    ThreadChipModel, ThreadPanelModel, can_create_thread, thread_chip, thread_panel,
};

pub use crate::voice::soundboard::{
    ActiveEffect, PickerModel, PickerSection, PickerSectionKind, PickerSound, SoundboardBlock,
    SoundboardTabModel, SoundboardTabRow, active_effects, can_manage_sound, can_upload_sound,
    can_use_soundboard, guild_soundboard_tab, search_rank, soundboard_picker,
};

pub use crate::voice::entrance::{
    EntranceResolved, EntranceRow, EntranceSettingsModel, ScopeTile, entrance_settings,
};

pub use crate::chat::media::{AudioPlayerModel, PlaybackModel, audio_player, media_playback};
// The forum and media views live with their reducer (Text chat 39).
pub use crate::chat::forums::{
    ForumComposerModel, ForumViewModel, PostCardModel, forum_view, post_card,
};
pub use crate::chat::navigation::{NewMessagesBar, jump_to_present, new_messages_bar};
pub use crate::chat::uploads::{FileKind, TrayItem, upload_progress, upload_tray};
pub use crate::chat::video::{VideoPlayerModel, format_media_time, gifv_playing, video_player};

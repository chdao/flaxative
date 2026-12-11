//! The context menu of a voice participant, opened by a right-click on their row in the
//! sidebar (`fork:fluxer_app/src/features/ui/action_menu/VoiceParticipantContextMenu.tsx`,
//! `items/VoiceParticipantMenuData.tsx`, `items/MoveToChannelSubmenu.tsx`).
//!
//! [`model`] is the testable half: which rows show, in the original's order, computed from
//! the store. For another user: the user volume slider (0–200 %, see
//! [`slider`](crate::widgets::slider)); "Mute" (playback, for this listener only), the
//! "Entrance sound" submenu (mute their entrance sound, its volume 0–200 %; in DM calls too)
//! and "Mute soundboard"; "Move to…" with the voice channels they can be moved to; and the
//! moderation rows. For oneself: mute, deafen and the voice settings, then the moderation
//! rows the original also offers on oneself. The moderation rows need `MUTE_MEMBERS`,
//! `DEAFEN_MEMBERS` and `MOVE_MEMBERS`, here in the participant's voice channel (the
//! original asks the guild; the channel's overwrites can only take away from that).
//!
//! First, "View profile", "Mention" (while the focused channel takes messages), "Message"
//! ("Open DM", which asks first, for a blocked user), "Start voice call" and "Add note"; and
//! after the local controls of another user, "Change friend nickname" (before "Change
//! nickname"), then the relationship rows ("Remove friend", "Accept friend request" and
//! "Ignore friend request", or "Add friend") and "Block" / "Unblock"; all from the user
//! menu's builder ([`menus::user::participant_rows`](super::menus::user::participant_rows),
//! #476, #636), which asks first as [`social::confirm_rule`](flaxative_core::social::confirm_rule)
//! says (Shift skips where it may, as in the user menu).
//!
//! "Change nickname" (for another member, after the local controls) and "Timeout" /
//! "Remove timeout", "Kick member" and "Ban member" (after the moderation rows) come from the
//! member menu's builders, [`menus::user::change_nickname`] and
//! [`menus::user::moderation_rows`] (Server administration 20; spec §3.1 row 68,
//! `VoiceParticipantMenuData.tsx:1022-1335`), for a member the store knows.
//!
//! The camera rows (Camera spec §10.3, row 36; `VoiceParticipantMenuData.tsx:480-571,
//! 688-724,895-929,970-981`), in the original's positions: "Focus this person" / "Focus this
//! device" / "Unfocus" for a participant of this call with a live camera (or the one pinned)
//! and "Disable video locally" for another's camera, after the local controls; on the own
//! tile with the camera off, "Preview camera" before the voice settings; on another device
//! of oneself with its camera on, "Turn off device camera"; on the row of oneself on several
//! devices, "Turn off all device cameras" in its own group; and, opened from a call tile
//! ([`Surface::CallTile`]), "Show non-video participants" in its own group before the
//! moderation.
//!
//! The original's rows that belong to later sub-projects are left out, not disabled:
//! pop-out and connection volume. The menu ends with its advanced group: in developer mode
//! "Copy device ID" for one connection (Settings plan Task 20) and "Debug user"
//! ([`record_debug`](flaxative_core::record_debug)), then "Copy user ID" in every mode
//! (#1243; `VoiceParticipantMenuData.tsx:1338-1365`).
//!
//! While the participant shares their screen, the rows of the
//! [`stream_menu`](super::stream_menu) follow the listener's own controls (the stream
//! section; the original shows them on the stream tile's menu only).
//!
//! [`State`] is the view state of an open menu; [`view`] draws it over the screen with
//! [`context_menu`](crate::widgets::context_menu).

use flaxative_core::menus::{self, MenuItem, MenuItemId, MenuItemKind};
use flaxative_core::voice::camera::{CameraAction, ConnectionRef, has_live_camera};
use flaxative_core::voice::{ModerationFailureModal, VoiceSettingChange, moderation_failure};
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_i18n::{msg, t, tc};
use fluxer_proto::gateway::VoiceState;
use fluxer_proto::{Channel, ChannelType, Permissions, Snowflake};
use iced::widget::{column, row, text};
use iced::{Fill, Pixels, Point};

use super::Message as MainMessage;
use super::modals::upload_errors::ErrorModal;
use super::modals::voice_refusal;
use super::stream_menu;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::slider;

/// `MENTION_DESCRIPTOR`.
pub const MENTION: &str = msg!("Mention");
/// `MESSAGE_DESCRIPTOR`.
pub const MESSAGE: &str = msg!(ctx: "message-action", "Message");
/// `OPEN_DM_DESCRIPTOR`: "Message" for a blocked user.
pub const OPEN_DM: &str = msg!("Open DM");
/// `VOICE_USER_VOLUME_DESCRIPTOR`.
pub const USER_VOLUME: &str = msg!("User volume");
/// `MUTE_PLAYBACK_DESCRIPTOR` and `MUTE_MICROPHONE_DESCRIPTOR`: both say "Mute".
pub const MUTE: &str = msg!(ctx: "playback-control-action", "Mute");
/// [`MUTE`] for oneself, with `MUTE_MICROPHONE_DESCRIPTOR`'s context.
const MUTE_MICROPHONE: &str = msg!(ctx: "voice-control-action", "Mute");
/// `MUTE_SOUNDBOARD_DESCRIPTOR`.
pub const MUTE_SOUNDBOARD: &str = msg!("Mute soundboard");
/// `ENTRANCE_SOUND_SUBMENU_DESCRIPTOR`.
pub const ENTRANCE_SOUND: &str = msg!("Entrance sound");
/// `MUTE_ENTRANCE_SOUND_DESCRIPTOR`.
pub const MUTE_ENTRANCE_SOUND: &str = msg!("Mute entrance sound");
/// `ENTRANCE_SOUND_VOLUME_DESCRIPTOR`.
pub const ENTRANCE_SOUND_VOLUME: &str = msg!("Entrance sound volume");
/// The entrance sound volume slider's top: `maxValue: 200` (default 100, the detent).
pub const MAX_ENTRANCE_VOLUME: u8 = 200;
/// `VOICE_DEAFEN_DESCRIPTOR`.
pub const DEAFEN: &str = msg!("Deafen");
/// `VOICE_VIDEO_SETTINGS_MENU_DESCRIPTOR`.
pub const VOICE_SETTINGS: &str = msg!("Voice & video settings");
/// `MOVE_TO_DESCRIPTOR`.
pub const MOVE_TO: &str = msg!("Move to…");
/// `MOVE_DEVICE_TO_DESCRIPTOR`: one device of a user on several.
pub const MOVE_DEVICE_TO: &str = msg!("Move device to…");
/// `MOVE_ALL_DEVICES_TO_DESCRIPTOR`: the row of a user on several devices.
pub const MOVE_ALL_DEVICES_TO: &str = msg!("Move all devices to…");
/// `VOICE_COMMUNITY_MUTE_DESCRIPTOR`.
pub const COMMUNITY_MUTE: &str = msg!("Community mute");
/// `VOICE_COMMUNITY_DEAFEN_DESCRIPTOR`.
pub const COMMUNITY_DEAFEN: &str = msg!("Community deafen");
/// `VOICE_DISCONNECT_DEVICE_DESCRIPTOR`: the original says "device" whenever the menu is
/// for one connection, which it always is when this row shows.
pub const DISCONNECT_DEVICE: &str = msg!("Disconnect device");
/// `FOCUS_THIS_PERSON_DESCRIPTOR`, `FOCUS_THIS_DEVICE_DESCRIPTOR` (a user on several
/// devices), `UNFOCUS_DESCRIPTOR`.
pub const FOCUS_THIS_PERSON: &str = msg!("Focus this person");
pub const FOCUS_THIS_DEVICE: &str = msg!("Focus this device");
pub const UNFOCUS: &str = msg!("Unfocus");
/// `PREVIEW_CAMERA_DESCRIPTOR`.
pub const PREVIEW_CAMERA: &str = msg!("Preview camera");
/// `DISABLE_VIDEO_LOCALLY_DESCRIPTOR`.
pub const DISABLE_VIDEO_LOCALLY: &str = msg!("Disable video locally");
/// `SHOW_NON_VIDEO_PARTICIPANTS_DESCRIPTOR`.
pub const SHOW_NON_VIDEO: &str = msg!("Show non-video participants");
/// `TURN_OFF_DEVICE_CAMERA_DESCRIPTOR`.
pub const TURN_OFF_DEVICE_CAMERA: &str = msg!("Turn off device camera");
/// `TURN_OFF_ALL_DEVICE_CAMERAS_DESCRIPTOR`.
pub const TURN_OFF_ALL_DEVICE_CAMERAS: &str = msg!("Turn off all device cameras");
/// `COPY_DEVICE_ID_DESCRIPTOR` (`voice_participant_menu_data/shared.ts:5`).
pub const COPY_DEVICE_ID: &str = msg!("Copy device ID");
/// `COPY_USER_ID_DESCRIPTOR`.
pub const COPY_USER_ID: &str = msg!("Copy user ID");

/// The slider row: `.sliderItem { padding: 0.375rem 0.5rem; gap: 0.25rem }` around the
/// 18 px label line and the slider.
const SLIDER_PADDING: [f32; 2] = [6.0, 8.0];
const SLIDER_GAP: f32 = 4.0;
pub(crate) const SLIDER_ROW_HEIGHT: f32 = 6.0 + 18.0 + SLIDER_GAP + slider::HEIGHT + 6.0;
/// `.sliderLabel { font-size: 0.8125rem }`, `.sliderValue { font-size: 0.75rem }`.
const SLIDER_LABEL_SIZE: f32 = 13.0;
const SLIDER_VALUE_SIZE: f32 = 12.0;
const SLIDER_LINE_HEIGHT: f32 = 18.0;
/// The slider's top: `maxValue: 200`.
const MAX_VOLUME: u8 = 200;

/// An open participant menu: whose, where, and which submenu is open.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub user_id: Snowflake,
    /// The connection the menu is for, or `None` for the user as a whole (the row of a
    /// user on several devices).
    pub connection_id: Option<String>,
    /// Where it opened, in window coordinates.
    pub position: Point,
    /// The index of the open submenu among the menu's rows.
    pub submenu: Option<usize>,
    /// Where it was opened from.
    pub surface: Surface,
}

/// Where a participant menu opens from (the original's `surface`): some rows are a call
/// tile's only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    /// The participant's row in the sidebar (`participant-list`).
    #[default]
    List,
    /// The participant's tile in the call view: a right-click or its "⋯" (`call-tile`).
    CallTile,
}

/// What the user did in the menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A click outside the menu, or Escape.
    Close,
    /// "Mention": `@name` into the composer.
    Mention,
    /// "Message" / "Open DM": their DM (asking first for a blocked user).
    MessageUser,
    /// Open the submenu at this row index, or close it.
    Submenu(Option<usize>),
    /// The user volume slider moved to this percentage.
    SetVolume(u8),
    /// "Mute": stop or start hearing the participant, for this listener only.
    MutePlayback(bool),
    MuteSoundboard(bool),
    /// "Mute entrance sound": stop or start hearing the participant's entrance sound.
    MuteEntrance(bool),
    /// The entrance sound volume slider moved to this percentage.
    SetEntranceVolume(u8),
    /// The own mute and deafen switches, as the user area's buttons.
    ToggleSelfMute,
    ToggleSelfDeaf,
    OpenVoiceSettings,
    CommunityMute(bool),
    CommunityDeafen(bool),
    Disconnect,
    /// Move the participant to this voice channel.
    MoveTo(Snowflake),
    /// A row of the stream section, about the participant's screen share.
    Stream(stream_menu::Message),
    /// The X, the backdrop or Escape of the moderation failure modal (Daily use 36).
    DismissFailure,
    /// A member administration row: what the member menu's row of the same id sends.
    Admin(AdminRow),
    /// A row of the user menu: what the user menu's row of the same id sends (#636).
    User(UserRow),
    /// "Focus this person" / "Focus this device".
    Focus,
    /// "Unfocus".
    Unfocus,
    /// "Preview camera": the "Camera preview" modal.
    PreviewCamera,
    /// "Disable video locally" ticked or unticked.
    DisableVideoLocally(bool),
    /// "Show non-video participants" ticked or unticked.
    ShowNonVideo(bool),
    /// "Turn off device camera": the camera of this other device of oneself.
    TurnOffDeviceCamera,
    /// "Turn off all device cameras": those of every other device of oneself.
    TurnOffAllDeviceCameras,
    /// "Copy device ID" (developer mode): the connection's id goes to the clipboard, which
    /// the shell writes; the menu closes (Settings plan Task 20).
    CopyDeviceId(String),
    /// "Copy user ID": the participant's id goes to the clipboard as the user menu's row
    /// does; the menu closes (#1243).
    CopyUserId,
    /// "Debug user" (developer mode): the user's debug dialog (#1243).
    DebugUser,
}

/// A row of the user menu the participant menu takes ([`menus::user::participant_rows`]
/// (super::menus::user::participant_rows)), but "Mention" and "Message" (#636).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserRow {
    ViewProfile,
    StartVoiceCall,
    AddNote,
    ChangeFriendNickname,
    RemoveFriend,
    AcceptFriendRequest,
    IgnoreFriendRequest,
    AddFriend,
    Block,
    Unblock,
}

impl UserRow {
    const ALL: [Self; 10] = [
        Self::ViewProfile,
        Self::StartVoiceCall,
        Self::AddNote,
        Self::ChangeFriendNickname,
        Self::RemoveFriend,
        Self::AcceptFriendRequest,
        Self::IgnoreFriendRequest,
        Self::AddFriend,
        Self::Block,
        Self::Unblock,
    ];

    /// The row of the user menu with the same id.
    fn of(item: &MenuItem) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|row| row.id() == item.id.as_str())
    }

    const fn id(self) -> &'static str {
        match self {
            Self::ViewProfile => "view-profile",
            Self::StartVoiceCall => "start-voice-call",
            Self::AddNote => "add-note",
            Self::ChangeFriendNickname => "change-friend-nickname",
            Self::RemoveFriend => "remove-friend",
            Self::AcceptFriendRequest => "accept-friend-request",
            Self::IgnoreFriendRequest => "ignore-friend-request",
            Self::AddFriend => "add-friend",
            Self::Block => "block",
            Self::Unblock => "unblock",
        }
    }

    /// The original's label (`VIEW_PROFILE_DESCRIPTOR`, …), as the user menu's.
    #[must_use]
    pub fn label(self) -> &'static str {
        t(match self {
            Self::ViewProfile => msg!("View profile"),
            Self::StartVoiceCall => msg!("Start voice call"),
            Self::AddNote => msg!("Add note"),
            Self::ChangeFriendNickname => msg!("Change friend nickname"),
            Self::RemoveFriend => msg!("Remove friend"),
            Self::AcceptFriendRequest => msg!("Accept friend request"),
            Self::IgnoreFriendRequest => msg!("Ignore friend request"),
            Self::AddFriend => msg!("Add friend"),
            Self::Block => msg!("Block"),
            Self::Unblock => msg!("Unblock"),
        })
    }

    /// Drawn in the danger colour: "Block" only (`danger: true`).
    #[must_use]
    pub const fn danger(self) -> bool {
        matches!(self, Self::Block)
    }

    /// Whether the row belongs to the first group (`primaryActions`); the others end the
    /// participant actions (`relationshipActions`).
    const fn primary(self) -> bool {
        matches!(
            self,
            Self::ViewProfile | Self::StartVoiceCall | Self::AddNote
        )
    }
}

/// A member administration row of the menu, built by the member menu's builders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminRow {
    ChangeNickname,
    Timeout,
    RemoveTimeout,
    Kick,
    Ban,
}

impl AdminRow {
    /// The row of the member menu with the same id.
    fn of(item: &MenuItem) -> Option<Self> {
        [
            Self::ChangeNickname,
            Self::Timeout,
            Self::RemoveTimeout,
            Self::Kick,
            Self::Ban,
        ]
        .into_iter()
        .find(|row| row.id() == item.id)
    }

    fn id(self) -> MenuItemId {
        match self {
            Self::ChangeNickname => MenuItemId::CHANGE_NICKNAME,
            Self::Timeout => MenuItemId::TIMEOUT_MEMBER,
            Self::RemoveTimeout => MenuItemId::REMOVE_TIMEOUT,
            Self::Kick => MenuItemId::KICK_MEMBER,
            Self::Ban => MenuItemId::BAN_MEMBER,
        }
    }

    /// The original's label.
    #[must_use]
    pub fn label(self) -> &'static str {
        t(match self {
            Self::ChangeNickname => menus::user::CHANGE_NICKNAME,
            Self::Timeout => menus::user::TIMEOUT,
            Self::RemoveTimeout => menus::user::REMOVE_TIMEOUT,
            Self::Kick => menus::user::KICK_MEMBER,
            Self::Ban => menus::user::BAN_MEMBER,
        })
    }

    /// Drawn in the danger colour: all but "Change nickname" and "Remove timeout".
    #[must_use]
    pub fn danger(self) -> bool {
        !matches!(self, Self::ChangeNickname | Self::RemoveTimeout)
    }
}

/// The member menu's rows the participant menu takes for `user_id` in `guild_id`:
/// "Change nickname" (another member's only, as `VoiceParticipantMenuData.tsx:1028`), and
/// the moderation rows but "Transfer ownership". Nothing for a member the store does not
/// know (`if (guildId && member)`).
fn admin_rows(
    app: &App,
    guild_id: Snowflake,
    user_id: Snowflake,
    is_self: bool,
) -> (Option<MenuItem>, Vec<MenuItem>) {
    let known = app
        .guilds
        .by_id
        .get(&guild_id)
        .is_some_and(|record| record.members.contains_key(&user_id));
    if !known {
        return (None, Vec::new());
    }
    let nickname = (!is_self)
        .then(|| menus::user::change_nickname(app, guild_id, user_id))
        .flatten();
    let moderation = menus::user::moderation_rows(app, guild_id, user_id)
        .into_iter()
        .filter(|item| AdminRow::of(item).is_some())
        .collect();
    (nickname, moderation)
}

/// One row of the menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// "Mention" (#476).
    Mention,
    /// "Message", or "Open DM" when the user is `blocked` (#476).
    Message {
        blocked: bool,
    },
    /// The user volume slider at this percentage.
    UserVolume(u8),
    MutePlayback(bool),
    MuteSoundboard(bool),
    /// A row that opens `entries` next to the menu ("Entrance sound").
    Submenu {
        label: &'static str,
        entries: Vec<Entry>,
    },
    /// "Mute entrance sound", in the "Entrance sound" submenu.
    MuteEntrance(bool),
    /// The entrance sound volume slider at this percentage, in the same submenu.
    EntranceVolume(u8),
    /// The own mute switch.
    Mute(bool),
    /// The own deafen switch.
    Deafen(bool),
    VoiceSettings,
    /// The voice channels the participant can be moved to, with their names.
    MoveTo(Vec<(Snowflake, String)>),
    CommunityMute(bool),
    CommunityDeafen(bool),
    Disconnect,
    /// A row of the stream section.
    Stream(stream_menu::Entry),
    /// A member administration row.
    Admin(AdminRow),
    /// A row of the user menu (#636).
    User(UserRow),
    /// "Focus this person", "Focus this device" or "Unfocus".
    Focus(FocusRow),
    PreviewCamera,
    /// "Disable video locally", ticked or not.
    DisableVideoLocally(bool),
    /// "Show non-video participants", ticked or not.
    ShowNonVideo(bool),
    TurnOffDeviceCamera,
    TurnOffAllDeviceCameras,
    /// "Copy device ID" with the connection's id (developer mode,
    /// `VoiceParticipantMenuData.tsx:381-394`).
    CopyDeviceId(String),
    /// "Copy user ID" (`VoiceParticipantMenuData.tsx:1357-1365`).
    CopyUserId,
    /// "Debug user" (developer mode, `VoiceParticipantMenuData.tsx:1338-1356`).
    DebugUser,
}

/// What the focus row says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusRow {
    /// "Focus this person".
    Person,
    /// "Focus this device": the user is in voice from several devices.
    Device,
    /// "Unfocus": this connection is the one pinned.
    Unfocus,
}

impl FocusRow {
    /// The original's label.
    #[must_use]
    pub fn label(self) -> &'static str {
        t(match self {
            Self::Person => FOCUS_THIS_PERSON,
            Self::Device => FOCUS_THIS_DEVICE,
            Self::Unfocus => UNFOCUS,
        })
    }
}

/// The menu of one participant.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuModel {
    pub user_id: Snowflake,
    /// The guild of the participant's voice channel; `None` in a DM call.
    pub guild_id: Option<Snowflake>,
    pub connection_id: Option<String>,
    /// What the [`Entry::MoveTo`] row says.
    pub move_label: &'static str,
    /// The rows, in groups separated by a line.
    pub groups: Vec<Vec<Entry>>,
}

impl MenuModel {
    /// The label of every row, in order.
    #[must_use]
    pub fn labels(&self) -> Vec<&'static str> {
        self.groups
            .iter()
            .flatten()
            .map(|entry| match entry {
                Entry::Mention => t(MENTION),
                Entry::Message { blocked: false } => tc("message-action", MESSAGE),
                Entry::Message { blocked: true } => t(OPEN_DM),
                Entry::UserVolume(_) => t(USER_VOLUME),
                Entry::MutePlayback(_) => tc("playback-control-action", MUTE),
                Entry::Mute(_) => tc("voice-control-action", MUTE_MICROPHONE),
                Entry::MuteSoundboard(_) => t(MUTE_SOUNDBOARD),
                Entry::Submenu { label, .. } => t(label),
                Entry::MuteEntrance(_) => t(MUTE_ENTRANCE_SOUND),
                Entry::EntranceVolume(_) => t(ENTRANCE_SOUND_VOLUME),
                Entry::Deafen(_) => t(DEAFEN),
                Entry::VoiceSettings => t(VOICE_SETTINGS),
                Entry::MoveTo(_) => t(self.move_label),
                Entry::CommunityMute(_) => t(COMMUNITY_MUTE),
                Entry::CommunityDeafen(_) => t(COMMUNITY_DEAFEN),
                Entry::Disconnect => t(DISCONNECT_DEVICE),
                Entry::Stream(entry) => entry.label(),
                Entry::Admin(row) => row.label(),
                Entry::User(row) => row.label(),
                Entry::Focus(row) => row.label(),
                Entry::PreviewCamera => t(PREVIEW_CAMERA),
                Entry::DisableVideoLocally(_) => t(DISABLE_VIDEO_LOCALLY),
                Entry::ShowNonVideo(_) => t(SHOW_NON_VIDEO),
                Entry::TurnOffDeviceCamera => t(TURN_OFF_DEVICE_CAMERA),
                Entry::TurnOffAllDeviceCameras => t(TURN_OFF_ALL_DEVICE_CAMERAS),
                Entry::CopyDeviceId(_) => t(COPY_DEVICE_ID),
                Entry::CopyUserId => t(COPY_USER_ID),
                Entry::DebugUser => t(flaxative_core::record_debug::DEBUG_USER),
            })
            .collect()
    }
}

/// The voice state the menu is about: the connection's, or the user's first one.
fn target_state<'a>(
    app: &'a App,
    user_id: Snowflake,
    connection_id: Option<&str>,
) -> Option<&'a VoiceState> {
    connection_id
        .and_then(|connection| app.voice.states.by_connection(connection))
        .filter(|state| state.user_id == user_id)
        .or_else(|| app.voice.states.of_user(user_id).next())
}

/// What the menu of `user_id`'s `connection_id` (or of the user as a whole) shows, opened
/// from the sidebar.
#[must_use]
pub fn model(app: &App, user_id: Snowflake, connection_id: Option<&str>) -> MenuModel {
    model_on(app, user_id, connection_id, Surface::List)
}

/// Whether `connection_id` is in the call this client is in.
fn in_this_call(app: &App, connection_id: &str) -> bool {
    let voice = &app.voice;
    voice.connection.is_live()
        && voice
            .connection
            .target()
            .zip(voice.states.by_connection(connection_id))
            .is_some_and(|(target, state)| state.channel_id == Some(target.channel_id))
}

/// The focus row of `connection_id`: "Unfocus" for the pinned one, else "Focus this
/// person" / "Focus this device" for a connection of this call with a live camera
/// (`VoiceParticipantMenuData.tsx:480-528`).
fn focus_row(app: &App, user_id: Snowflake, connection_id: &str) -> Option<FocusRow> {
    if app
        .voice
        .camera
        .remote
        .pinned()
        .is_some_and(|pinned| pinned.connection_id == connection_id)
    {
        return Some(FocusRow::Unfocus);
    }
    if !in_this_call(app, connection_id) || !has_live_camera(app, connection_id) {
        return None;
    }
    // Over every guild and DM call, as the original counts.
    Some(if app.voice.states.of_user(user_id).count() > 1 {
        FocusRow::Device
    } else {
        FocusRow::Person
    })
}

/// What the menu of `user_id`'s `connection_id` (or of the user as a whole) shows, opened
/// from `surface`.
#[must_use]
pub fn model_on(
    app: &App,
    user_id: Snowflake,
    connection_id: Option<&str>,
    surface: Surface,
) -> MenuModel {
    let state = target_state(app, user_id, connection_id);
    let guild_id = state.and_then(|state| state.guild_id);
    let channel_id = state.and_then(|state| state.channel_id);
    let mut menu = MenuModel {
        user_id,
        guild_id,
        connection_id: connection_id.map(str::to_owned),
        move_label: MOVE_TO,
        groups: Vec::new(),
    };
    let Some(me) = app.session.user().map(|user| user.id) else {
        return menu;
    };
    let is_self = me == user_id;
    let channel = channel_id.and_then(|id| app.channels.by_id.get(&id));

    // "View profile", "Mention", "Message", "Start voice call" and "Add note" first
    // (`VoiceParticipantMenuData.tsx:463-678`, #476, #636); the relationship rows end the
    // participant actions of another user.
    let mut first = Vec::new();
    let mut relationship = Vec::new();
    for item in &super::menus::user::participant_rows(app, user_id) {
        match item.id.as_str() {
            "mention" => first.push(Entry::Mention),
            "message" => first.push(Entry::Message { blocked: false }),
            "open-dm" => first.push(Entry::Message { blocked: true }),
            _ => match UserRow::of(item) {
                Some(row) if row.primary() => first.push(Entry::User(row)),
                Some(row) => relationship.push(Entry::User(row)),
                None => {}
            },
        }
    }
    if !first.is_empty() {
        menu.groups.push(first);
    }
    let permissions = channel.map_or(Permissions::empty(), |channel| {
        app.guilds.permissions_in(me, channel)
    });
    // The user's connections in this guild.
    let devices = guild_id.map_or(0, |guild_id| {
        app.voice
            .states
            .of_user(user_id)
            .filter(|state| state.guild_id == Some(guild_id))
            .count()
    });

    let focus = connection_id.and_then(|connection| focus_row(app, user_id, connection));
    let own_connection = app.voice.connection.connection_id();
    if is_self {
        let local = app.machine.voice.local;
        let mut own = vec![Entry::Mute(local.self_mute), Entry::Deafen(local.self_deaf)];
        // A device of oneself in a menu of one of several: its camera, when on
        // (`TURN_OFF_DEVICE_CAMERA_DESCRIPTOR`).
        if devices > 1
            && connection_id
                .and_then(|connection| app.voice.states.by_connection(connection))
                .is_some_and(|state| state.self_video)
        {
            own.push(Entry::TurnOffDeviceCamera);
        }
        own.extend(focus.map(Entry::Focus));
        // The own tile with the camera off (`isCurrentUser && !isCameraLive`, call tiles).
        let own_tile = connection_id.is_some_and(|connection| Some(connection) == own_connection);
        if surface == Surface::CallTile
            && own_tile
            && connection_id.is_some_and(|connection| !has_live_camera(app, connection))
        {
            own.push(Entry::PreviewCamera);
        }
        own.push(Entry::VoiceSettings);
        menu.groups.push(own);
        // The row of oneself on several devices: the device group.
        if connection_id.is_none() && devices > 1 && own_connection.is_some() {
            menu.groups.push(vec![Entry::TurnOffAllDeviceCameras]);
        }
    } else {
        menu.groups
            .push(vec![Entry::UserVolume(app.voice.volumes.volume(user_id))]);
        let listeners = &app.voice.entrance_listeners;
        let mut local = vec![
            Entry::MutePlayback(app.voice.volumes.is_locally_muted(user_id)),
            // Regardless of the guild, unlike "Mute soundboard" (`buildEntranceSoundControls`).
            Entry::Submenu {
                label: ENTRANCE_SOUND,
                entries: vec![
                    Entry::MuteEntrance(listeners.is_muted(user_id)),
                    Entry::EntranceVolume(listeners.volume(user_id)),
                ],
            },
        ];
        // Not on an instance without the soundboard (#1407): nobody can play a sound there.
        if guild_id.is_some() && app.session.soundboard.is_supported() {
            local.push(Entry::MuteSoundboard(
                app.voice.soundboard.listener_mutes.contains(&user_id),
            ));
        }
        local.extend(focus.map(Entry::Focus));
        // Another's camera in this call (`source.kind === 'camera'`).
        if let Some(connection) = connection_id
            && in_this_call(app, connection)
            && has_live_camera(app, connection)
        {
            local.push(Entry::DisableVideoLocally(
                app.voice.camera.remote.is_disabled_locally(connection),
            ));
        }
        // The relationship actions end the participant actions (`relationshipActions`):
        // "Change friend nickname", "Change nickname", the friend rows, "Block".
        let (nickname_rows, friend_rows): (Vec<Entry>, Vec<Entry>) = relationship
            .into_iter()
            .partition(|entry| *entry == Entry::User(UserRow::ChangeFriendNickname));
        local.extend(nickname_rows);
        if let Some(guild_id) = guild_id {
            local.extend(
                admin_rows(app, guild_id, user_id, is_self)
                    .0
                    .as_ref()
                    .and_then(AdminRow::of)
                    .map(Entry::Admin),
            );
        }
        local.extend(friend_rows);
        menu.groups.push(local);
    }

    // The stream section: the one connection's share.
    if let Some(stream) =
        connection_id.and_then(|connection| stream_menu::of_participant(app, user_id, connection))
    {
        menu.groups.extend(
            stream
                .groups
                .into_iter()
                .map(|group| group.into_iter().map(Entry::Stream).collect()),
        );
    }

    // The call tile's display group (`displayActions`).
    if surface == Surface::CallTile {
        menu.groups.push(vec![Entry::ShowNonVideo(
            app.machine.voice.settings.video.show_non_video_participants,
        )]);
    }

    let Some(guild_id) = guild_id else {
        push_advanced(&mut menu, app);
        return menu;
    };

    // "Move to…": not for oneself (that is joining another channel).
    if !is_self && permissions.contains(Permissions::MOVE_MEMBERS) {
        let channels = move_targets(app, me, user_id, guild_id, channel_id);
        if !channels.is_empty() {
            menu.move_label = match connection_id {
                None => MOVE_ALL_DEVICES_TO,
                Some(_) if devices > 1 => MOVE_DEVICE_TO,
                Some(_) => MOVE_TO,
            };
            menu.groups.push(vec![Entry::MoveTo(channels)]);
        }
    }

    let mut moderation = Vec::new();
    let member = app
        .guilds
        .by_id
        .get(&guild_id)
        .and_then(|record| record.members.get(&user_id));
    if permissions.contains(Permissions::MUTE_MEMBERS) {
        let muted = state.is_some_and(|state| state.mute) || member.is_some_and(|m| m.mute);
        moderation.push(Entry::CommunityMute(muted));
    }
    if permissions.contains(Permissions::DEAFEN_MEMBERS) {
        let deafened = state.is_some_and(|state| state.deaf) || member.is_some_and(|m| m.deaf);
        moderation.push(Entry::CommunityDeafen(deafened));
    }
    // Not on the row of a user on several devices, as the original.
    if !is_self && connection_id.is_some() && permissions.contains(Permissions::MOVE_MEMBERS) {
        moderation.push(Entry::Disconnect);
    }
    moderation.extend(
        admin_rows(app, guild_id, user_id, is_self)
            .1
            .iter()
            .filter_map(AdminRow::of)
            .map(Entry::Admin),
    );
    if !moderation.is_empty() {
        menu.groups.push(moderation);
    }
    push_advanced(&mut menu, app);
    menu
}

/// The advanced group (`advancedActions`, last): "Copy device ID" for one connection, in
/// developer mode only (Settings spec §12), and "Debug user" in developer mode, then
/// "Copy user ID" in every mode
/// (`VoiceParticipantMenuData.tsx:1338-1365`, #1243).
fn push_advanced(menu: &mut MenuModel, app: &App) {
    let mut advanced = Vec::new();
    if let Some(connection) = menu
        .connection_id
        .clone()
        .filter(|_| app.user_settings.developer_mode())
    {
        advanced.push(Entry::CopyDeviceId(connection));
    }
    if flaxative_core::record_debug::rows_shown(app) {
        advanced.push(Entry::DebugUser);
    }
    advanced.push(Entry::CopyUserId);
    menu.groups.push(advanced);
}

/// The voice channels of the guild, in position order, other than the one the user is in,
/// that `me` may move members into and `user_id` may connect to.
fn move_targets(
    app: &App,
    me: Snowflake,
    user_id: Snowflake,
    guild_id: Snowflake,
    current: Option<Snowflake>,
) -> Vec<(Snowflake, String)> {
    let mut channels: Vec<&Channel> = app
        .channels
        .by_id
        .values()
        .filter(|channel| {
            channel.guild_id == Some(guild_id)
                && channel.r#type == ChannelType::GuildVoice
                && Some(channel.id) != current
                && app
                    .guilds
                    .permissions_in(me, channel)
                    .contains(Permissions::MOVE_MEMBERS)
                && app
                    .guilds
                    .permissions_in(user_id, channel)
                    .contains(Permissions::CONNECT)
        })
        .collect();
    channels.sort_by_key(|channel| (channel.position.unwrap_or(0), channel.id));
    channels
        .into_iter()
        // A menu row is text: a custom emoji is its `:name:`.
        .map(|channel| {
            let name = channel.name.as_deref().unwrap_or_default();
            (
                channel.id,
                flaxative_core::channel_name::plain(name).into_owned(),
            )
        })
        .collect()
}

/// Applies `message` to the open menu and says what the store has to be told. Actions
/// close the menu; the slider and the checkboxes leave it open, as the original's.
pub fn update(menu: &mut Option<State>, message: Message, app: &App) -> Vec<UserAction> {
    // The failure modal outlives the menu that sent the request.
    let Some(state) = menu.as_mut() else {
        // The failure modal outlives the menu that sent the request.
        return if message == Message::DismissFailure {
            vec![UserAction::DismissModerationFailure]
        } else {
            Vec::new()
        };
    };
    let user_id = state.user_id;
    let connection_id = state.connection_id.clone();
    let guild_id =
        target_state(app, user_id, connection_id.as_deref()).and_then(|state| state.guild_id);
    match message {
        Message::DismissFailure => vec![UserAction::DismissModerationFailure],
        Message::Admin(row) => {
            *menu = None;
            let Some(guild_id) = guild_id else {
                return Vec::new();
            };
            let is_self = app.session.user().is_some_and(|me| me.id == user_id);
            let (nickname, moderation) = admin_rows(app, guild_id, user_id, is_self);
            nickname
                .into_iter()
                .chain(moderation)
                .find(|item| item.id == row.id())
                .and_then(|item| match item.kind {
                    MenuItemKind::Action(action) => Some(action),
                    _ => None,
                })
                .into_iter()
                .collect()
        }
        Message::User(row) => {
            *menu = None;
            super::menus::user::participant_rows(app, user_id)
                .into_iter()
                .find(|item| UserRow::of(item) == Some(row))
                .and_then(|item| match item.kind {
                    MenuItemKind::Action(action) => Some(action),
                    _ => None,
                })
                .map(|action| match action {
                    // The profile in the participant's community
                    // (`openUserProfile(user.id, guildId)`).
                    UserAction::OpenProfileModal { user_id, tab, .. }
                        if row == UserRow::ViewProfile =>
                    {
                        UserAction::OpenProfileModal {
                            user_id,
                            guild_id,
                            tab,
                        }
                    }
                    other => other,
                })
                .into_iter()
                .collect()
        }
        Message::Close => {
            *menu = None;
            Vec::new()
        }
        Message::Mention => {
            *menu = None;
            vec![UserAction::MentionUser {
                user_id,
                channel_id: None,
            }]
        }
        Message::MessageUser => {
            *menu = None;
            vec![UserAction::MessageUser {
                user_id,
                confirmed: false,
            }]
        }
        Message::Submenu(index) => {
            state.submenu = index;
            Vec::new()
        }
        Message::SetVolume(percent) => vec![UserAction::SetUserVolume { user_id, percent }],
        Message::MutePlayback(muted) => vec![UserAction::SetLocalMute { user_id, muted }],
        Message::MuteSoundboard(muted) => vec![UserAction::SetSoundboardMute { user_id, muted }],
        Message::MuteEntrance(muted) => {
            vec![UserAction::SetEntranceListenerMute { user_id, muted }]
        }
        Message::SetEntranceVolume(percent) => {
            vec![UserAction::SetEntranceListenerVolume { user_id, percent }]
        }
        Message::ToggleSelfMute => vec![UserAction::ToggleSelfMute],
        Message::ToggleSelfDeaf => vec![UserAction::ToggleSelfDeaf],
        Message::OpenVoiceSettings => {
            *menu = None;
            vec![UserAction::OpenSettings(Some(SettingsTab::VoiceVideo))]
        }
        Message::CommunityMute(muted) => guild_id
            .map(|guild_id| UserAction::ServerMute {
                guild_id,
                user_id,
                muted,
            })
            .into_iter()
            .collect(),
        Message::CommunityDeafen(deafened) => guild_id
            .map(|guild_id| UserAction::ServerDeafen {
                guild_id,
                user_id,
                deafened,
            })
            .into_iter()
            .collect(),
        Message::Disconnect => {
            *menu = None;
            guild_id
                .map(|guild_id| UserAction::DisconnectUser {
                    guild_id,
                    user_id,
                    connection_id,
                })
                .into_iter()
                .collect()
        }
        Message::Stream(message) => {
            let Some(key) = connection_id.as_deref().and_then(|connection| {
                flaxative_core::selectors::stream_of(app, user_id, connection)
            }) else {
                return Vec::new();
            };
            let (told, closes) = stream_menu::action(&key, message);
            if closes {
                *menu = None;
            }
            told.into_iter().collect()
        }
        Message::Focus => {
            *menu = None;
            connection_id
                .map(|connection_id| {
                    UserAction::Camera(CameraAction::Focus(ConnectionRef {
                        user_id,
                        connection_id,
                    }))
                })
                .into_iter()
                .collect()
        }
        Message::Unfocus => {
            *menu = None;
            vec![UserAction::Camera(CameraAction::Unfocus)]
        }
        Message::PreviewCamera => {
            *menu = None;
            vec![UserAction::Camera(CameraAction::OpenPreview)]
        }
        Message::DisableVideoLocally(disabled) => connection_id
            .map(|connection_id| {
                UserAction::Camera(CameraAction::SetDisabledLocally {
                    connection_id,
                    disabled,
                })
            })
            .into_iter()
            .collect(),
        Message::ShowNonVideo(on) => vec![UserAction::SetVoiceSetting(
            VoiceSettingChange::ShowNonVideoParticipants(on),
        )],
        Message::TurnOffDeviceCamera => {
            *menu = None;
            connection_id
                .map(|connection_id| UserAction::Camera(CameraAction::TurnOffDevice(connection_id)))
                .into_iter()
                .collect()
        }
        Message::TurnOffAllDeviceCameras => {
            *menu = None;
            vec![UserAction::Camera(CameraAction::TurnOffAllDevices)]
        }
        // The shell writes the clipboard (`app.rs`); here the menu closes.
        Message::CopyDeviceId(_) => {
            *menu = None;
            Vec::new()
        }
        Message::CopyUserId => {
            *menu = None;
            vec![UserAction::CopyId(flaxative_core::IdKind::User, user_id)]
        }
        Message::DebugUser => {
            *menu = None;
            vec![UserAction::OpenRecordDebug(
                flaxative_core::record_debug::RecordDebug {
                    kind: flaxative_core::record_debug::RecordKind::User,
                    id: user_id,
                },
            )]
        }
        Message::MoveTo(channel_id) => {
            *menu = None;
            let Some(guild_id) = guild_id else {
                return Vec::new();
            };
            move_requests(app, guild_id, user_id, connection_id, channel_id)
        }
    }
}

/// What "Move to…" `channel_id` asks for: the move of `connection_id`, or with `None` (the
/// row of a user on several devices) of every one of the user's connections in the guild.
fn move_requests(
    app: &App,
    guild_id: Snowflake,
    user_id: Snowflake,
    connection_id: Option<String>,
    channel_id: Snowflake,
) -> Vec<UserAction> {
    let connections: Vec<Option<String>> = match connection_id {
        Some(connection) => vec![Some(connection)],
        None => app
            .voice
            .states
            .of_user(user_id)
            .filter(|state| state.guild_id == Some(guild_id))
            .map(|state| Some(state.connection_id.clone()))
            .collect(),
    };
    connections
        .into_iter()
        .map(|connection_id| UserAction::MoveUser {
            guild_id,
            user_id,
            connection_id,
            channel_id,
        })
        .collect()
}

/// Whether the viewer may drag the sidebar row of `user_id` in the voice channel `from`
/// onto another voice channel (#1555; `VoiceParticipantItem.tsx` `canDragParticipant`):
/// they hold MOVE_MEMBERS there, as "Move to…" asks. Their own row too: the original joins
/// the channel it is dropped on.
#[must_use]
pub fn can_drag(app: &App, from: Snowflake) -> bool {
    let Some(me) = app.session.user().map(|user| user.id) else {
        return false;
    };
    app.channels.by_id.get(&from).is_some_and(|channel| {
        channel.guild_id.is_some()
            && app
                .guilds
                .permissions_in(me, channel)
                .contains(Permissions::MOVE_MEMBERS)
    })
}

/// Whether the row of `user_id` dragged from the voice channel `from` can be dropped on the
/// channel `to`: one of the channels "Move to…" lists (a voice channel of the guild other
/// than `from`, that the viewer may move members into and `user_id` may connect to;
/// `ChannelItem.tsx:346-370`).
#[must_use]
pub fn can_drop_on(app: &App, user_id: Snowflake, from: Snowflake, to: Snowflake) -> bool {
    let Some(me) = app.session.user().map(|user| user.id) else {
        return false;
    };
    let Some(guild_id) = app.channels.by_id.get(&from).and_then(|c| c.guild_id) else {
        return false;
    };
    can_drag(app, from)
        && move_targets(app, me, user_id, guild_id, Some(from))
            .iter()
            .any(|(id, _)| *id == to)
}

/// What a drop of the row of `user_id` from the voice channel `from` on the channel `to`
/// asks for (`ChannelItem.tsx:346-370`): "Move to…"'s requests for the row (its one device,
/// or every device of a user on several), or, for one's own row, joining `to`
/// (`MediaEngine.connectToVoiceChannel`). Nothing where [`can_drop_on`] says no.
#[must_use]
pub fn drop_actions(
    app: &App,
    user_id: Snowflake,
    from: Snowflake,
    to: Snowflake,
) -> Vec<UserAction> {
    if !can_drop_on(app, user_id, from, to) {
        return Vec::new();
    }
    let Some(guild_id) = app.channels.by_id.get(&from).and_then(|c| c.guild_id) else {
        return Vec::new();
    };
    if app.session.user().is_some_and(|me| me.id == user_id) {
        return vec![UserAction::JoinVoice {
            guild_id: Some(guild_id),
            channel_id: to,
        }];
    }
    // The row of a user on one device is that device's, as its menu.
    let mut in_channel = app
        .voice
        .states
        .of_user(user_id)
        .filter(|state| state.channel_id == Some(from));
    let connection_id = match (in_channel.next(), in_channel.next()) {
        (Some(state), None) => Some(state.connection_id.clone()),
        _ => None,
    };
    move_requests(app, guild_id, user_id, connection_id, to)
}

/// `base` with the menu of `model` open over it, where `state` says.
pub fn view<'a>(
    base: Element<'a, MainMessage>,
    model: &MenuModel,
    state: &State,
) -> Element<'a, MainMessage> {
    let message = MainMessage::ParticipantMenu;
    let mut items: Vec<Item<'a, MainMessage>> = Vec::new();
    for (index, group) in model.groups.iter().enumerate() {
        if index > 0 {
            items.push(Item::Separator);
        }
        items.extend(group.iter().map(|entry| item(entry, model.move_label)));
    }
    context_menu::view(
        base,
        Menu {
            items,
            anchor: state.position,
            open_submenu: state.submenu,
            on_submenu: Box::new(move |index| message(Message::Submenu(index))),
            on_close: message(Message::Close),
        },
    )
}

/// The menu row of `entry`; `move_label` is what the "Move to…" row says.
fn item<'a>(entry: &Entry, move_label: &'static str) -> Item<'a, MainMessage> {
    let message = MainMessage::ParticipantMenu;
    match entry {
        Entry::Mention => Item::Action {
            label: t(MENTION).to_owned(),
            on_press: message(Message::Mention),
            danger: false,
            hint: None,
            disabled: false,
            // Without its icon, as the menu's other rows (the original gives every row one).
            icon: None,
        },
        Entry::Message { blocked } => Item::Action {
            label: if *blocked {
                t(OPEN_DM)
            } else {
                tc("message-action", MESSAGE)
            }
            .to_owned(),
            on_press: message(Message::MessageUser),
            danger: false,
            hint: None,
            disabled: false,
            icon: None,
        },
        Entry::UserVolume(percent) => Item::Custom {
            content: slider_row(USER_VOLUME, *percent, MAX_VOLUME, |percent| {
                MainMessage::ParticipantMenu(Message::SetVolume(percent))
            }),
            height: SLIDER_ROW_HEIGHT,
        },
        Entry::MutePlayback(muted) => Item::Toggle {
            label: tc("playback-control-action", MUTE).to_owned(),
            checked: *muted,
            on_toggle: message(Message::MutePlayback(!muted)),
        },
        Entry::MuteSoundboard(muted) => Item::Toggle {
            label: t(MUTE_SOUNDBOARD).to_owned(),
            checked: *muted,
            on_toggle: message(Message::MuteSoundboard(!muted)),
        },
        Entry::Submenu { label, entries } => Item::Submenu {
            label: t(label).to_owned(),
            on_press: None,
            items: entries
                .iter()
                .map(|entry| item(entry, move_label))
                .collect(),
        },
        Entry::MuteEntrance(muted) => Item::Toggle {
            label: t(MUTE_ENTRANCE_SOUND).to_owned(),
            checked: *muted,
            on_toggle: message(Message::MuteEntrance(!muted)),
        },
        Entry::EntranceVolume(percent) => Item::Custom {
            content: slider_row(
                ENTRANCE_SOUND_VOLUME,
                *percent,
                MAX_ENTRANCE_VOLUME,
                |percent| MainMessage::ParticipantMenu(Message::SetEntranceVolume(percent)),
            ),
            height: SLIDER_ROW_HEIGHT,
        },
        Entry::Mute(muted) => Item::Toggle {
            label: tc("voice-control-action", MUTE_MICROPHONE).to_owned(),
            checked: *muted,
            on_toggle: message(Message::ToggleSelfMute),
        },
        Entry::Deafen(deafened) => Item::Toggle {
            label: t(DEAFEN).to_owned(),
            checked: *deafened,
            on_toggle: message(Message::ToggleSelfDeaf),
        },
        Entry::VoiceSettings => Item::Action {
            label: t(VOICE_SETTINGS).to_owned(),
            on_press: message(Message::OpenVoiceSettings),
            danger: false,
            hint: None,
            disabled: false,
            icon: None,
        },
        Entry::MoveTo(channels) => Item::Submenu {
            label: t(move_label).to_owned(),
            on_press: None,
            items: channels
                .iter()
                .map(|(id, name)| Item::Action {
                    label: name.clone(),
                    on_press: message(Message::MoveTo(*id)),
                    danger: false,
                    hint: None,
                    disabled: false,
                    icon: None,
                })
                .collect(),
        },
        Entry::CommunityMute(muted) => Item::Toggle {
            label: t(COMMUNITY_MUTE).to_owned(),
            checked: *muted,
            on_toggle: message(Message::CommunityMute(!muted)),
        },
        Entry::CommunityDeafen(deafened) => Item::Toggle {
            label: t(COMMUNITY_DEAFEN).to_owned(),
            checked: *deafened,
            on_toggle: message(Message::CommunityDeafen(!deafened)),
        },
        Entry::Disconnect => Item::Action {
            label: t(DISCONNECT_DEVICE).to_owned(),
            on_press: message(Message::Disconnect),
            danger: true,
            hint: None,
            disabled: false,
            icon: None,
        },
        Entry::Stream(entry) => {
            stream_menu::item(entry, move |stream| message(Message::Stream(stream)))
        }
        Entry::Admin(row) => Item::Action {
            label: row.label().to_owned(),
            on_press: message(Message::Admin(*row)),
            danger: row.danger(),
            hint: None,
            disabled: false,
            icon: None,
        },
        Entry::User(row) => Item::Action {
            label: row.label().to_owned(),
            on_press: message(Message::User(*row)),
            danger: row.danger(),
            hint: None,
            disabled: false,
            icon: None,
        },
        Entry::Focus(row) => action(
            row.label(),
            message(if *row == FocusRow::Unfocus {
                Message::Unfocus
            } else {
                Message::Focus
            }),
        ),
        Entry::PreviewCamera => action(t(PREVIEW_CAMERA), message(Message::PreviewCamera)),
        Entry::DisableVideoLocally(disabled) => Item::Toggle {
            label: t(DISABLE_VIDEO_LOCALLY).to_owned(),
            checked: *disabled,
            on_toggle: message(Message::DisableVideoLocally(!disabled)),
        },
        Entry::ShowNonVideo(on) => Item::Toggle {
            label: t(SHOW_NON_VIDEO).to_owned(),
            checked: *on,
            on_toggle: message(Message::ShowNonVideo(!on)),
        },
        Entry::TurnOffDeviceCamera => action(
            t(TURN_OFF_DEVICE_CAMERA),
            message(Message::TurnOffDeviceCamera),
        ),
        Entry::TurnOffAllDeviceCameras => action(
            t(TURN_OFF_ALL_DEVICE_CAMERAS),
            message(Message::TurnOffAllDeviceCameras),
        ),
        Entry::CopyDeviceId(connection) => action(
            t(COPY_DEVICE_ID),
            message(Message::CopyDeviceId(connection.clone())),
        ),
        Entry::CopyUserId => action(t(COPY_USER_ID), message(Message::CopyUserId)),
        Entry::DebugUser => action(
            t(flaxative_core::record_debug::DEBUG_USER),
            message(Message::DebugUser),
        ),
    }
}

/// A plain row, without icon, as the menu's other rows.
fn action<'a>(label: &str, on_press: MainMessage) -> Item<'a, MainMessage> {
    Item::Action {
        label: label.to_owned(),
        on_press,
        danger: false,
        hint: None,
        disabled: false,
        icon: None,
    }
}

/// `MenuItemSlider`: `label` and the percentage over a slider from 0 to `max` percent
/// (with the 100 % detent of [`slider`]).
pub(crate) fn slider_row<'a, M: Clone + 'a>(
    label: &'static str,
    percent: u8,
    max: u8,
    on_change: impl Fn(u8) -> M + 'a,
) -> Element<'a, M> {
    let header = row![
        text(t(label))
            .size(SLIDER_LABEL_SIZE)
            .line_height(Pixels(SLIDER_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .width(Fill),
        text(format!("{percent}%"))
            .size(SLIDER_VALUE_SIZE)
            .line_height(Pixels(SLIDER_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary_muted),
            }),
    ];
    iced::widget::container(
        column![header, slider::percent(percent, max, on_change)].spacing(SLIDER_GAP),
    )
    .padding(SLIDER_PADDING)
    .style(|theme: &Theme| iced::widget::container::Style {
        text_color: Some(theme.colors().text_primary),
        ..iced::widget::container::Style::default()
    })
    .into()
}

/// The alert of a refused moderation action (`VoiceMemberModerationFailedModal.tsx:13-62`,
/// a `GenericErrorModal`): "You can't do that", "They left the call", "Member not found", or
/// the row's label with the generic text.
#[must_use]
pub fn failure_alert(failure: &ModerationFailureModal) -> ErrorModal {
    ErrorModal {
        title: failure.title.to_owned(),
        description: failure.body.to_owned(),
    }
}

/// The moderation failure alert the store asks for, until
/// `UserAction::DismissModerationFailure`.
#[must_use]
pub fn failure_model(app: &App) -> Option<ErrorModal> {
    moderation_failure(app).as_ref().map(failure_alert)
}

/// `base` with the moderation failure alert over it, when there is one.
pub fn failure_over<'a>(base: Element<'a, MainMessage>, app: &App) -> Element<'a, MainMessage> {
    match failure_model(app) {
        Some(alert) => voice_refusal::over(
            base,
            &alert,
            MainMessage::ParticipantMenu(Message::DismissFailure),
        ),
        None => crate::widgets::covered::alone(base),
    }
}

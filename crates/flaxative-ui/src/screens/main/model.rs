//! [`MainModel`]: everything the main screen shows, computed from the store.
//!
//! iced exposes no way to inspect an element tree, so this is the testable half of the
//! screen: [`model`] reads `&App` through the selectors of `flaxative-core`, and the views in
//! the sibling modules only draw what it returns.

use flaxative_core::selectors::DmRowModel;
use flaxative_core::selectors::cosmetics::RowCosmetics;
use flaxative_core::selectors::members::{
    MemberGroupKind, RowLines, display_name, member_list, status_of,
};
use flaxative_core::selectors::sidebar::{ChannelIcon, RowClick, row_click, row_icon};
use flaxative_core::selectors::{VoiceBadge, channel_tree, dm_list, guild_order, rail_dms};
use flaxative_core::settings::accessibility::{
    RowClick as VoiceClick, VoiceRowOutcome, voice_row_click,
};
use flaxative_core::{
    App, Auth, Avatar, MediaImage, MuteTarget, mention_count, notif_settings, unread,
};
use fluxer_proto::prefs::AccessibilityValues;
use fluxer_proto::{Channel, ChannelType, Snowflake, UserStatus};

use super::media::user_avatar;

/// Shown in place of an acronym for a guild whose name has no letters or is not known
/// (`GUILD_ACRONYM_FALLBACK` in `fork:fluxer_app/src/features/guild/utils/GuildAcronymUtils.ts`).
pub const ACRONYM_FALLBACK: &str = "?";
/// The longest acronym drawn in a guild icon.
pub const ACRONYM_MAX_CHARS: usize = 4;
/// The sidebar's title while the DM list is open.
pub const DM_LIST_TITLE: &str = "Direct Messages";
/// `getGroupDMAccentColor`'s colours (`fork:fluxer_app/src/features/channel/utils/GroupDMColorUtils.ts:3`).
const GROUP_DM_COLORS: [u32; 8] = [
    0x0025_63eb,
    0x007c_3aed,
    0x00c0_26d3,
    0x00e1_1d48,
    0x00ea_580c,
    0x0005_9669,
    0x000d_9488,
    0x000e_7490,
];

/// What the main screen shows.
#[derive(Clone, Debug, PartialEq)]
pub struct MainModel {
    /// The button above the guilds that opens the DM list.
    pub home: HomeItem,
    /// The DMs and group DMs with unread messages, between the DM button and the guilds
    /// (`rail_dms`, #783).
    pub rail_dms: Vec<DmRowModel>,
    /// The guild rail, in display order.
    pub guilds: Vec<GuildRailItem>,
    pub sidebar: SidebarModel,
    /// The logged-in user, at the bottom of the sidebar.
    pub user: UserAreaModel,
    pub header: HeaderModel,
    /// The member list of the selected guild, or of the selected group DM; `None` when it
    /// is toggled off or there is none.
    pub members: Option<Vec<MemberGroupModel>>,
    /// The call panel of a call on another account of the client (multi-instance spec §8,
    /// plan Task 30: [`voice_panel::elsewhere`](super::voice_panel::elsewhere)), drawn
    /// where the store's own panel goes when it has none. [`model`] leaves it `None`: one
    /// store knows no other account; the client's view sets it.
    pub call_elsewhere: Option<super::voice_panel::VoicePanelModel>,
}

/// The DM button of the guild rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeItem {
    /// The DM list is open (no guild is selected).
    pub selected: bool,
    /// A DM has a message newer than its read marker.
    pub unread: bool,
    /// Unread mentions over all DMs.
    pub mentions: u32,
}

/// One guild of the rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildRailItem {
    pub id: Snowflake,
    /// Empty for a guild known only as an unavailable stub.
    pub name: String,
    /// The icon image (still and, for an `a_` hash, animated), when the guild has one.
    pub icon: Option<MediaImage>,
    /// Drawn when there is no icon, and while it loads.
    pub acronym: String,
    pub selected: bool,
    /// A channel the user may view has a message newer than its read marker.
    pub unread: bool,
    /// Unread mentions over the channels the user may view.
    pub mentions: u32,
    /// The server cannot load the guild right now.
    pub unavailable: bool,
    /// The rail's voice badge on the guild's icon (`VoiceBadge.tsx`,
    /// [`guild_voice_badge`](flaxative_core::selectors::guild_voice_badge)): the screen share
    /// icon when somebody in one of its voice channels shares their screen, else the camera
    /// when somebody has a camera on (Camera spec §10.3), else the speaker when somebody is
    /// in voice (#1579); `None` while nobody is.
    pub voice: Option<VoiceBadge>,
    /// The guild is muted: its tooltip's line under the name, "Muted" or "Muted until
    /// {datetime}" (`GuildListItemTooltip.tsx:216-229`, Daily use 30). The icon is not
    /// dimmed.
    pub muted: Option<String>,
}

/// The channel sidebar: a guild's channel tree, or the DM list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarModel {
    /// The guild's name, or [`DM_LIST_TITLE`].
    pub title: String,
    /// Width in logical pixels (`UiState::sidebar_width`).
    pub width: u16,
    /// The selected guild's banner, shown at the top of the sidebar.
    pub banner: Option<MediaImage>,
    /// How the banner is laid out (#208).
    pub banner_layout: BannerLayout,
    pub sections: Vec<SidebarSectionModel>,
    /// The DM list's rows while no guild is selected (the sections are then empty).
    pub dms: Option<Vec<DmRowModel>>,
    /// The personal notes entry above them, when the server sent the notes channel.
    pub notes: Option<super::dms::notes::NotesEntry>,
}

/// How the sidebar lays out the guild banner (`useGuildBannerPresentation.ts`,
/// `GuildDetachedBanner.tsx`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BannerLayout {
    /// Width over height: the banner's own (`banner_width` / `banner_height`) clamped to
    /// the wide-asset range (16:9 to 32:9, `clampWideAssetAspectRatio`), else 16:9; `None`
    /// for a detached banner without a known size.
    pub aspect: Option<f32>,
    /// `DETACHED_BANNER`: a block at the top of the channel list instead of under the
    /// header; it does not collapse.
    pub detached: bool,
    /// The banner's height in pixels, when known (a detached banner without an aspect is
    /// this high, 240 when unknown).
    pub height: Option<u32>,
}

impl Default for BannerLayout {
    fn default() -> Self {
        Self {
            aspect: Some(BANNER_DEFAULT_ASPECT),
            detached: false,
            height: None,
        }
    }
}

// The aspect is a finite ratio of two sizes (or the default), never NaN.
impl Eq for BannerLayout {}

/// `GUILD_BANNER_DEFAULT_ASPECT_RATIO` / `WIDE_ASSET_ASPECT_RATIO`.
pub const BANNER_DEFAULT_ASPECT: f32 = 16.0 / 9.0;

impl BannerLayout {
    /// The layout of `guild`'s banner.
    #[must_use]
    pub fn of(guild: &fluxer_proto::Guild) -> Self {
        #[expect(clippy::cast_precision_loss, reason = "picture sizes")]
        let own = match (guild.banner_width, guild.banner_height) {
            (Some(width), Some(height)) if width > 0 && height > 0 => Some(
                (width as f32 / height as f32)
                    .clamp(BANNER_DEFAULT_ASPECT, BANNER_DEFAULT_ASPECT / 0.5),
            ),
            _ => None,
        };
        let detached = guild.features.iter().any(|f| f == "DETACHED_BANNER");
        Self {
            aspect: if detached {
                own
            } else {
                Some(own.unwrap_or(BANNER_DEFAULT_ASPECT))
            },
            detached,
            height: guild.banner_height,
        }
    }
}

/// The logged-in user, as the bottom of the sidebar shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserAreaModel {
    /// Display name or username; empty while logged out.
    pub name: String,
    pub status: UserStatus,
    pub avatar: Avatar,
    /// The community tag the user wears (#1530), as the selected community shows it.
    pub tag: Option<flaxative_core::guild_tags::TagChip>,
}

/// A category and its channels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarSectionModel {
    /// The category's name; `None` for channels outside a category and for the DM list.
    pub category: Option<String>,
    /// The category's id, by which the sidebar remembers that it is collapsed; `None`
    /// where [`category`](Self::category) is.
    pub category_id: Option<Snowflake>,
    /// The category is muted by its own override: its header is drawn dimmed (Daily use 30).
    pub category_muted: bool,
    pub channels: Vec<ChannelItem>,
}

/// One row of the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelItem {
    pub id: Snowflake,
    pub guild_id: Option<Snowflake>,
    pub name: String,
    /// The store's icon for the channel (spec §18.2 table).
    pub icon: ChannelIcon,
    /// What a click does.
    pub click: RowClick,
    pub selected: bool,
    pub unread: bool,
    pub mentions: u32,
    /// The channel is muted by its own override (`isChannelDirectlyMuted`): the row is drawn
    /// at half opacity (`ChannelItem.module.css` `.channelItemMutedState`, Daily use 30).
    pub muted: bool,
    /// A voice channel's row: what a click and a double click do, as "Require double-click
    /// to join voice channels" and "Confirm before joining voice channels" say (Settings
    /// plan Task 20, `settings::accessibility::voice_row_click`). `None` for other rows.
    pub voice_clicks: Option<VoiceClicks>,
}

/// What a click and a double click on a voice channel's row do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceClicks {
    pub single: VoiceRowOutcome,
    pub double: VoiceRowOutcome,
}

impl VoiceClicks {
    /// The clicks of a voice channel the user may join (`joinable`: may connect and is not
    /// in it), under the account's accessibility values.
    #[must_use]
    pub fn of(values: &AccessibilityValues, joinable: bool) -> Self {
        let outcome = |click| voice_row_click(values, click, !joinable, joinable);
        Self {
            single: outcome(VoiceClick::Single),
            double: outcome(VoiceClick::Double),
        }
    }
}

/// `getGroupDMAccentColor(channelId)`: the Java-style string hash of the id, modulo 8.
#[must_use]
pub fn group_dm_color(channel_id: Snowflake) -> u32 {
    let hash = channel_id.0.to_string().bytes().fold(0i32, |hash, b| {
        hash.wrapping_shl(5)
            .wrapping_sub(hash)
            .wrapping_add(i32::from(b))
    });
    GROUP_DM_COLORS[usize::try_from(hash.unsigned_abs() % 8).unwrap_or(0)]
}

impl ChannelItem {
    /// What a click on the row asks for (`row_click`): select it, join the voice channel,
    /// open the link channel's URL through the external-link check, or fold the category.
    #[must_use]
    pub fn on_press(&self) -> super::Message {
        if let Some(clicks) = self.voice_clicks {
            return self.voice_message(clicks.single);
        }
        match &self.click {
            RowClick::JoinVoice => super::Message::JoinVoice {
                guild_id: self.guild_id,
                channel_id: self.id,
            },
            RowClick::OpenLink(url) => super::Message::OpenExternal(url.clone()),
            RowClick::ToggleCategory => super::Message::ToggleCategory(self.id),
            RowClick::Select => super::Message::SelectChannel(self.id),
        }
    }

    /// What a double click asks for, when it joins where a single click does not: "Require
    /// double-click to join voice channels" is on.
    #[must_use]
    pub fn on_double_press(&self) -> Option<super::Message> {
        let clicks = self.voice_clicks?;
        (clicks.double == VoiceRowOutcome::Join && clicks.single != VoiceRowOutcome::Join)
            .then(|| self.voice_message(clicks.double))
    }

    fn voice_message(&self, outcome: VoiceRowOutcome) -> super::Message {
        let (guild_id, channel_id) = (self.guild_id, self.id);
        match outcome {
            VoiceRowOutcome::Join => super::Message::JoinVoice {
                guild_id,
                channel_id,
            },
            VoiceRowOutcome::Confirm => super::Message::AskJoinVoice {
                guild_id,
                channel_id,
            },
            VoiceRowOutcome::Open | VoiceRowOutcome::Nothing => {
                super::Message::SelectChannel(channel_id)
            }
        }
    }
}

/// The bar above the message view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeaderModel {
    /// The selected channel's name; `None` when no channel is open.
    pub channel_name: Option<String>,
    /// The selected channel's topic, when it has one.
    pub topic: Option<String>,
    /// The open channel's icon; `None` when no channel is open.
    pub icon: Option<ChannelIcon>,
    /// Messages of the open voice channel's chat newer than the read marker, for the chat
    /// button while the chat is hidden (`voiceTextUnreadCount`, `GuildChannelView.tsx:225`).
    pub chat_unread: u32,
    /// A guild or a group DM is selected, so there is a member list to toggle.
    pub has_members: bool,
    /// The member list is toggled on (`UiState::member_list_open`).
    pub members_open: bool,
}

/// One section of the member list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberGroupModel {
    /// The hoisted role's name, "Online" or "Offline".
    pub label: String,
    /// The number in the header: the group's members, also those not loaded.
    pub count: u64,
    pub members: Vec<MemberModel>,
    /// The hoisted role's icon, before the label (`MemberListGroupHeader.tsx`, 16 px, #210).
    pub icon: Option<flaxative_core::selectors::members::RoleIconModel>,
}

/// One row of the member list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberModel {
    pub user_id: Snowflake,
    /// Nickname, display name or username, in that order.
    pub name: String,
    pub status: UserStatus,
    /// The member owns the guild.
    pub owner: bool,
    /// The member's avatar for the guild, else the user's.
    pub avatar: Avatar,
    /// The custom status line under the name; `None` without one. In a community's list it
    /// is the one the row's own list entry carried (#1537), so it never contradicts the row's
    /// section.
    pub custom_status: Option<flaxative_core::presence::CustomStatusView>,
    /// The game they play (#1413), at the store's clock: one more line in the row
    /// ([`member_list::row_height`](super::member_list::row_height)) and a card in the
    /// Activity section (game icons spec §7.8).
    pub game: Option<super::member_list::GameBlock>,
    /// The member's banner and name font (Member cosmetics plan, Task 26; spec §5.9):
    /// `None` when they wear nothing usable, while "Show member name styles" is off, and on a
    /// server without member cosmetics (`selectors::cosmetics::row_cosmetics`). A group DM's
    /// rows have none.
    pub cosmetics: Option<RowCosmetics>,
}

impl MemberModel {
    /// The row lines of `user_id` in `app` from the account-wide store
    /// ([`MemberModel::custom_status`] and [`MemberModel::game`]): a group DM's list, which
    /// has no list of the server's.
    #[must_use]
    pub fn lines(
        app: &App,
        user_id: Snowflake,
    ) -> (
        Option<flaxative_core::presence::CustomStatusView>,
        Option<super::member_list::GameBlock>,
    ) {
        let custom = super::status_popout::line(app, user_id);
        let game = super::member_list::game_block(app, user_id, app.notif_settings.now());
        (custom, game)
    }

    /// The row lines of a community list's row (#1537): `lines` as the row's own presence
    /// carried them, for a row showing `status`. The user's own row shows the own broadcast
    /// (`status_popout::activity`) while it is not offline.
    #[must_use]
    pub fn listed_lines(
        app: &App,
        user_id: Snowflake,
        status: &UserStatus,
        lines: &RowLines,
    ) -> (
        Option<flaxative_core::presence::CustomStatusView>,
        Option<super::member_list::GameBlock>,
    ) {
        let now = app.notif_settings.now();
        let own = app.session.user().is_some_and(|me| me.id == user_id);
        let offline = matches!(status, UserStatus::Offline | UserStatus::Invisible);
        let game = if own {
            (!offline)
                .then(|| super::status_popout::activity(app, user_id))
                .flatten()
        } else {
            lines.activity.clone()
        };
        (
            lines.custom_status.clone(),
            game.map(|game| super::member_list::block_of(app, game, now)),
        )
    }
}

/// What the main screen shows for `app`. A logged-out store gives an empty screen.
#[must_use]
pub fn model(app: &App) -> MainModel {
    let selected_guild = app
        .ui
        .selected_guild
        .filter(|id| app.guilds.by_id.contains_key(id));
    let selected_channel = app
        .ui
        .selected_channel
        .and_then(|id| app.channels.by_id.get(&id));

    let (home, rail_dms, guilds) = rail_parts(app);

    let sections = match selected_guild {
        Some(guild) => channel_tree(app, guild)
            .into_iter()
            .map(|section| SidebarSectionModel {
                category_id: section.category.as_ref().map(|category| category.id),
                category_muted: section.category_muted,
                channels: section
                    .channels
                    .iter()
                    .map(|channel| channel_item(app, channel, section.muted.contains(&channel.id)))
                    .collect(),
                category: section
                    .category
                    .map(|category| category.name.unwrap_or_default()),
            })
            .collect(),
        None => Vec::new(),
    };
    let dm_rows = selected_guild.is_none().then(|| super::dms::rows(app));
    let title = selected_guild
        .and_then(|id| app.guilds.by_id.get(&id))
        .map_or_else(|| DM_LIST_TITLE.to_owned(), |r| r.guild.name.clone());
    let banner = selected_guild
        .and_then(|id| app.guilds.by_id.get(&id))
        .and_then(|record| {
            let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
                return None;
            };
            flaxative_core::guild_banner(endpoints, record.guild.id, record.guild.banner.as_deref())
        });

    let group_dm = selected_channel
        .filter(|channel| channel.guild_id.is_none() && channel.r#type == ChannelType::GroupDm)
        .map(|channel| channel.id);
    let header = HeaderModel {
        channel_name: selected_channel.map(|channel| channel_name(app, channel)),
        topic: selected_channel
            .and_then(|channel| channel.topic.clone())
            .filter(|topic| !topic.trim().is_empty()),
        icon: selected_channel.map(|channel| row_icon(app, channel)),
        chat_unread: selected_channel
            .filter(|channel| channel.r#type == ChannelType::GuildVoice)
            .map_or(0, |channel| chat_unread(app, channel.id)),
        // A forum or media channel has no members toggle (`showMembersToggle={false}`).
        has_members: (selected_guild.is_some() || group_dm.is_some())
            && !selected_channel.is_some_and(|channel| super::forum::is_forum(app, channel.id)),
        members_open: app.ui.member_list_open,
    };

    let members = member_groups_of(app, selected_guild, group_dm);

    let user = app.session.user().map_or(
        UserAreaModel {
            name: String::new(),
            status: UserStatus::Offline,
            avatar: Avatar::Default(0),
            tag: None,
        },
        |me| UserAreaModel {
            name: display_name(app, me.id, None),
            status: status_of(app, me.id),
            avatar: user_avatar(app, me.id, None),
            tag: flaxative_core::guild_tags::tag_chip(app, me.id, None, selected_guild),
        },
    );

    MainModel {
        home,
        rail_dms,
        guilds,
        user,
        sidebar: SidebarModel {
            title,
            width: app.machine.ui.sidebar_width,
            banner,
            banner_layout: selected_guild
                .and_then(|id| app.guilds.by_id.get(&id))
                .map(|record| BannerLayout::of(&record.guild))
                .unwrap_or_default(),
            sections,
            dms: dm_rows,
            notes: selected_guild
                .is_none()
                .then(|| super::dms::notes::entry(app))
                .flatten(),
        },
        header,
        members,
        call_elsewhere: None,
    }
}

/// The guild rail of `app`: the DM button, the DMs with unread messages under it, the guilds
/// in display order. [`model`] and `RailModel::solo` both take it from here.
pub(crate) fn rail_parts(app: &App) -> (HomeItem, Vec<DmRowModel>, Vec<GuildRailItem>) {
    let selected_guild = app
        .ui
        .selected_guild
        .filter(|id| app.guilds.by_id.contains_key(id));
    let dms = dm_list(app);
    let home = HomeItem {
        selected: selected_guild.is_none(),
        unread: dms.iter().any(|channel| unread(app, channel.id)),
        mentions: dms.iter().fold(0, |sum, channel| {
            sum.saturating_add(mention_count(app, channel.id))
        }),
    };
    let guilds = guild_order(app)
        .into_iter()
        .filter_map(|id| guild_item(app, id, selected_guild == Some(id)))
        .collect();
    (home, rail_dms(app), guilds)
}

/// Loaded messages of `channel` newer than the user's read marker, written by others.
fn chat_unread(app: &App, channel: Snowflake) -> u32 {
    let last_read = app
        .read_state
        .by_channel
        .get(&channel)
        .and_then(|state| state.last_message_id);
    let me = app.session.user().map(|user| user.id);
    app.messages.by_channel.get(&channel).map_or(0, |messages| {
        let count = messages
            .items
            .iter()
            .filter(|(id, record)| Some(**id) > last_read && Some(record.message.author.id) != me)
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    })
}

fn guild_item(app: &App, id: Snowflake, selected: bool) -> Option<GuildRailItem> {
    let record = app.guilds.by_id.get(&id)?;
    let channels: Vec<Snowflake> = channel_tree(app, id)
        .into_iter()
        .flat_map(|section| section.channels)
        .map(|channel| channel.id)
        .collect();
    Some(GuildRailItem {
        id,
        name: record.guild.name.clone(),
        icon: match &app.session.auth {
            Auth::LoggedIn { endpoints, .. } => {
                flaxative_core::guild_icon(endpoints, id, record.guild.icon.as_deref())
            }
            _ => None,
        },
        acronym: acronym(&record.guild.name),
        selected,
        unread: channels.iter().any(|channel| unread(app, *channel)),
        mentions: channels.iter().fold(0, |sum, channel| {
            sum.saturating_add(mention_count(app, *channel))
        }),
        unavailable: record.unavailable,
        voice: flaxative_core::selectors::guild_voice_badge(app, id),
        muted: notif_settings::muted_until(app, MuteTarget::Guild(id))
            .map(|state| notif_settings::muted_text(app, state)),
    })
}

fn channel_item(app: &App, channel: &Channel, muted: bool) -> ChannelItem {
    ChannelItem {
        id: channel.id,
        name: channel_name(app, channel),
        guild_id: channel.guild_id,
        icon: row_icon(app, channel),
        click: row_click(app, channel),
        selected: app.ui.selected_channel == Some(channel.id),
        unread: unread(app, channel.id),
        mentions: mention_count(app, channel.id),
        muted,
        voice_clicks: (channel.r#type == ChannelType::GuildVoice).then(|| {
            VoiceClicks::of(
                &flaxative_core::selectors::settings_pages::accessibility(app),
                row_click(app, channel) == RowClick::JoinVoice,
            )
        }),
    }
}

/// A channel's own name; a community channel without one is named after its type ("Text",
/// "Voice", …, `ChannelUtils.getName`, #479), a DM without one after the other users in it.
pub(crate) fn channel_name(app: &App, channel: &Channel) -> String {
    if channel.r#type == ChannelType::DmPersonalNotes {
        return super::dms::notes::PERSONAL_NOTES.to_owned();
    }
    if let Some(name) = channel.name.as_deref().filter(|name| !name.is_empty()) {
        return name.to_owned();
    }
    if channel.guild_id.is_some() {
        return flaxative_core::channels::type_label(channel).to_owned();
    }
    let me = app.session.user().map(|user| user.id);
    let names: Vec<String> = channel
        .recipients
        .iter()
        .filter(|user| Some(user.id) != me)
        .map(|user| display_name(app, user.id, None))
        .collect();
    if names.is_empty() {
        // A DM with nobody else in it: the user's own notes.
        return me.map_or_else(String::new, |me| display_name(app, me, None));
    }
    names.join(", ")
}

/// The member list's groups while it is open: the selected guild's, or the selected group
/// DM's; `None` while it is closed or there is none.
fn member_groups_of(
    app: &App,
    guild: Option<Snowflake>,
    group_dm: Option<Snowflake>,
) -> Option<Vec<MemberGroupModel>> {
    if !app.ui.member_list_open {
        return None;
    }
    match (guild, group_dm) {
        (Some(guild), _) => Some(member_groups(app, guild)),
        (None, Some(group)) => Some(super::dms::member_groups(app, group)),
        (None, None) => None,
    }
}

/// Whether `user_id` has a row in the member list the screen shows, without building the
/// list's model (`member_list::clock_shown`, #1415): `None` while the list is closed or there
/// is none. The same rows as [`member_groups`] (`members::member_list`: the loaded sections of
/// the subscribed list, else every member) and `dms::member_groups` (the user and the
/// recipients).
pub(crate) fn shown_list_has(app: &App, user_id: Snowflake) -> Option<bool> {
    if !app.ui.member_list_open {
        return None;
    }
    let me = app.session.user().map(|me| me.id);
    if let Some(guild) = app
        .ui
        .selected_guild
        .filter(|id| app.guilds.by_id.contains_key(id))
    {
        let record = app.guilds.by_id.get(&guild)?;
        if record.unavailable {
            return Some(false);
        }
        return Some(match app.member_lists.get(guild) {
            Some(list) => list.sections().iter().any(|section| {
                section
                    .members
                    .iter()
                    .any(|member| member.member.user.id() == user_id)
            }),
            None => record.members.contains_key(&user_id),
        });
    }
    let channel = app
        .ui
        .selected_channel
        .and_then(|id| app.channels.by_id.get(&id))
        .filter(|channel| channel.guild_id.is_none() && channel.r#type == ChannelType::GroupDm)?;
    Some(me == Some(user_id) || channel.recipients.iter().any(|user| user.id == user_id))
}

fn member_groups(app: &App, guild: Snowflake) -> Vec<MemberGroupModel> {
    let owner = app.guilds.by_id.get(&guild).map(|r| r.guild.owner_id);
    member_list(app, guild)
        .into_iter()
        .map(|group| MemberGroupModel {
            label: match (group.kind, &group.role) {
                (MemberGroupKind::Role, Some(role)) => role.name.clone(),
                (MemberGroupKind::Offline, _) => "Offline".to_owned(),
                (MemberGroupKind::Online | MemberGroupKind::Role, _) => "Online".to_owned(),
            },
            count: group.count,
            icon: group
                .role
                .as_ref()
                .filter(|_| group.kind == MemberGroupKind::Role)
                .and_then(|role| flaxative_core::selectors::members::role_icon(app, role, 2 * 16)),
            members: group
                .rows()
                .zip(&group.lines)
                .map(|((member, status, cosmetics), lines)| {
                    let (custom_status, game) =
                        MemberModel::listed_lines(app, member.user.id(), status, lines);
                    MemberModel {
                        user_id: member.user.id(),
                        name: display_name(app, member.user.id(), Some(guild)),
                        status: status.clone(),
                        owner: owner == Some(member.user.id()),
                        avatar: member_avatar(app, guild, member),
                        custom_status,
                        game,
                        cosmetics: cosmetics.cloned(),
                    }
                })
                .collect(),
        })
        .collect()
}

/// The avatar of a member-list row: the member's own avatar for the guild, else the user's.
///
/// The row's `member` is the copy the member list brought; the member cache and the user
/// store are refreshed by `GUILD_MEMBER_UPDATE` and `USER_UPDATE`, so both are preferred
/// (#1103), as `display_name` does.
fn member_avatar(app: &App, guild: Snowflake, member: &fluxer_proto::GuildMember) -> Avatar {
    let user_id = member.user.id();
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Avatar::Default(flaxative_core::media_urls::default_avatar_index(user_id));
    };
    let member = app
        .guilds
        .by_id
        .get(&guild)
        .and_then(|record| record.members.get(&user_id))
        .unwrap_or(member);
    let user = app.users.get(user_id).or_else(|| member.user.full());
    match user {
        Some(user) => flaxative_core::member_avatar(
            endpoints,
            guild,
            user,
            member.avatar.as_deref(),
            flaxative_core::media_urls::AVATAR_SIZE_DEFAULT,
        ),
        None => Avatar::Default(flaxative_core::media_urls::default_avatar_index(user_id)),
    }
}

/// The initials drawn in the icon of a guild without an image: the first character of every
/// word of `name`, at most [`ACRONYM_MAX_CHARS`]; [`ACRONYM_FALLBACK`] when nothing is left.
///
/// The rule is `getGuildAcronym` of the web app: a word is a run of letters, digits and
/// underscores; a possessive `'s` before a space is dropped ("Bob's Burgers" is "BB");
/// punctuation between words is kept ("rust-lang" is "r-l"); spaces are not. The web app
/// does not cap the length (it shrinks the font instead); the cap is this client's.
///
/// Combining marks are not recognised (the standard library has no table for them): a name
/// written with decomposed accents keeps those marks as if they were punctuation.
#[must_use]
pub fn acronym(name: &str) -> String {
    /// Zero-width joiner and non-joiner: part of a word, never drawn on their own.
    const JOINERS: [char; 2] = ['\u{200C}', '\u{200D}'];

    let chars: Vec<char> = name.chars().collect();
    let mut acronym = String::new();
    let mut taken = 0;
    let mut in_word = false;
    let mut index = 0;
    while index < chars.len() && taken < ACRONYM_MAX_CHARS {
        let c = chars[index];
        let possessive = matches!(c, '\'' | '’')
            && chars.get(index + 1) == Some(&'s')
            && chars
                .get(index + 2)
                .is_some_and(|next| next.is_whitespace());
        if possessive {
            index += 2;
            continue;
        }
        index += 1;
        if c.is_alphanumeric() || c == '_' {
            if !in_word {
                acronym.push(c);
                taken += 1;
            }
            in_word = true;
        } else if c.is_whitespace() {
            in_word = false;
        } else if !(in_word && JOINERS.contains(&c)) {
            acronym.push(c);
            taken += 1;
            in_word = false;
        }
    }
    if acronym.is_empty() {
        ACRONYM_FALLBACK.to_owned()
    } else {
        acronym
    }
}

//! The member list: the Activity section (game icons spec §7.8, Charles 2026-11-29), then one
//! group per hoisted role, then "Online" and "Offline"
//! (`fork:fluxer_app/src/features/channel/components/{ChannelMembers,MemberListItem}.module.css`).
//! A member with a custom status has it under their name (`CompactMemberCustomStatus`,
//! `.memberCustomStatus`; Daily use 32). A member playing a game has one more line under that:
//! a muted controller glyph and the game's name, cut with an ellipsis ([`row_height`]: the
//! name's line, the status's, the game's); the owner's crown stays at the row's end.
//!
//! The Activity section sits above the groups and scrolls with them (it is the list's first
//! content, not pinned): a header in the groups' style, "Activity — N", and one card per game
//! the members of the list play ([`activity_groups`], #1536: the games with the most players
//! first, then the most recently started, those without a start last, by name; each member
//! once), at most [`ACTIVITY_CAP`] until "Show all (N)" is pressed
//! (`State::activity_expanded`, per window, not persisted). A game of several players has one
//! card (`game_card`): the game's name and picture once, then a row per player, the longest
//! playing first (their avatar, name and own clock), at most [`GROUP_ROW_CAP`] until "+N more"
//! (`State::set_game_expanded`, per game and window, not persisted); each row behaves as the
//! member's row. A game of one player has the card of before: the
//! member's 16 px avatar and name, the game's name, a green controller and the running clock
//! (`0:42`, `1:47:31`; the glyph alone without a start), three tight lines, and the game's
//! picture at its right end, as tall as those lines (`widgets::game_icon`,
//! [`GameIconSize::Activity`]: the cover, else the icon enlarged,
//! else the controller glyph; the glyph tile on a server without game icons). It behaves as the
//! member's row: a click opens the profile, a right press the user menu, the pointer over it
//! highlights it (`Hovered::ActivityCard`). The section's height is part of the list's
//! ([`activity_height`], [`visible_rows`], [`visible_cards`]); only the cards near the viewport
//! ask for their pictures. The clock is computed from the start and the store's clock as the
//! card is drawn; the shell redraws once a second only while such a card is shown
//! ([`clock_shown`]).
//!
//! The list lays every row out, but asks for images only for the rows near where it is
//! scrolled (member cosmetics spec §7): the scrollable reports its viewport
//! (`Message::MemberListScrolled`, kept in the account's [`State`]), and [`visible_rows`]
//! adds up the rows' heights ([`row_height`]) to find the rows within it ± one screen. Each
//! row is a hover target of its own (`Hovered::MemberRow`, spec §5.9); its avatar plays while
//! the row is hovered. A member who wears a name font has their name drawn in it once the
//! font registry has loaded it (member cosmetics Task 29, [`name_font`]): 16 px on a 20 px
//! line, cut to one line as before.
//!
//! A member who wears a banner (member cosmetics, spec §5.9) has it behind their row
//! ([`nameplate::layer`]): under the whole row, dimmed towards the left as on Discord, with a
//! scrim behind the row's text, the same for every row (its name keeps 4.5:1 over it); the
//! avatar, its presence, the name, the crown and the game's line are drawn above it,
//! unchanged. An offline row's banner is at the row's opacity. Its still frame is drawn, at
//! the size the window decodes (`media::banner_scale`); the rows near the viewport ask for it
//! (`media::banners_wanted`). The Activity cards draw no banner and no name font.
//! While the row is hovered, an animated banner plays from its first frame
//! (`State::member_banner`, `media::member_banner_animates`, Task 27), and returns to the
//! still frame when the hover ends.

use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use std::time::Duration;

use iced::widget::{
    Column, Stack, button, container, mouse_area, responsive, row, scrollable, svg, text,
};
use iced::{Center, Fill, Font, Padding, Pixels, Size, Top, border};

use super::Message;
use super::media::{self, Hovered};
use super::menus;
use super::model::{MemberGroupModel, MemberModel};
use super::status_popout;
use crate::Element;
use crate::cosmetic_fonts::LoadedFonts;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::game_icon::{self, GameIconSize, GameIconSlot};
use crate::widgets::inline_flow::measure_text;
use crate::widgets::keyed_hover::keyed_hover;
use crate::widgets::tag_chip::{self, ChipSize};
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::{avatar, flag_banner, nameplate, popout};
use flaxative_core::App;
use flaxative_core::games::groups::{self as play_groups, PlayKey};
use flaxative_core::games::rules;
use flaxative_core::menus::UserMenuContext;
use flaxative_core::presence::ActivityView;
use fluxer_proto::{Snowflake, Timestamp, UserStatus};

/// `.groupHeader { font-size: 0.875rem; line-height: 1rem; font-weight: 600 }`.
const GROUP_SIZE: f32 = 14.0;
const GROUP_LINE_HEIGHT: f32 = 16.0;
/// `.groupHeader { padding: 0.75rem 0.5rem 0.25rem }`.
const GROUP_PADDING: Padding = Padding {
    top: 12.0,
    right: 8.0,
    bottom: 4.0,
    left: 8.0,
};
/// `--member-list-item-content-height: 2rem`: also the avatar's size.
const AVATAR: f32 = 32.0;
/// `--member-list-item-padding-block: 0.25rem; --member-list-item-padding-inline: 0.5rem`.
const ROW_PADDING: Padding = Padding {
    top: 4.0,
    right: 8.0,
    bottom: 4.0,
    left: 8.0,
};
/// `--member-list-item-content-gap: 0.625rem`.
const ROW_GAP: f32 = 10.0;
/// `--member-list-row-gap: 0.125rem`.
const ROW_SPACING: f32 = 2.0;
/// `--member-list-item-name-line-height: 1.25rem`, at the body size.
const NAME_SIZE: f32 = 16.0;
const NAME_LINE_HEIGHT: f32 = 20.0;
/// `.buttonOffline { opacity: 0.3 }`.
const OFFLINE_OPACITY: f32 = 0.3;
/// `.crownIcon { height: 0.875rem; width: 0.875rem }`.
const CROWN: f32 = 14.0;
/// The controller glyph before the game's name on a member row's game line (§7.8), and the
/// room between them. The line is the custom status line's: [`status_popout::LINE_SIZE`] on
/// [`status_popout::LINE_HEIGHT`], in its muted colour.
pub const ROW_GAME_GLYPH: f32 = 12.0;
pub const ROW_GAME_GLYPH_GAP: f32 = 4.0;
/// The Activity section's header label (`"Activity — N"`).
pub const ACTIVITY_LABEL: &str = "Activity";
/// How many cards the Activity section shows until "Show all (N)" is pressed.
pub const ACTIVITY_CAP: usize = 3;
/// A card's padding (12 px at the left and right, 6 px above and below: Charles 2026-11-29),
/// corner radius and the room between two cards.
pub const CARD_PADDING_X: f32 = 12.0;
pub const CARD_PADDING_Y: f32 = 6.0;
pub const CARD_RADIUS: f32 = 8.0;
pub const CARD_GAP: f32 = 8.0;
/// The room between a card's text and its picture at the right end.
pub const CARD_TILE_GAP: f32 = 12.0;
/// The card's three lines are stacked tight, nothing between them (Charles 2026-11-29: "I
/// would prefer tighter text with the icon scaled to whatever space it has"): each line is
/// as tall as its letters need, ascenders to descenders, and no taller; an accent over a
/// capital reaches 1 or 2 px above it and is drawn there (the lines are not clipped).
///
/// The first line: the member's 16 px avatar, 6 px, their name (14 px medium), on 16 px.
pub const CARD_AVATAR: f32 = 16.0;
pub const CARD_AVATAR_GAP: f32 = 6.0;
pub const CARD_NAME_SIZE: f32 = 14.0;
pub const CARD_NAME_LINE_HEIGHT: f32 = 16.0;
/// The second line: the game's name at the row name's size, semibold, on 18 px.
pub const GAME_SIZE: f32 = NAME_SIZE;
pub const GAME_LINE_HEIGHT: f32 = 18.0;
/// The third line: the running clock, in the monospace face so that the digits do not move,
/// on 14 px.
pub const CLOCK_SIZE: f32 = 13.0;
pub const CLOCK_LINE_HEIGHT: f32 = 14.0;
/// The green controller icon before the clock, and the room between them.
pub const CLOCK_ICON: f32 = 14.0;
const CLOCK_ICON_GAP: f32 = 4.0;
/// The three lines together, 48 px: the text decides the card's height, and the picture is a
/// square of this side ([`GameIconSize::Activity`]), its top and bottom those of the lines.
pub const CARD_TEXT_HEIGHT: f32 = CARD_NAME_LINE_HEIGHT + GAME_LINE_HEIGHT + CLOCK_LINE_HEIGHT;
/// A card's height, 60 px: the three lines and the padding above and below.
pub const CARD_HEIGHT: f32 = CARD_TEXT_HEIGHT + 2.0 * CARD_PADDING_Y;
/// A game's card when several members play it (#1536, Charles 2026-12-02: "have a single card
/// that shows all the people (and their timer) as a list of name"): the game's name on the
/// first line ([`GAME_SIZE`] on [`GAME_LINE_HEIGHT`], as the single card's), the picture at the
/// right end as on the single card, and under the name one row per player, each
/// [`GROUP_ROW_HEIGHT`] tall: the 16 px avatar, 6 px, the name ([`CARD_NAME_SIZE`], centred
/// on the row), and the player's own clock at the row's right end, in the
/// monospace face so that the clocks line up, [`GROUP_CLOCK_GAP`] after the name.
pub const GROUP_ROW_HEIGHT: f32 = 18.0;
pub const GROUP_CLOCK_GAP: f32 = 8.0;
/// The rows a game's card lists until "+N more" is pressed; past that, one row "+N more"
/// (and "Show less" once expanded).
pub const GROUP_ROW_CAP: usize = 6;
/// The "+N more" / "Show less" row's text: 13 px on 16 px, in the muted colour.
const GROUP_MORE_SIZE: f32 = 13.0;
/// How many games' cards the window remembers as expanded (the oldest is forgotten first).
pub const MAX_EXPANDED_GAMES: usize = 32;
/// "Show all (N)" / "Show less": a 13 px line of 16 px in a button with 6 px above and below.
const SHOW_ALL_SIZE: f32 = 13.0;
const SHOW_ALL_LINE_HEIGHT: f32 = 16.0;
const SHOW_ALL_PADDING: Padding = Padding {
    top: 6.0,
    right: 8.0,
    bottom: 6.0,
    left: 8.0,
};
pub const SHOW_ALL_HEIGHT: f32 =
    SHOW_ALL_LINE_HEIGHT + SHOW_ALL_PADDING.top + SHOW_ALL_PADDING.bottom;
/// The list's own padding around the groups.
const LIST_PADDING: Padding = Padding {
    top: 0.0,
    right: 8.0,
    bottom: 8.0,
    left: 8.0,
};
/// A member row's width: the list's, without its padding (248 px; the scrollbar floats over
/// the rows and takes no room).
pub const ROW_WIDTH: f32 = DARK.layout.member_list_width - LIST_PADDING.left - LIST_PADDING.right;
/// Where a row's text starts, from the row's left edge: its padding, the avatar and the gap.
pub const TEXT_LEFT: f32 = ROW_PADDING.left + AVATAR + ROW_GAP;
/// A group header's height: its line and its padding.
const GROUP_HEIGHT: f32 = GROUP_PADDING.top + GROUP_LINE_HEIGHT + GROUP_PADDING.bottom;
/// The height [`MemberViewport::default`] takes for the first screen before the list has
/// told its own: a tall window's list, so that nothing shown on opening waits for a scroll.
pub const FIRST_SCREEN_HEIGHT: f32 = 1440.0;

/// Where the member list's scrollable shows its content: the offset of the viewport's top
/// from the list's top, and the viewport's height (iced's `Viewport`, cut to what
/// [`visible_rows`] needs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MemberViewport {
    pub offset_y: f32,
    pub height: f32,
}

impl Default for MemberViewport {
    /// The first screen: the top of the list, [`FIRST_SCREEN_HEIGHT`] high.
    fn default() -> Self {
        Self {
            offset_y: 0.0,
            height: FIRST_SCREEN_HEIGHT,
        }
    }
}

/// The member list's view-local state (`Local::member_list`): the viewport its scrollable
/// last reported. Window-wide, as the scrollable's own state is (review of PR #1463, finding
/// 1): it has no `Id` and keeps its place in the tree for every list, so it keeps its offset
/// across a change of channel, guild or account, and iced does not report a viewport equal to
/// the one it reported last; a fresh scrollable reports its own on its first redraw.
/// [`visible_rows`] counts an offset past the end of a shorter list from its last screen.
/// It also keeps whether the Activity section shows every card (game icons spec §7.8): per
/// window, not persisted, kept across channels as the scroll offset is.
///
/// And which games' cards list every player (#1536): per game ([`PlayKey`]), per window, not
/// persisted, at most [`MAX_EXPANDED_GAMES`] of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    scrolled: Option<MemberViewport>,
    activity_expanded: bool,
    expanded_games: Vec<PlayKey>,
}

/// What of the Activity section is expanded: every card (`all`), and the games whose cards
/// list every player (`games`). A plain `bool` is `all` with no game expanded.
#[derive(Clone, Copy, Debug, Default)]
pub struct Expansion<'a> {
    pub all: bool,
    pub games: &'a [PlayKey],
}

impl From<bool> for Expansion<'static> {
    fn from(all: bool) -> Self {
        Self { all, games: &[] }
    }
}

impl Expansion<'_> {
    /// Whether the card of `key` lists every player.
    #[must_use]
    pub fn game(&self, key: &PlayKey) -> bool {
        self.games.contains(key)
    }
}

impl State {
    /// The list's scrollable reported `viewport` (`Message::MemberListScrolled`).
    pub fn scrolled(&mut self, viewport: MemberViewport) {
        self.scrolled = Some(viewport);
    }

    /// Where the list is: where it was last reported, else the first screen.
    #[must_use]
    pub fn viewport(&self) -> MemberViewport {
        self.scrolled.unwrap_or_default()
    }

    /// "Show all (N)" (`true`) or "Show less" (`false`) was pressed.
    pub fn set_activity_expanded(&mut self, expanded: bool) {
        self.activity_expanded = expanded;
    }

    /// Whether the Activity section shows every card, not only the first [`ACTIVITY_CAP`].
    #[must_use]
    pub fn activity_expanded(&self) -> bool {
        self.activity_expanded
    }

    /// The card of `key` was expanded ("+N more", `true`) or collapsed ("Show less").
    pub fn set_game_expanded(&mut self, key: PlayKey, expanded: bool) {
        self.expanded_games.retain(|known| *known != key);
        if expanded {
            if self.expanded_games.len() >= MAX_EXPANDED_GAMES {
                self.expanded_games.remove(0);
            }
            self.expanded_games.push(key);
        }
    }

    /// Whether the card of `key` lists every player.
    #[must_use]
    pub fn game_expanded(&self, key: &PlayKey) -> bool {
        self.expanded_games.contains(key)
    }

    /// What of the Activity section is expanded.
    #[must_use]
    pub fn expansion(&self) -> Expansion<'_> {
        Expansion {
            all: self.activity_expanded,
            games: &self.expanded_games,
        }
    }
}

/// The list: `--layout-member-list-width` wide, on the sidebar's surface: the Activity
/// section (when a member of it is playing), then the groups.
/// A click on a member opens their profile in `guild_id` (`MemberListItem.tsx:265-278`); a
/// right press their user menu in `guild_id` and `channel_id` (`MemberListItem.tsx:117`,
/// Daily use 31). A card of the Activity section does the same for its member.
///
/// A member's name is drawn in their name font once `fonts` has it loaded ([`name_font`]).
/// `list` says whether the Activity section shows every card.
pub fn view<'a>(
    app: &App,
    groups: &[MemberGroupModel],
    media: &media::State,
    fonts: &LoadedFonts,
    list: &State,
    guild_id: Option<Snowflake>,
    channel_id: Option<Snowflake>,
) -> Element<'a, Message> {
    let section = activity_section(groups, media, list.expansion(), guild_id, channel_id);
    let rows = groups.iter().fold(
        Column::new().spacing(ROW_SPACING).push(section),
        |rows, group| {
            group.members.iter().fold(
                rows.push(group_header(
                    &group.label,
                    group.count,
                    group.icon.as_ref().and_then(|icon| {
                        crate::widgets::message_row::RoleIconArt::of(
                            icon,
                            Some(media),
                            GROUP_ICON_SIZE,
                            GROUP_ICON_EMOJI_SIZE,
                        )
                    }),
                )),
                |rows, member| {
                    rows.push(member_row(app, member, media, fonts, guild_id, channel_id))
                },
            )
        },
    );
    container(
        scrollable(container(rows).padding(LIST_PADDING).width(Fill))
            .on_scroll(|viewport| {
                Message::MemberListScrolled(MemberViewport {
                    offset_y: viewport.absolute_offset().y,
                    height: viewport.bounds().height,
                })
            })
            .width(Fill)
            .height(Fill),
    )
    .width(DARK.layout.member_list_width)
    .height(Fill)
    .style(palette::container::secondary)
    .into()
}

/// `RoleIcon size={16} decorative` before a hoisted role's label
/// (`.groupHeaderRoleIcon { margin-inline-end: 0.25rem }`); an emoji at 14 px.
const GROUP_ICON_SIZE: f32 = 16.0;
const GROUP_ICON_EMOJI_SIZE: f32 = 14.0;
const GROUP_ICON_GAP: f32 = 4.0;

/// "Moderators — 2", after the role's icon when it has one (#210).
fn group_header<'a>(
    label: &str,
    count: u64,
    icon: Option<crate::widgets::message_row::RoleIconArt>,
) -> Element<'a, Message> {
    let label = text(format!("{label} — {count}"))
        .size(GROUP_SIZE)
        .line_height(Pixels(GROUP_LINE_HEIGHT))
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    let line: Element<'a, Message> = match icon {
        Some(icon) => iced::widget::row![icon.view(GROUP_ICON_SIZE, false), label]
            .spacing(GROUP_ICON_GAP)
            .align_y(iced::Center)
            .into(),
        None => label.into(),
    };
    container(line)
        .width(Fill)
        .padding(GROUP_PADDING)
        .clip(true)
        .into()
}

/// What the member list shows of the game `user_id` plays (#1413, §7.8): its name (the row's
/// game line and the card's), the running clock at `now` when they share a start
/// (`rules::row_clock`) and that start, and the card's picture. `None` without a game. Its
/// `Debug` names no game and no picture.
#[derive(Clone, PartialEq, Eq)]
pub struct GameBlock {
    /// The game's name, whole (the view cuts it to the room it has).
    pub name: String,
    /// `m:ss` or `h:mm:ss`; `None` without a shared start (the card then shows the glyph
    /// alone).
    pub clock: Option<String>,
    /// The start the clock counts from, while there is a clock: what orders the Activity
    /// section's cards (the most recent first).
    pub since: Option<Timestamp>,
    /// The card's picture (game icons spec §7.3, #1523): the cover's and the icon's URLs, or
    /// the glyph; `None` while the server has no game icons, and the card then shows the
    /// glyph tile.
    pub icon: Option<GameIconSlot>,
    /// Which game it is, for the Activity section's cards by game (#1536): the stored icon,
    /// else the exact name (`games::groups`).
    pub key: PlayKey,
}

impl std::fmt::Debug for GameBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GameBlock")
            .field("clock", &self.clock)
            .field("since", &self.since)
            .field("icon", &self.icon)
            .finish_non_exhaustive()
    }
}

/// The game of `user_id`'s member row and Activity card at `now`: what they are shown playing
/// (`status_popout::activity`, so the own row only while it is broadcast), the clock counted
/// from its start.
#[must_use]
pub fn game_block(app: &App, user_id: Snowflake, now: Timestamp) -> Option<GameBlock> {
    status_popout::activity(app, user_id).map(|game| block_of(app, game, now))
}

/// The [`GameBlock`] of `game` at `now`: a member list row's game comes from the presence
/// its own list entry carried (#1537), not from [`game_block`]'s account-wide lookup.
#[must_use]
pub fn block_of(app: &App, game: ActivityView, now: Timestamp) -> GameBlock {
    let clock = game
        .started_at
        .and_then(|started| rules::row_clock(started, now));
    GameBlock {
        since: game.started_at.filter(|_| clock.is_some()),
        clock,
        icon: game_icon::slot(app, game.icon.as_ref(), GameIconSize::Activity),
        key: PlayKey::of(&game.name, game.icon.as_ref()),
        name: game.name,
    }
}

/// The height of `member`'s row as drawn, its padding included: the avatar beside the name
/// and, when there are any, the custom status's line and the game's line under it (§7.8),
/// whichever is taller.
#[must_use]
pub fn row_height(member: &MemberModel) -> f32 {
    let line = |shown: bool| {
        if shown {
            status_popout::LINE_HEIGHT
        } else {
            0.0
        }
    };
    (NAME_LINE_HEIGHT + line(member.custom_status.is_some()) + line(member.game.is_some()))
        .max(AVATAR)
        + ROW_PADDING.top
        + ROW_PADDING.bottom
}

/// The players of one game in the Activity section (#1536): its key and its members, the
/// longest playing first (`games::groups`). One member: today's card; more: the game's card.
#[derive(Clone, Debug)]
pub struct ActivityGroup<'a> {
    pub key: PlayKey,
    pub members: Vec<&'a MemberModel>,
}

/// The Activity section's cards of `groups` (game icons spec §7.8, #1536): every member
/// playing a game, each once (a member in several groups counts at their first place), by
/// game (`games::groups::group`: the same stored icon, else the same name): the games with
/// the most players first, then the one whose first player started most recently, those
/// without a start last, then by the game's name and id; in a card, the longest playing
/// first, then by name and id. A section of one-player cards keeps the order of before.
#[must_use]
pub fn activity_groups(groups: &[MemberGroupModel]) -> Vec<ActivityGroup<'_>> {
    let members: Vec<&MemberModel> = groups
        .iter()
        .flat_map(|group| &group.members)
        .filter(|member| member.game.is_some())
        .collect();
    let players: Vec<play_groups::Player<'_>> = members
        .iter()
        .filter_map(|member| {
            let game = member.game.as_ref()?;
            Some(play_groups::Player {
                user_id: member.user_id,
                member_name: &member.name,
                game: &game.name,
                key: &game.key,
                since: game.since,
            })
        })
        .collect();
    play_groups::group(&players)
        .into_iter()
        .map(|group| ActivityGroup {
            key: group.key,
            members: group
                .players
                .into_iter()
                .map(|index| members[index])
                .collect(),
        })
        .collect()
}

/// The members of `groups` the Activity section lists, card after card
/// ([`activity_groups`]), each once.
#[must_use]
pub fn activity_members(groups: &[MemberGroupModel]) -> Vec<&MemberModel> {
    activity_groups(groups)
        .into_iter()
        .flat_map(|group| group.members)
        .collect()
}

/// How many members of `groups` play a game (the Activity header's N): [`activity_members`]'
/// length, counted without grouping.
#[must_use]
pub fn activity_count(groups: &[MemberGroupModel]) -> usize {
    let mut seen = std::collections::HashSet::new();
    groups
        .iter()
        .flat_map(|group| &group.members)
        .filter(|member| member.game.is_some() && seen.insert(member.user_id))
        .count()
}

/// How many cards the section draws of `count`: all when `expanded`, else at most
/// [`ACTIVITY_CAP`].
fn cards_shown(count: usize, expanded: bool) -> usize {
    if expanded {
        count
    } else {
        count.min(ACTIVITY_CAP)
    }
}

/// How many player rows a game's card of `players` lists: all when `expanded` or when they
/// fit in [`GROUP_ROW_CAP`], else that many.
#[must_use]
pub fn rows_shown(players: usize, expanded: bool) -> usize {
    if expanded {
        players
    } else {
        players.min(GROUP_ROW_CAP)
    }
}

/// The height of a card of `players` (#1536): one player, [`CARD_HEIGHT`] (today's card);
/// more, the game's line, a [`GROUP_ROW_HEIGHT`] row per player listed ([`rows_shown`]) and,
/// past [`GROUP_ROW_CAP`] players, the "+N more" or "Show less" row, at least as tall as the
/// picture, and the padding above and below.
#[must_use]
pub fn card_height(players: usize, expanded: bool) -> f32 {
    if players <= 1 {
        return CARD_HEIGHT;
    }
    group_text_height(players, expanded) + 2.0 * CARD_PADDING_Y
}

/// The text of a game's card of `players`: the game's line and its rows (see [`card_height`]).
fn group_text_height(players: usize, expanded: bool) -> f32 {
    let more = usize::from(players > GROUP_ROW_CAP);
    let rows = rows_shown(players, expanded) + more;
    #[expect(clippy::cast_precision_loss, reason = "a few thousand rows at most")]
    let rows = rows as f32;
    (GAME_LINE_HEIGHT + GROUP_ROW_HEIGHT * rows).max(CARD_TEXT_HEIGHT)
}

/// Each card the Activity section draws: its group, and its top and height from the section's
/// top (under the header).
fn card_layout<'a, 'g>(
    cards: &'g [ActivityGroup<'a>],
    expansion: Expansion<'_>,
) -> impl Iterator<Item = (&'g ActivityGroup<'a>, f32, f32)> {
    let mut y = GROUP_HEIGHT;
    cards
        .iter()
        .take(cards_shown(cards.len(), expansion.all))
        .map(move |group| {
            let height = card_height(group.members.len(), expansion.game(&group.key));
            let top = y;
            y += height + CARD_GAP;
            (group, top, height)
        })
}

/// The height of the Activity section of `groups` as drawn: its header, its cards
/// [`CARD_GAP`] apart (each [`card_height`]), and, with more than [`ACTIVITY_CAP`] cards, the
/// "Show all" button after them; nothing when nobody plays.
#[must_use]
pub fn activity_height<'e>(
    groups: &[MemberGroupModel],
    expansion: impl Into<Expansion<'e>>,
) -> f32 {
    let expansion = expansion.into();
    let cards = activity_groups(groups);
    if cards.is_empty() {
        return 0.0;
    }
    let button = if cards.len() > ACTIVITY_CAP {
        CARD_GAP + SHOW_ALL_HEIGHT
    } else {
        0.0
    };
    let bottom = card_layout(&cards, expansion)
        .last()
        .map_or(GROUP_HEIGHT, |(_, top, height)| top + height);
    bottom + button
}

/// The cards of the Activity section (indexes into [`activity_groups`] of `groups`) within
/// `viewport` ± one screen, as [`visible_rows`] finds rows: the cards whose pictures are asked
/// for.
#[must_use]
pub fn visible_cards<'e>(
    groups: &[MemberGroupModel],
    viewport: MemberViewport,
    expansion: impl Into<Expansion<'e>>,
) -> std::ops::Range<usize> {
    let expansion = expansion.into();
    let cards = activity_groups(groups);
    let (top, bottom) = reach(groups, viewport, expansion);
    let mut first = None;
    let mut last = 0;
    for (index, (_, card_top, height)) in card_layout(&cards, expansion).enumerate() {
        let y = LIST_PADDING.top + card_top;
        if y + height >= top && y <= bottom {
            first.get_or_insert(index);
            last = index + 1;
        }
    }
    first.map_or(0..0, |first| first..last)
}

/// The members whose avatar or card picture the Activity section draws within `viewport` ±
/// one screen: a one-player card's member, and the rows of a game's card that are drawn and
/// near (its first player always, whose game's picture the card shows), card after card. A
/// card of hundreds of players asks for a few screens of avatars.
#[must_use]
pub fn near_card_members<'a, 'e>(
    groups: &'a [MemberGroupModel],
    viewport: MemberViewport,
    expansion: impl Into<Expansion<'e>>,
) -> Vec<&'a MemberModel> {
    let expansion = expansion.into();
    let cards = activity_groups(groups);
    let (top, bottom) = reach(groups, viewport, expansion);
    let mut near = Vec::new();
    for (group, card_top, height) in card_layout(&cards, expansion) {
        let y = LIST_PADDING.top + card_top;
        if y + height < top || y > bottom {
            continue;
        }
        if group.members.len() == 1 {
            near.extend(group.members.iter().copied());
            continue;
        }
        let shown = rows_shown(group.members.len(), expansion.game(&group.key));
        let rows_top = y + CARD_PADDING_Y + GAME_LINE_HEIGHT;
        for (index, member) in group.members.iter().take(shown).enumerate() {
            #[expect(clippy::cast_precision_loss, reason = "a few thousand rows at most")]
            let row = rows_top + GROUP_ROW_HEIGHT * index as f32;
            if index == 0 || (row + GROUP_ROW_HEIGHT >= top && row <= bottom) {
                near.push(*member);
            }
        }
    }
    near
}

/// From where to where in the list the content near `viewport` reaches: one screen above it
/// to one below, an offset past the end of a list that has since shrunk counted from its last
/// screen.
fn reach(
    groups: &[MemberGroupModel],
    viewport: MemberViewport,
    expanded: Expansion<'_>,
) -> (f32, f32) {
    let height = if viewport.height.is_finite() {
        viewport.height.max(0.0)
    } else {
        FIRST_SCREEN_HEIGHT
    };
    let total = list_height(groups, expanded);
    let offset = if viewport.offset_y.is_finite() {
        viewport.offset_y.clamp(0.0, (total - height).max(0.0))
    } else {
        0.0
    };
    (offset - height, offset + 2.0 * height)
}

/// The rows (indexes into the members of `groups`, one after the other) within `viewport` ±
/// one screen (member cosmetics spec §7): the list's rows laid out as [`view`] does (the
/// Activity section when a member plays, [`activity_height`] with `expanded`; each group's
/// header, then its rows, [`ROW_SPACING`] apart), those that reach into
/// `offset_y - height ..= offset_y + 2 * height`. An offset past the end of a list that has
/// since shrunk counts from its last screen.
#[must_use]
pub fn visible_rows<'e>(
    groups: &[MemberGroupModel],
    viewport: MemberViewport,
    expanded: impl Into<Expansion<'e>>,
) -> std::ops::Range<usize> {
    let expanded = expanded.into();
    let (top, bottom) = reach(groups, viewport, expanded);
    let section = activity_height(groups, expanded);
    let mut y = LIST_PADDING.top + section;
    let mut index = 0;
    let mut first = None;
    let mut last = 0;
    let mut placed = section > 0.0;
    for group in groups {
        if placed {
            y += ROW_SPACING;
        }
        y += GROUP_HEIGHT;
        placed = true;
        for member in &group.members {
            y += ROW_SPACING;
            let row = row_height(member);
            if y + row >= top && y <= bottom {
                first.get_or_insert(index);
                last = index + 1;
            }
            y += row;
            index += 1;
        }
    }
    first.map_or(0..0, |first| first..last)
}

/// The height of the list's content: the Activity section, every header and row,
/// [`ROW_SPACING`] apart, and the list's padding.
#[must_use]
pub fn list_height<'e>(groups: &[MemberGroupModel], expanded: impl Into<Expansion<'e>>) -> f32 {
    let section = activity_height(groups, expanded);
    let items: usize = groups
        .iter()
        .map(|group| 1 + group.members.len())
        .sum::<usize>()
        + usize::from(section > 0.0);
    let rows: f32 = groups
        .iter()
        .flat_map(|group| &group.members)
        .map(row_height)
        .sum();
    let spacing = ROW_SPACING * items.saturating_sub(1) as f32;
    let headers = GROUP_HEIGHT * groups.len() as f32;
    LIST_PADDING.top + LIST_PADDING.bottom + section + headers + rows + spacing
}

/// Whether an Activity card with a clock is on screen (§7.8), so that the shell redraws once
/// a second (`UiMessage::ActivityTick`): the member list is open and drawn and a member of it
/// shares a start. Since the cards are by game (#1536), a clock may be on a card or a row the
/// collapsed section does not draw: the list then redraws once a second for nothing on
/// screen, which costs a redraw and nothing else. The list is not drawn under the user settings, the community or channel settings
/// (full-window screens), the start-up screen, the members page, the search results, a forum
/// or the thread panel. Cheap: only the few users with a game are looked at, and each is
/// looked up in the shown list ([`in_shown_list`]); no model is built.
#[must_use]
pub fn clock_shown(app: &App) -> bool {
    if !app.ui.member_list_open
        || app.ui.settings.is_some()
        || crate::screens::startup::shown(app)
        || crate::screens::entity_settings::guild::model(app).is_some()
        || crate::screens::entity_settings::channel::model(app).is_some()
        || members_page_shown(app)
        || app.chat.search.open
        || super::forum::selected_forum(app).is_some()
        || super::threads::panel::model(app).is_some()
    {
        return false;
    }
    let now = app.notif_settings.now();
    let counts = |user_id| {
        game_block(app, user_id, now).is_some_and(|block| block.clock.is_some())
            && in_shown_list(app, user_id) == Some(true)
    };
    let me = app.session.user().map(|me| me.id);
    // A community's server list: the games its rows carried (#1537), and the own row's.
    let listed = app
        .ui
        .selected_guild
        .and_then(|guild| flaxative_core::selectors::members::listed_games(app, guild));
    if let Some(games) = listed {
        let clock = |game: &ActivityView| {
            game.started_at
                .and_then(|started| rules::row_clock(started, now))
                .is_some()
        };
        return games.iter().any(|(_, game)| clock(game)) || me.is_some_and(counts);
    }
    app.presence
        .activity_by_user
        .keys()
        .copied()
        .chain(me)
        .any(counts)
}

/// Whether the members page takes the channel view's place, as the main view decides it
/// (`members_page::shown` with its page).
fn members_page_shown(app: &App) -> bool {
    super::members_page::shown(app) && flaxative_core::admin::members::page_model(app).is_some()
}

/// Whether `user_id` has a row in the member list shown; `None` while it is closed or there
/// is none. Looks the user up without building the list's model.
#[must_use]
pub fn in_shown_list(app: &App, user_id: Snowflake) -> Option<bool> {
    super::model::shown_list_has(app, user_id)
}

/// The font `member`'s name is drawn in (member cosmetics spec §5.9, Q6): their name font
/// once `fonts` has loaded it and the name passed its check in it
/// (`LoadedFonts::font_for_name`), else [`FONT_SANS_MEDIUM`] (no font, not loaded yet, refused).
/// Glyphs the font lacks fall back to the bundled fonts. Only the member list's names are
/// drawn in a member's font; no other view is handed the registry.
#[must_use]
pub fn name_font(member: &MemberModel, fonts: &LoadedFonts) -> Font {
    member
        .cosmetics
        .as_ref()
        .and_then(|cosmetics| cosmetics.font.as_ref())
        .and_then(|font| fonts.font_for_name(font, &member.name))
        .unwrap_or(FONT_SANS_MEDIUM)
}

fn member_row<'a>(
    app: &App,
    member: &MemberModel,
    media: &media::State,
    fonts: &LoadedFonts,
    guild_id: Option<Snowflake>,
    channel_id: Option<Snowflake>,
) -> Element<'a, Message> {
    let offline = matches!(member.status, UserStatus::Offline | UserStatus::Invisible);
    let opacity = if offline { OFFLINE_OPACITY } else { 1.0 };

    let line_color = move |theme: &Theme| {
        theme
            .colors()
            .text_primary_muted
            .scale_alpha(status_popout::LINE_ALPHA * opacity)
    };
    // The custom status and the game the row's own presence carried (#1537), not the
    // account-wide store's. The game on a line of its own (§7.8); the custom status keeps
    // its line above it.
    let block = member.game.as_ref();
    let custom = member.custom_status.as_ref().map(|status| {
        status_popout::line_view(
            status,
            status_popout::images(media, status_popout::endpoints(app)),
            line_color,
        )
    });
    // The name's font, which the banner's scrim is measured in too ([`text_extent`]).
    let font = name_font(member, fonts);
    let name_text = move |shown: String| {
        text(shown)
            .size(NAME_SIZE)
            .line_height(Pixels(NAME_LINE_HEIGHT))
            .font(font)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(theme.colors().text_chat.scale_alpha(opacity)),
            })
    };
    // The worn community tag after the name (#1530), before the crown.
    let chip = row_chip(app, member, media, guild_id, opacity);
    let chip_width = chip
        .as_ref()
        .map(|art| tag_chip::width(art, ChipSize::Dense));
    let name: Element<'a, Message> = match chip {
        Some(art) => tag_chip::name_line(
            member.name.clone(),
            font,
            NAME_SIZE,
            NAME_LINE_HEIGHT,
            Some(art),
            ChipSize::Dense,
            |theme: &Theme| theme.colors().background_secondary,
            |guild_id, bounds| Message::OpenTagCard { guild_id, bounds },
            move |shown, _| name_text(shown).into(),
        ),
        None => name_text(member.name.clone()).into(),
    };
    let crown = member.owner.then(|| {
        svg(icons::svg(IconName::Crown))
            .width(CROWN)
            .height(CROWN)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_warning.scale_alpha(opacity)),
            })
    });

    // Without a game, the row as before #1413; with one, one line more.
    let game_line = block.map(|block| row_game_line(block.name.clone(), line_color));
    let lines = container(Column::new().push(name).push(custom).push(game_line))
        .width(Fill)
        .clip(true);
    let content: Element<'a, Message> = row![avatar(member, opacity, media), lines]
        .push(crown)
        .spacing(ROW_GAP)
        .align_y(Center)
        .into();

    let content = container(content).width(Fill).padding(ROW_PADDING);
    // The member's banner under the whole row (member cosmetics spec §5.9).
    let banner = member
        .cosmetics
        .as_ref()
        .and_then(|cosmetics| cosmetics.banner.as_ref());
    let row_size = Size::new(ROW_WIDTH, row_height(member));
    let flag = row_flag(member, media);
    let lines = TextLines {
        name: &member.name,
        name_font: font,
        custom: member.custom_status.as_ref(),
        game: block.map(|block| block.name.as_str()),
        chip: chip_width,
    };
    // Until the raster is there (its art loading, on its way, or past the cap), and without
    // art, the banner: a row never draws nothing for a flag.
    let banner = match &flag {
        Some(flag_banner::Lookup::Ready(_)) => None,
        Some(flag_banner::Lookup::Pending | flag_banner::Lookup::NoArt) | None => banner,
    };
    let content: Element<'a, Message> = match (flag, banner) {
        (Some(flag_banner::Lookup::Ready(handle)), _) => {
            let motion = row_motion(app, media, member);
            let theme = crate::theme::palette::view_theme();
            Stack::new()
                .push(content)
                .push_under(flag_banner::layer(
                    &handle,
                    row_size,
                    text_extent(&lines),
                    &theme,
                    opacity,
                    motion,
                ))
                .into()
        }
        (_, Some(banner)) => {
            // The still frame, or the animation while the row is hovered (Task 27).
            let image = media.member_banner(
                banner,
                member.user_id,
                media::banner_scale(app, media),
                media::member_banner_animates(app, media, member.user_id),
            );
            let theme = crate::theme::palette::view_theme();
            Stack::new()
                .push(content)
                .push_under(nameplate::layer(
                    image,
                    row_size,
                    text_extent(&lines),
                    &theme,
                    opacity,
                ))
                .into()
        }
        (_, None) => content.into(),
    };

    let user_id = member.user_id;
    let row = popout::trigger(content, move |bounds| Message::OpenProfile {
        user_id,
        guild_id,
        bounds,
    });
    // The whole row is a hover target (member cosmetics spec §5.9); its avatar plays while
    // it is hovered. Its exit names the member it was entered as, so that a list changing
    // under a still pointer leaves no row hovered (review of PR #1463, finding 2).
    keyed_hover(
        menus::trigger(
            row,
            menus::Target::User(UserMenuContext {
                user_id,
                guild_id,
                channel_id,
                message: None,
            }),
        ),
        user_id,
        |user| Message::Hover(Hovered::MemberRow(user)),
        |user| Message::Unhover(Hovered::MemberRow(user)),
    )
}

/// What `member`'s row draws for their flag (flag banners, #1528): `None` without one (or
/// without the capability: the row carries none); else its raster once made
/// ([`flag_banner::Lookup::Ready`]), drawn instead of the banner; the banner as before while
/// it is not there (`Pending`: the art loads, the raster is on its way or past the cap) and
/// when there is no art for the code (`NoArt`).
#[must_use]
pub fn row_flag(member: &MemberModel, media: &media::State) -> Option<flag_banner::Lookup> {
    let code = member.cosmetics.as_ref()?.flag?;
    let size = flag_banner::texture_for_row(Size::new(ROW_WIDTH, row_height(member)));
    let light = crate::theme::palette::is_light(&crate::theme::palette::view_theme());
    Some(media.flags.lookup(&code, size, light))
}

/// How `member`'s flag moves: waving while the row is hovered and rested on with banners
/// allowed to animate (`media::member_banner_animates`: not under reduced motion, not while
/// the window is not focused), from the moment the rest ended; else still.
#[must_use]
pub fn row_motion(app: &App, media: &media::State, member: &MemberModel) -> flag_banner::Motion {
    media::member_banner_animates(app, media, member.user_id)
        .then(|| media.member_flag_wave(member.user_id))
        .flatten()
        .map_or(flag_banner::Motion::Still, |since| {
            flag_banner::Motion::Waving { since }
        })
}

/// The chip of `member`'s worn community tag (#1530) in the list of `guild_id`, at the row's
/// `opacity`; `None` without one (or without the capability, the switch, or under the
/// community's hide bit).
#[must_use]
pub fn row_chip(
    app: &App,
    member: &MemberModel,
    media: &media::State,
    guild_id: Option<Snowflake>,
    opacity: f32,
) -> Option<tag_chip::ChipArt> {
    let chip = flaxative_core::guild_tags::tag_chip(app, member.user_id, None, guild_id)?;
    let images = status_popout::images(media, status_popout::endpoints(app));
    let mut art = tag_chip::art(&chip, ChipSize::Dense, images.as_ref());
    art.opacity = opacity;
    Some(art)
}

/// The height of a member row of a name alone: the avatar beside it, and the row's padding.
pub const PLAIN_ROW_HEIGHT: f32 = AVATAR + ROW_PADDING.top + ROW_PADDING.bottom;

/// A member row of `name` alone as the list draws it in `theme`, for the cosmetics picker's
/// live sample (member cosmetics plan Task 30, spec §5.8): the 32 px `avatar` without a
/// presence, the name in `font` at the list's size, and `banner` (a picture, or nothing while
/// it loads) behind the row with the list's dimming and scrim, on the list's surface. Drawn
/// with `theme` whatever the window's is (the picker shows the other theme too); it sends
/// nothing. `around` is the colour it lies on: the banner box's rounded corners
/// ([`nameplate::layer_on`]) are cut in it, so the sample is a rounded tile.
pub fn sample_row<'a, M: 'a>(
    avatar: avatar::Source,
    name: &str,
    font: Font,
    banner: Option<&iced::widget::image::Handle>,
    flag: Option<&(flag_banner::Banner, flag_banner::Motion)>,
    theme: Theme,
    around: iced::Color,
) -> Element<'a, M> {
    let backdrop = theme.colors().background_secondary;
    let name_text = text(name.to_owned())
        .size(NAME_SIZE)
        .line_height(Pixels(NAME_LINE_HEIGHT))
        .font(font)
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_chat),
        });
    let content = container(
        row![
            avatar::view_faded(avatar, AVATAR, None, backdrop, 1.0),
            container(name_text).width(Fill).clip(true)
        ]
        .spacing(ROW_GAP)
        .align_y(Center),
    )
    .width(Fill)
    .padding(ROW_PADDING);
    let lines = TextLines {
        name,
        name_font: font,
        custom: None,
        game: None,
        chip: None,
    };
    let size = Size::new(ROW_WIDTH, PLAIN_ROW_HEIGHT);
    // A flag (flag banners, #1528) instead of the banner when there is one.
    let under = match flag {
        Some((handle, motion)) => flag_banner::layer_on(
            handle,
            size,
            text_extent(&lines),
            &theme,
            1.0,
            *motion,
            around,
        ),
        None => nameplate::layer_on(banner, size, text_extent(&lines), &theme, 1.0, around),
    };
    let row = Stack::new().push(content).push_under(under);
    let surface = container(row)
        .width(ROW_WIDTH)
        .height(PLAIN_ROW_HEIGHT)
        .style(palette::container::secondary);
    iced::widget::themer(Some(theme), surface).into()
}

/// The lines of a member row whose width the banner's scrim covers ([`text_extent`]).
#[derive(Clone, Copy, Debug)]
pub struct TextLines<'a> {
    /// The member's name.
    pub name: &'a str,
    /// The font the name is drawn in ([`name_font`]): the member's name font once loaded,
    /// else [`FONT_SANS_MEDIUM`].
    pub name_font: Font,
    /// The custom status under it.
    pub custom: Option<&'a flaxative_core::presence::CustomStatusView>,
    /// The game's name on the game's line (§7.8), after its controller glyph.
    pub game: Option<&'a str>,
    /// The width of the community tag chip after the name (#1530), when there is one: the
    /// scrim covers it too.
    pub chip: Option<f32>,
}

/// How far a member row's text reaches from the row's left edge ([`TEXT_LEFT`] and its
/// widest line, each as drawn, cut to the room the row has; the name in the font it is drawn
/// in): what the banner's scrim covers ([`nameplate::layer`]).
#[must_use]
pub fn text_extent(lines: &TextLines<'_>) -> f32 {
    use status_popout::LINE_SIZE;
    let name = measured(lines.name, lines.name_font, NAME_SIZE)
        + lines.chip.map_or(0.0, |chip| tag_chip::NAME_GAP + chip);
    let custom = lines.custom.map_or(0.0, |status| {
        let text = status
            .text
            .as_deref()
            .map_or(0.0, |text| measured(text, FONT_SANS_MEDIUM, LINE_SIZE));
        // `line_view`: the emoji at 1.125 em, and a quarter em before the text.
        let emoji = match (&status.emoji, &status.text) {
            (None, _) => 0.0,
            (Some(_), None) => LINE_SIZE * 1.125,
            (Some(_), Some(_)) => LINE_SIZE * 1.125 + LINE_SIZE * 0.25,
        };
        emoji + text
    });
    let room = ROW_WIDTH - TEXT_LEFT - ROW_PADDING.right;
    let game = lines.game.map_or(0.0, |game| {
        ROW_GAME_GLYPH + ROW_GAME_GLYPH_GAP + measured(game, FONT_SANS_MEDIUM, LINE_SIZE)
    });
    TEXT_LEFT + name.max(custom).max(game).clamp(0.0, room)
}

/// The width of `text` in `font` at `size`, remembered (the list is laid out again on every
/// tick, and measuring shapes the text). A few hundred entries at most.
fn measured(text: &str, font: Font, size: f32) -> f32 {
    use std::cell::RefCell;
    use std::collections::HashMap;
    const MAX_ENTRIES: usize = 512;
    thread_local! {
        static MEASURED: RefCell<HashMap<(String, Font, u32), f32>> = RefCell::new(HashMap::new());
    }
    let key = (text.to_owned(), font, size.to_bits());
    if let Some(width) = MEASURED.with(|measured| measured.borrow().get(&key).copied()) {
        return width;
    }
    let width = measure_text(text, font, size);
    MEASURED.with(|measured| {
        let mut measured = measured.borrow_mut();
        if measured.len() >= MAX_ENTRIES {
            measured.clear();
        }
        measured.insert(key, width);
    });
    width
}

/// The Activity section of `groups` (game icons spec §7.8, #1536): the header "Activity — N"
/// (N, every member who plays), the first [`ACTIVITY_CAP`] cards of [`activity_groups`] (all
/// of them when `expansion.all`) [`CARD_GAP`] apart, a one-player game's as [`activity_card`]
/// and a game of several players' as [`game_card`], and with more cards than that "Show all
/// (N)" or "Show less" after them. `None` when nobody in the list plays.
fn activity_section<'a>(
    groups: &[MemberGroupModel],
    media: &media::State,
    expansion: Expansion<'_>,
    guild_id: Option<Snowflake>,
    channel_id: Option<Snowflake>,
) -> Option<Element<'a, Message>> {
    let cards = activity_groups(groups);
    if cards.is_empty() {
        return None;
    }
    let players = activity_count(groups);
    let count = cards.len();
    let column = cards.iter().take(cards_shown(count, expansion.all)).fold(
        Column::new().spacing(CARD_GAP),
        |column, group| {
            column.push(match group.members.as_slice() {
                [member] => activity_card(member, media, guild_id, channel_id),
                _ => game_card(
                    group,
                    media,
                    expansion.game(&group.key),
                    guild_id,
                    channel_id,
                ),
            })
        },
    );
    let column = if count > ACTIVITY_CAP {
        column.push(show_all(count, expansion.all))
    } else {
        column
    };
    Some(
        Column::new()
            .push(group_header(ACTIVITY_LABEL, players as u64, None))
            .push(column)
            .width(Fill)
            .into(),
    )
}

/// The label of a game card's last row for `players` (#1536): "+N more" (the players not
/// listed), or "Show less" while `expanded`.
#[must_use]
pub fn more_label(players: usize, expanded: bool) -> String {
    if expanded {
        SHOW_LESS.to_owned()
    } else {
        format!("+{} more", players.saturating_sub(GROUP_ROW_CAP))
    }
}

/// The card of a game several members play (#1536): on the single card's panel (the same
/// surface, radius, padding and picture), the game's name on the first line and under it one
/// row per player ([`game_row`]), the longest playing first, at most [`GROUP_ROW_CAP`] until
/// "+N more" is pressed; the game's picture at the right end, its top the game line's. The
/// card itself is not a target: each row is its member's, and the game's line does nothing.
fn game_card<'a>(
    group: &ActivityGroup<'_>,
    media: &media::State,
    expanded: bool,
    guild_id: Option<Snowflake>,
    channel_id: Option<Snowflake>,
) -> Element<'a, Message> {
    let Some(block) = group
        .members
        .first()
        .and_then(|member| member.game.as_ref())
    else {
        return Column::new().into();
    };
    let players = group.members.len();
    let game = block.name.clone();
    let game = responsive(move |bounds| {
        fitted_label(
            &game,
            bounds.width,
            GAME_SIZE,
            GAME_LINE_HEIGHT,
            FONT_SANS_SEMIBOLD,
            |theme: &Theme| theme.colors().text_primary,
        )
    });
    let rows = group
        .members
        .iter()
        .take(rows_shown(players, expanded))
        .fold(
            Column::new().push(container(game).width(Fill).height(GAME_LINE_HEIGHT)),
            |rows, member| rows.push(game_row(member, media, guild_id, channel_id)),
        );
    let rows = if players > GROUP_ROW_CAP {
        rows.push(more_row(group.key.clone(), players, expanded))
    } else {
        rows
    };
    let slot = block.icon.clone().unwrap_or(GameIconSlot::Glyph);
    let picture = slot.picture(&media.images).cloned();
    let text_height = group_text_height(players, expanded);
    let body = row![
        // Not clipped, as the single card's lines: each is cut to its width already.
        container(rows).width(Fill).height(text_height),
        game_icon::tile(&slot, picture.as_ref(), GameIconSize::Activity),
    ]
    .spacing(CARD_TILE_GAP)
    .align_y(Top)
    .height(text_height);
    container(body)
        .padding(Padding {
            top: CARD_PADDING_Y,
            right: CARD_PADDING_X,
            bottom: CARD_PADDING_Y,
            left: CARD_PADDING_X,
        })
        .width(Fill)
        .height(card_height(players, expanded))
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary_alt.into()),
            border: border::rounded(CARD_RADIUS),
            ..container::Style::default()
        })
        .into()
}

/// The corner radius of a game card's row highlight.
const GROUP_ROW_RADIUS: f32 = 4.0;

/// A player's row in a game's card (#1536): their 16 px avatar (still), 6 px, their name
/// (14 px medium, `text-chat`, cut with an ellipsis before the clock, the whole name in a
/// tooltip when cut), and their own clock in green monospace at the row's right end (none
/// without a start), [`GROUP_ROW_HEIGHT`] tall. It behaves as the member's row: a click opens
/// their profile anchored to the row, a right press their user menu, the pointer over it
/// highlights it (`Hovered::ActivityCard`).
fn game_row<'a>(
    member: &MemberModel,
    media: &media::State,
    guild_id: Option<Snowflake>,
    channel_id: Option<Snowflake>,
) -> Element<'a, Message> {
    let user_id = member.user_id;
    let hovered = media.is_hovered(Hovered::ActivityCard(user_id));
    let face = avatar::view_faded(
        avatar::source(&media.images, &member.avatar, false, Duration::ZERO),
        CARD_AVATAR,
        None,
        crate::theme::view_color(|colors| colors.background_secondary_alt),
        1.0,
    );
    let name = member.name.clone();
    let name = responsive(move |bounds| {
        // On the row's whole height, so that it is centred in it.
        fitted_label(
            &name,
            bounds.width,
            CARD_NAME_SIZE,
            GROUP_ROW_HEIGHT,
            FONT_SANS_MEDIUM,
            |theme: &Theme| theme.colors().text_chat,
        )
    });
    let clock = member
        .game
        .as_ref()
        .and_then(|game| game.clock.clone())
        .map(|clock| {
            text(clock)
                .size(CLOCK_SIZE)
                .line_height(Pixels(CLOCK_LINE_HEIGHT))
                .font(FONT_MONO)
                .wrapping(Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().status_online),
                })
        });
    let who = row![face, container(name).width(Fill).height(GROUP_ROW_HEIGHT)]
        .spacing(CARD_AVATAR_GAP)
        .align_y(Center)
        .width(Fill);
    let content = row![who]
        .push(clock)
        .spacing(GROUP_CLOCK_GAP)
        .align_y(Center)
        .height(GROUP_ROW_HEIGHT);
    let content = container(content)
        .width(Fill)
        .height(GROUP_ROW_HEIGHT)
        .style(move |theme: &Theme| container::Style {
            background: hovered.then(|| theme.colors().background_modifier_hover.into()),
            border: border::rounded(GROUP_ROW_RADIUS),
            ..container::Style::default()
        });
    let content = popout::trigger(content, move |bounds| Message::OpenProfile {
        user_id,
        guild_id,
        bounds,
    });
    keyed_hover(
        menus::trigger(
            content,
            menus::Target::User(UserMenuContext {
                user_id,
                guild_id,
                channel_id,
                message: None,
            }),
        ),
        user_id,
        |user| Message::Hover(Hovered::ActivityCard(user)),
        |user| Message::Unhover(Hovered::ActivityCard(user)),
    )
}

/// A game card's last row past [`GROUP_ROW_CAP`] players: "+N more", which lists every
/// player of this game, or "Show less" (#1536); its text where the names start.
fn more_row<'a>(key: PlayKey, players: usize, expanded: bool) -> Element<'a, Message> {
    button(
        text(more_label(players, expanded))
            .size(GROUP_MORE_SIZE)
            .line_height(Pixels(CARD_NAME_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None),
    )
    .padding(Padding {
        top: (GROUP_ROW_HEIGHT - CARD_NAME_LINE_HEIGHT) / 2.0,
        right: 0.0,
        bottom: (GROUP_ROW_HEIGHT - CARD_NAME_LINE_HEIGHT) / 2.0,
        left: CARD_AVATAR + CARD_AVATAR_GAP,
    })
    .width(Fill)
    .height(GROUP_ROW_HEIGHT)
    .style(palette::button::ghost)
    .on_press(Message::MemberListGameExpanded {
        key,
        expanded: !expanded,
    })
    .into()
}

/// "Show less", the expanded section's button.
pub const SHOW_LESS: &str = "Show less";

/// The label of the section's button for `count` players: "Show all (N)", or "Show less"
/// while `expanded`.
#[must_use]
pub fn show_all_label(count: usize, expanded: bool) -> String {
    if expanded {
        SHOW_LESS.to_owned()
    } else {
        format!("Show all ({count})")
    }
}

/// The button under the cards: shows every card, or the first [`ACTIVITY_CAP`] again.
fn show_all<'a>(count: usize, expanded: bool) -> Element<'a, Message> {
    button(
        text(show_all_label(count, expanded))
            .size(SHOW_ALL_SIZE)
            .line_height(Pixels(SHOW_ALL_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None),
    )
    .padding(SHOW_ALL_PADDING)
    .width(Fill)
    .height(SHOW_ALL_HEIGHT)
    .style(palette::button::ghost)
    .on_press(Message::MemberListActivityExpanded(!expanded))
    .into()
}

/// The card of `member`, who plays a game (§7.8): on a panel one step from the list
/// (`background-secondary-alt`: lighter in the dark themes, a little darker in Light;
/// `background-secondary-lighter` is the list's own colour in Coal), radius 8, 12 px padding
/// at the sides and 6 px above and below, [`CARD_HEIGHT`] (60 px) tall), three tight lines
/// ([`CARD_TEXT_HEIGHT`], 48 px): their 16 px avatar and name, the game's name (16 px
/// semibold, `text-primary`), the green controller and the running clock (the controller
/// alone without a start), each line cut with an ellipsis; and the game's picture at the right
/// end, a 48 px square level with the lines ([`GameIconSize::Activity`]), 12 px from the
/// text. A click opens the member's profile at the card, a right press their user menu, as
/// their row does; the pointer over it highlights it (`background-modifier-hover`).
fn activity_card<'a>(
    member: &MemberModel,
    media: &media::State,
    guild_id: Option<Snowflake>,
    channel_id: Option<Snowflake>,
) -> Element<'a, Message> {
    let Some(block) = member.game.as_ref() else {
        return Column::new().into();
    };
    let user_id = member.user_id;
    let hovered = media.is_hovered(Hovered::ActivityCard(user_id));
    // The avatar still: the card has no hover animation of its own.
    let face = avatar::view_faded(
        avatar::source(&media.images, &member.avatar, false, Duration::ZERO),
        CARD_AVATAR,
        None,
        crate::theme::view_color(|colors| colors.background_secondary_alt),
        1.0,
    );
    let name = member.name.clone();
    let name = responsive(move |bounds| {
        fitted_label(
            &name,
            bounds.width,
            CARD_NAME_SIZE,
            CARD_NAME_LINE_HEIGHT,
            FONT_SANS_MEDIUM,
            |theme: &Theme| theme.colors().text_chat,
        )
    });
    let first = row![
        face,
        container(name).width(Fill).height(CARD_NAME_LINE_HEIGHT)
    ]
    .spacing(CARD_AVATAR_GAP)
    .align_y(Center)
    .height(CARD_NAME_LINE_HEIGHT);
    let game = block.name.clone();
    let game = responsive(move |bounds| {
        fitted_label(
            &game,
            bounds.width,
            GAME_SIZE,
            GAME_LINE_HEIGHT,
            FONT_SANS_SEMIBOLD,
            |theme: &Theme| theme.colors().text_primary,
        )
    });
    let lines = Column::new()
        .push(first)
        .push(container(game).width(Fill).height(GAME_LINE_HEIGHT))
        .push(clock_line(block.clock.clone()));
    let slot = block.icon.clone().unwrap_or(GameIconSlot::Glyph);
    let picture = slot.picture(&media.images).cloned();
    let body = row![
        // Not clipped: each line is already cut to its width with an ellipsis, and an accent
        // over a capital (`É`, `Å`) reaches 1 or 2 px above its tight line, into the card's
        // padding or the line above, where it is drawn whole.
        container(lines).width(Fill),
        game_icon::tile(&slot, picture.as_ref(), GameIconSize::Activity),
    ]
    .spacing(CARD_TILE_GAP)
    .align_y(Center)
    .height(CARD_TEXT_HEIGHT);
    let highlight = container(body)
        .padding(Padding {
            top: CARD_PADDING_Y,
            right: CARD_PADDING_X,
            bottom: CARD_PADDING_Y,
            left: CARD_PADDING_X,
        })
        .width(Fill)
        .height(CARD_HEIGHT)
        .style(move |theme: &Theme| container::Style {
            background: hovered.then(|| theme.colors().background_modifier_hover.into()),
            border: border::rounded(CARD_RADIUS),
            ..container::Style::default()
        });
    let card = container(highlight)
        .width(Fill)
        .height(CARD_HEIGHT)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary_alt.into()),
            border: border::rounded(CARD_RADIUS),
            ..container::Style::default()
        });
    let card = popout::trigger(card, move |bounds| Message::OpenProfile {
        user_id,
        guild_id,
        bounds,
    });
    keyed_hover(
        menus::trigger(
            card,
            menus::Target::User(UserMenuContext {
                user_id,
                guild_id,
                channel_id,
                message: None,
            }),
        ),
        user_id,
        |user| Message::Hover(Hovered::ActivityCard(user)),
        |user| Message::Unhover(Hovered::ActivityCard(user)),
    )
}

/// A member row's game line (§7.8): a muted controller glyph and the game's name in the custom
/// status line's size and `color`, cut with an ellipsis to the room it has (the whole name in
/// a tooltip when cut).
fn row_game_line<'a>(
    name: String,
    color: impl Fn(&Theme) -> iced::Color + Copy + 'a,
) -> Element<'a, Message> {
    use status_popout::{LINE_HEIGHT, LINE_SIZE};
    let glyph = svg(icons::svg(IconName::GameController))
        .width(ROW_GAME_GLYPH)
        .height(ROW_GAME_GLYPH)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(color(theme)),
        });
    let label = responsive(move |bounds| {
        fitted_label(
            &name,
            bounds.width,
            LINE_SIZE,
            LINE_HEIGHT,
            FONT_SANS_MEDIUM,
            color,
        )
    });
    row![
        glyph,
        container(label).width(Fill).height(LINE_HEIGHT).clip(true)
    ]
    .spacing(ROW_GAME_GLYPH_GAP)
    .align_y(Center)
    .height(LINE_HEIGHT)
    .into()
}

/// `name` cut with an ellipsis to `room` ([`fitted`]) at `size` in `font` on a `line_height`
/// line, in `color`; cut, with the whole name as its tooltip.
fn fitted_label<'a>(
    name: &str,
    room: f32,
    size: f32,
    line_height: f32,
    font: Font,
    color: impl Fn(&Theme) -> iced::Color + 'a,
) -> Element<'a, Message> {
    let shown = fitted(name, room, size, font);
    let cut = shown != name;
    let label = text(shown)
        .size(size)
        .line_height(Pixels(line_height))
        .font(font)
        .wrapping(Wrapping::None)
        .style(move |theme: &Theme| text::Style {
            color: Some(color(theme)),
        });
    if cut {
        tooltip_for(label, name, Position::Top).into()
    } else {
        label.into()
    }
}

/// `text` cut to `width` at `size` in `font` (`status_popout::ellipsize_in`), remembered per
/// text, width, size and font: the list is laid out again on every tick, and measuring shapes
/// the text. A few hundred entries at most (it starts over past that).
fn fitted(text: &str, width: f32, size: f32, font: Font) -> String {
    use std::cell::RefCell;
    use std::collections::HashMap;
    const MAX_ENTRIES: usize = 256;
    type Key = (String, u32, u32, Font);
    thread_local! {
        static FITTED: RefCell<HashMap<Key, String>> = RefCell::new(HashMap::new());
    }
    let key = (text.to_owned(), width.to_bits(), size.to_bits(), font);
    if let Some(shown) = FITTED.with(|fitted| fitted.borrow().get(&key).cloned()) {
        return shown;
    }
    let shown = status_popout::ellipsize_in(text, width.max(0.0), size, font);
    FITTED.with(|fitted| {
        let mut fitted = fitted.borrow_mut();
        if fitted.len() >= MAX_ENTRIES {
            fitted.clear();
        }
        fitted.insert(key, shown.clone());
    });
    shown
}

/// A card's third line: the green controller icon (`status-online`, the theme's success
/// colour) and, with a start, the running clock in the monospace face.
fn clock_line<'a>(clock: Option<String>) -> Element<'a, Message> {
    let green = |theme: &Theme| theme.colors().status_online;
    let icon = svg(icons::svg(IconName::GameController))
        .width(CLOCK_ICON)
        .height(CLOCK_ICON)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(green(theme)),
        });
    let clock = clock.map(|clock| {
        text(clock)
            .size(CLOCK_SIZE)
            .line_height(Pixels(CLOCK_LINE_HEIGHT))
            .font(FONT_MONO)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(green(theme)),
            })
    });
    row![icon]
        .push(clock)
        .spacing(CLOCK_ICON_GAP)
        .align_y(Center)
        .height(CLOCK_LINE_HEIGHT)
        .into()
}

/// The 32 px avatar (`MemberListItem.tsx:211-223`, `getGuildMemberDisplayAvatarURL`) with
/// its presence; it plays while the pointer is on it (`Avatar.tsx:124`) or anywhere on its
/// row (`media::State::is_row_hovered`).
fn avatar<'a>(member: &MemberModel, opacity: f32, media: &media::State) -> Element<'a, Message> {
    let offline = matches!(member.status, UserStatus::Offline | UserStatus::Invisible);
    let target = Hovered::Member(member.user_id);
    let source = media.member_avatar(&member.avatar, member.user_id);
    // The web app shows no dot for offline members.
    let presence = (!offline).then(|| member.status.clone());
    mouse_area(avatar::view_faded(
        source,
        AVATAR,
        presence,
        crate::theme::view_color(|colors| colors.background_secondary),
        opacity,
    ))
    .on_enter(Message::Hover(target))
    .on_exit(Message::Unhover(target))
    .into()
}

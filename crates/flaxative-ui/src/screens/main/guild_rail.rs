//! The guild rail: the DM button, the DMs with unread messages (#783), then one round icon
//! per guild, with the unread pill on the left edge, the mention badge on the icon's lower
//! corner and, while somebody is in one of the guild's voice channels (or in the DM's call),
//! the voice badge on its upper corner
//! (`fork:fluxer_app/src/features/app/components/layout/GuildsLayout.module.css`,
//! `sidebar_nav/VoiceBadge.tsx`, `GuildListItem.tsx:342`, `GuildListDMItem.tsx:197`).
//!
//! The badge is the original's: the screen share icon when somebody shares (Screen share spec
//! §10), else the camera when somebody has one on (Camera spec §10.3), else the speaker
//! (`SpeakerHighIcon`, #1579). Members merely online get no badge. The original's folders
//! (`GuildFolderItem.tsx:269`) wear it too; this rail has no folders.
//!
//! A right press on a guild opens its [`menus`] at the cursor (Daily use 29). The add button
//! after the guilds opens "Create or join a community" (Daily use 34b). A muted guild's
//! tooltip says "Muted" or "Muted until {datetime}" under its name, after the filled BellSlash
//! (`GuildListItemTooltip.tsx:216-229`, Daily use 30); its icon is not dimmed.
//!
//! With several accounts a group's label collapses and expands the group (#1576, a native
//! addition): a click or tap on it, or Enter or Space while it holds the keyboard focus
//! (Shift+Tab from the composer walks back to the labels), toggles; a chevron before the label shows which (▾ open, ▸ collapsed), and its tooltip
//! says what a press does ("Collapse", "Expand"). A collapsed group is its label and its DM
//! button, which carries the badge of everything the group hides
//! ([`RailGroup::collapse`](super::rail_model::RailGroup::collapse)).
//!
//! On a server that counts unread messages (unread counts spec §8, a Flaxative and fork
//! addition), a community that is not selected and whose number is known draws the **count
//! tab** in place of its pill ([`left_edge`]): the pill's white shape on the same edge, grown
//! to hold the number ("1" to "99", then "99+", [`count_tab_text`]), ringed in the rail's
//! colour over the icon. The mention badge stays as it is. The selected community keeps its
//! bar (spec §15 D7); the DM button and the DMs never take a number (D12).

use flaxative_i18n::{msg, t};
use iced::widget::tooltip::Position;
use iced::widget::{
    button, column, container, image, mouse_area, pin, scrollable, space, stack, svg, text,
};
use iced::{Center, ContentFit, Fill, Padding, Pixels, border};

use super::Message;
use super::media::{self, Animate, Hovered};
use super::menus::{self, Target};
use super::model::{GuildRailItem, HomeItem};
use super::rail_model::RailModel;
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme};
use crate::widgets::badge;
use crate::widgets::emoji::EmojiImages;
use crate::widgets::key_press::key_press;
use crate::widgets::tooltip::{name_tooltip_for, name_tooltip_with, tooltip_for};
use flaxative_core::AccountKey;
use flaxative_core::machine::AccountHealth;
use flaxative_core::selectors::{DmAvatar, DmRowModel, VoiceBadge};

/// `--guild-list-item-gap: 0.375rem`.
const ITEM_GAP: f32 = 6.0;
/// `.guildIconSelected { border-radius: 30% }`, of the icon's size.
const SELECTED_RADIUS_RATIO: f32 = 0.3;
/// `--guild-list-indicator-bar-width: 0.35rem`.
const INDICATOR_WIDTH: f32 = 5.6;
/// `resolveGuildListIndicatorHeight`: the bar next to the selected guild.
const INDICATOR_SELECTED_HEIGHT: f32 = 40.0;
/// `resolveGuildListIndicatorHeight`: the pill next to a guild with unread messages.
const INDICATOR_UNREAD_HEIGHT: f32 = 8.0;
/// The count tab (unread counts spec §8.1): 16 px high, at least 16 px wide, the text with 4
/// px on its left and 5 px on its right.
pub const COUNT_TAB_HEIGHT: f32 = 16.0;
pub const COUNT_TAB_MIN_WIDTH: f32 = 16.0;
const COUNT_TAB_PAD_LEFT: f32 = 4.0;
const COUNT_TAB_PAD_RIGHT: f32 = 5.0;
/// The count tab's text: 10 px, line height 10 px, semibold.
const COUNT_TAB_TEXT: f32 = 10.0;
/// The ring of the rail's colour above, below and to the right of the count tab.
const COUNT_TAB_RING: f32 = 2.0;
/// `--guild-list-divider-line-size: 0.125rem`.
const DIVIDER_HEIGHT: f32 = 2.0;
/// The divider under the DM button is as wide as two thirds of an item box.
const DIVIDER_WIDTH: f32 = 32.0;
/// The DM button's glyph, on the 44 px icon.
const HOME_GLYPH: f32 = 24.0;
/// `GUILD_ACRONYM_FONT_SIZES_PX` of the web app's `GuildAcronymUtils.ts`, by acronym length,
/// for its 48 px reference icon.
const ACRONYM_SIZES: [f32; 6] = [18.0, 18.0, 16.0, 14.0, 12.0, 10.0];
/// `GUILD_ACRONYM_REFERENCE_ICON_SIZE_PX`.
const ACRONYM_REFERENCE_ICON: f32 = 48.0;
/// The web app dims a guild that is unavailable.
const UNAVAILABLE_OPACITY: f32 = 0.5;
/// `.guildTooltipContainer { gap: 0.375rem }`.
const MUTED_GAP: f32 = 6.0;
/// `.guildMutedIcon { height: 0.875rem; width: 0.875rem }`, `.guildMutedInfo { gap: 0.375rem }`,
/// `.guildMutedText { font-size: 0.8125rem; font-weight: 400 }`.
const MUTED_ICON: f32 = 14.0;
const MUTED_TEXT: f32 = 13.0;
/// `.guildVoiceBadgeInner { height: 1.25rem; width: 1.25rem }`.
const VOICE_BADGE_SIZE: f32 = 20.0;
/// `.guildVoiceBadgeIcon { height: 0.75rem; width: 0.75rem }`.
const VOICE_BADGE_ICON: f32 = 12.0;
/// `.guildVoiceBadgeInner { box-shadow: 0 0 0 0.1875rem var(--guild-badge-surface) }`.
const VOICE_BADGE_RING: f32 = 3.0;
/// `.guildVoiceBadge { inset-inline-end: -0.25rem; top: -0.25rem }`, from the icon.
const VOICE_BADGE_INSET: f32 = 4.0;
/// The hole of the offline status dot, as the presence dot's (`StatusIndicator`): half the
/// dot.
const OFFLINE_HOLE: f32 = 8.0;
/// A group label's text (multi-instance spec §6.1): the rail's small caption, 11 px.
const LABEL_SIZE: f32 = 11.0;
const LABEL_LINE: f32 = 14.0;
/// The room a group label keeps from the rail's edges, and above it.
const LABEL_INSET: f32 = 6.0;
/// The tooltip of the add button at the end of a grouped rail (spec §6.3).
pub const ADD_ACCOUNT: &str = msg!("Add an account");
/// What a press on an open group's label does (#1576), its tooltip.
pub const COLLAPSE: &str = msg!("Collapse");
/// What a press on a collapsed group's label does (#1576), its tooltip.
pub const EXPAND: &str = msg!("Expand");
/// The chevron before a group's label (▾ open, ▸ collapsed), with this gap to the text.
const CHEVRON: f32 = 8.0;
const CHEVRON_GAP: f32 = 2.0;
/// The room a pressable label (chevron and text) keeps from the rail's sides: its focus
/// ring, drawn 2 px outside it, stays inside the rail.
const LABEL_SIDE: f32 = 3.0;
/// The corner of the label's focus ring.
const LABEL_RADIUS: f32 = 4.0;

/// The rail: `--layout-guild-list-width` wide, scrolling when the guilds do not fit. The
/// DMs with unread messages sit between the DM button and the divider, as the original's
/// `createGuildNavigationRows` puts them.
///
/// With several accounts (multi-instance spec §6.1, plan Task 20) the rail has one group per
/// account of `rail`, in its order: the group's label, then the same items as one account's
/// rail, the groups apart by the divider at full rail width, and the "Add an account" button
/// at the end. What is done in a group is wrapped in [`Message::InAccount`], the front
/// group's too (#1387): in a group not in front, the shell brings that account forward, then
/// does it there; in the front group it is the shown account's, unless the shell has just
/// asked for another account to come forward. With one account the rail is today's.
pub fn view<'a>(
    rail: &RailModel,
    media: &media::State,
    add_menu_open: bool,
    images: Option<&EmojiImages<'_>>,
    keys: bool,
) -> Element<'a, Message> {
    let layout = DARK.layout;
    let spacing = DARK.spacing;
    let grouped = rail.grouped();

    let mut items = column![].spacing(ITEM_GAP);
    for (index, group) in rail.groups.iter().enumerate() {
        if index > 0 {
            items = items.push(group_divider());
        }
        let in_account = grouped.then_some(group.key);
        let wrap = move |element: Element<'a, Message>| -> Element<'a, Message> {
            match in_account {
                Some(key) => element.map(move |message| Message::InAccount(key, Box::new(message))),
                None => element,
            }
        };
        if grouped && let Some((label, tooltip)) = &group.label {
            // A rejected group is its DM button alone already: nothing to collapse.
            let toggle = (group.health != AccountHealth::Rejected).then_some(Toggle {
                collapsed: group.collapsed,
                keys,
            });
            items = items.push(group_label(group.key, label, tooltip.as_deref(), toggle));
        }
        let mark = if grouped {
            HealthMark::of(group.health)
        } else {
            None
        };
        items = items.push(wrap(home_item(&group.home, mark)));
        if grouped && (group.health == AccountHealth::Rejected || group.collapsed) {
            continue;
        }
        items = group
            .rail_dms
            .iter()
            .fold(items, |items, dm| {
                items.push(wrap(dm_item(dm, media, group.front, images)))
            })
            .push(divider());
        items = group
            .guilds
            .iter()
            .fold(items, |items, guild| {
                items.push(wrap(guild_item(guild, media, group.front, images)))
            })
            .push(wrap(add_item(add_menu_open && group.front)));
    }
    if rail.add_button {
        items = items.push(group_divider()).push(add_account_item());
    }

    container(
        scrollable(
            container(items)
                // `.guildListScrollContainer { padding-top: --spacing-1; padding-bottom: --spacing-2 }`
                .padding(Padding {
                    top: spacing.s1,
                    bottom: spacing.s2,
                    ..Padding::ZERO
                })
                .width(Fill),
        )
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::hidden(),
        ))
        .height(Fill),
    )
    .width(layout.guild_list_width)
    .height(Fill)
    .style(crate::theme::palette::container::secondary)
    .into()
}

/// The divider under the DM button: two thirds of an item box wide.
fn divider<'a>() -> Element<'a, Message> {
    container(
        container(space())
            .width(DIVIDER_WIDTH)
            .height(DIVIDER_HEIGHT)
            .style(divider_style),
    )
    .center_x(Fill)
    .into()
}

/// The divider between two accounts' groups (spec §6.1): the rail's divider at full rail
/// width.
fn group_divider<'a>() -> Element<'a, Message> {
    container(space())
        .width(Fill)
        .height(DIVIDER_HEIGHT)
        .style(divider_style)
        .into()
}

fn divider_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(theme.colors().background_modifier_accent.into()),
        border: border::rounded(DIVIDER_HEIGHT / 2.0),
        ..container::Style::default()
    }
}

/// A group's label over its home button (spec §6.1): the instance's host or the username, in
/// the rail's small caption (`--text-primary-muted`), cut with an ellipsis to the rail's
/// width after the chevron; the tooltip names the host when the label is the username, and
/// the whole label when it is cut, over what a press does ([`COLLAPSE`], [`EXPAND`]).
///
/// The label is pressable (#1576): a click, or Enter or Space while it holds the keyboard
/// focus ([`label_id`]), sets the group `collapsed` or open. It is not wrapped in
/// [`Message::InAccount`]: collapsing a group does not bring its account to the front.
fn group_label<'a>(
    key: AccountKey,
    label: &str,
    tooltip: Option<&str>,
    toggle: Option<Toggle>,
) -> Element<'a, Message> {
    let muted = |theme: &Theme| theme.colors().text_primary_muted;
    let caption = |shown: String| {
        text(shown)
            .size(LABEL_SIZE)
            .line_height(Pixels(LABEL_LINE))
            .font(FONT_SANS_MEDIUM)
            .wrapping(text::Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(muted(theme)),
            })
    };
    let placed = |content: Element<'a, Message>| -> Element<'a, Message> {
        container(content)
            .center_x(Fill)
            .padding(Padding {
                top: LABEL_INSET / 2.0,
                ..Padding::ZERO
            })
            .into()
    };
    let Some(Toggle { collapsed, keys }) = toggle else {
        // Not pressable: the label alone, as before #1576.
        let shown = super::status_popout::ellipsize(
            label,
            DARK.layout.guild_list_width - 2.0 * LABEL_INSET,
            LABEL_SIZE,
        );
        let tip = name_tip(label, &shown, tooltip);
        let caption: Element<'a, Message> = caption(shown).into();
        return placed(match tip {
            Some(tip) => tooltip_for(caption, &tip, Position::Right).into(),
            None => caption,
        });
    };
    let room = DARK.layout.guild_list_width - 2.0 * LABEL_SIDE - CHEVRON - CHEVRON_GAP;
    let shown = super::status_popout::ellipsize(label, room, LABEL_SIZE);
    let tip = label_tooltip(label, &shown, tooltip, collapsed);
    let chevron = svg(icons::svg(if collapsed {
        IconName::CaretRight
    } else {
        IconName::CaretDown
    }))
    .width(CHEVRON)
    .height(CHEVRON)
    .style(move |theme: &Theme, _| svg::Style {
        color: Some(muted(theme)),
    });
    let caption = iced::widget::row![chevron, caption(shown)]
        .spacing(CHEVRON_GAP)
        .align_y(Center);
    let pressable = key_press(
        caption,
        Message::SetRailCollapsed {
            key,
            collapsed: !collapsed,
        },
        label_id(key),
        LABEL_RADIUS,
        keys,
    );
    placed(tooltip_for(pressable, &tip, Position::Right).into())
}

/// A group label that collapses and expands its group: whether it is `collapsed`, and
/// whether it takes keys (`keys`: nothing is open over the rail).
#[derive(Clone, Copy, Debug)]
struct Toggle {
    collapsed: bool,
    keys: bool,
}

/// The name part of a label's tooltip: the host when the label is the username, the whole
/// label when it is cut.
fn name_tip(label: &str, shown: &str, tooltip: Option<&str>) -> Option<String> {
    match (shown != label, tooltip) {
        (true, Some(host)) => Some(format!("{label} ({host})")),
        (true, None) => Some(label.to_owned()),
        (false, host) => host.map(str::to_owned),
    }
}

/// The tooltip of a group's label shown as `shown`: the host when the label is the username,
/// the whole label when it is cut, then what a press does.
fn label_tooltip(label: &str, shown: &str, tooltip: Option<&str>, collapsed: bool) -> String {
    let name = name_tip(label, shown, tooltip);
    let action = t(if collapsed { EXPAND } else { COLLAPSE });
    match name {
        Some(name) => format!("{name}\n{action}"),
        None => action.to_owned(),
    }
}

/// The keyboard focus id of account `key`'s group label (#1576).
#[must_use]
pub fn label_id(key: AccountKey) -> iced::widget::Id {
    crate::widgets::key_press::id(&format!("rail-group-label-{key}"))
}

/// The "Add an account" button at the end of a grouped rail (spec §6.1, §6.3): a rail
/// button with the PlusCircle glyph; the tooltip is its label.
fn add_account_item<'a>() -> Element<'a, Message> {
    let glyph = svg(icons::svg(IconName::PlusCircle))
        .width(HOME_GLYPH)
        .height(HOME_GLYPH)
        .style(|theme: &Theme, status| svg::Style {
            color: Some(match status {
                svg::Status::Hovered => theme.colors().brand_primary_fill,
                svg::Status::Idle => theme.colors().text_primary,
            }),
        });
    slot(
        icon_button(glyph.into(), false, 1.0, false).on_press(Message::AddAccount),
        t(ADD_ACCOUNT),
        None,
        LeftEdge::Nothing,
        0,
        None,
        None,
    )
}

/// The mark a group's home button wears for its account's state (spec §6.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HealthMark {
    /// The instance cannot be reached: the offline status dot.
    Offline,
    /// The token was rejected: the warning glyph.
    Warning,
}

impl HealthMark {
    fn of(health: AccountHealth) -> Option<HealthMark> {
        match health {
            AccountHealth::Unreachable => Some(HealthMark::Offline),
            AccountHealth::Rejected => Some(HealthMark::Warning),
            AccountHealth::Connecting | AccountHealth::Online => None,
        }
    }
}

fn home_item<'a>(home: &HomeItem, mark: Option<HealthMark>) -> Element<'a, Message> {
    let selected = home.selected;
    let glyph = svg(icons::svg(IconName::ChatTeardrop))
        .width(HOME_GLYPH)
        .height(HOME_GLYPH)
        .style(move |theme: &Theme, status| svg::Style {
            color: Some(match (selected, status) {
                (true, _) | (_, svg::Status::Hovered) => theme.colors().brand_primary_fill,
                (false, svg::Status::Idle) => theme.colors().text_primary,
            }),
        });
    let item = slot(
        icon_button(glyph.into(), selected, 1.0, false).on_press(Message::SelectGuild(None)),
        t(msg!("Direct Messages")),
        None,
        // The DM button never takes a number (unread counts spec §15 D12).
        left_edge(selected, home.unread, None),
        home.mentions,
        None,
        None,
    );
    match mark {
        Some(mark) => stack![item, health_badge(mark)].into(),
        None => item,
    }
}

/// A health mark over the home icon's upper right corner, where a guild's voice badge sits,
/// ringed in the rail's colour: the offline status dot (`--status-offline` with its hole) or
/// the warning glyph on `--status-danger`.
fn health_badge<'a>(mark: HealthMark) -> Element<'a, Message> {
    let disc: Element<'a, Message> = match mark {
        HealthMark::Offline => container(
            container(space())
                .width(OFFLINE_HOLE)
                .height(OFFLINE_HOLE)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_secondary.into()),
                    border: border::rounded(OFFLINE_HOLE / 2.0),
                    ..container::Style::default()
                }),
        )
        .center(VOICE_BADGE_SIZE)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().status_offline.into()),
            border: border::rounded(VOICE_BADGE_SIZE / 2.0),
            ..container::Style::default()
        })
        .into(),
        HealthMark::Warning => container(
            svg(icons::svg(IconName::Warning))
                .width(VOICE_BADGE_ICON)
                .height(VOICE_BADGE_ICON)
                .style(|_theme: &Theme, _| svg::Style {
                    color: Some(iced::Color::WHITE),
                }),
        )
        .center(VOICE_BADGE_SIZE)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().status_danger.into()),
            border: border::rounded(VOICE_BADGE_SIZE / 2.0),
            ..container::Style::default()
        })
        .into(),
    };
    corner_badge(disc)
}

/// Whether an item of the rail is drawn under the pointer: `target` is hovered, and the item
/// is in the front group. What is hovered is the shown account's view state, keyed by id
/// only; another account's item with the same id (the same guild seen by two accounts, a
/// DM between two of the user's accounts) is not the one under the pointer (review of PR
/// #1383).
fn shows_hover(media: &media::State, target: Hovered, front: bool) -> bool {
    front && media.is_hovered(target)
}

/// A guild: its icon (`getGuildIconURL`, 160 px, `background-size: cover`) once loaded,
/// else (no icon, loading, failed) its acronym. The icon plays while the item is hovered
/// (`UseGuildListItemInteraction.tsx:66-85`); its corners follow the button's.
fn guild_item<'a>(
    guild: &GuildRailItem,
    media: &media::State,
    front: bool,
    images: Option<&EmojiImages<'_>>,
) -> Element<'a, Message> {
    let layout = DARK.layout;
    let target = Hovered::Guild(guild.id);
    let hovered = shows_hover(media, target, front);
    let opacity = if guild.unavailable {
        UNAVAILABLE_OPACITY
    } else {
        1.0
    };
    let picture = guild
        .icon
        .as_ref()
        .and_then(|icon| media.image(icon, Animate::hovered_if(hovered)));
    let has_picture = picture.is_some();
    let content: Element<'a, Message> = match picture {
        Some(handle) => {
            let size = layout.guild_icon;
            let radius = if guild.selected || hovered {
                size * SELECTED_RADIUS_RATIO
            } else {
                size / 2.0
            };
            image(handle)
                .width(size)
                .height(size)
                .content_fit(ContentFit::Cover)
                .border_radius(radius)
                .opacity(opacity)
                .into()
        }
        None => acronym_label(guild),
    };
    let item = slot(
        icon_button(content, guild.selected, opacity, has_picture)
            .on_press(Message::SelectGuild(Some(guild.id))),
        &guild.name,
        images,
        left_edge(guild.selected, guild.unread, guild.unread_count),
        guild.mentions,
        guild.voice,
        guild.muted.as_deref(),
    );
    menus::trigger(
        mouse_area(item)
            .on_enter(Message::Hover(target))
            .on_exit(Message::Unhover(target))
            .into(),
        Target::Guild(guild.id),
    )
}

/// A DM or group DM with unread messages (`GuildListDMItem.tsx`, #783): its 44 px picture
/// (the other user's avatar without the presence dot, the group's icon or avatar cluster),
/// the unread pill, the mention badge, its name as the tooltip. A muted one is drawn at half
/// opacity (`GuildListDMItem.module.css` `.muted { opacity: 0.5 }`). A click opens the
/// conversation (`NavigationCommands.selectChannel(ME, id)`), a right press its DM or group
/// menu, as on its DM list row. An avatar's corners go to 30 % under the pointer, as a
/// guild icon's do.
fn dm_item<'a>(
    dm: &DmRowModel,
    media: &media::State,
    front: bool,
    images: Option<&EmojiImages<'_>>,
) -> Element<'a, Message> {
    let size = DARK.layout.guild_icon;
    let target = Hovered::RailDm(dm.channel_id);
    let hovered = shows_hover(media, target, front);
    let radius = if hovered {
        size * SELECTED_RADIUS_RATIO
    } else {
        size / 2.0
    };
    let rounded = |handle: image::Handle| -> Element<'a, Message> {
        image(handle)
            .width(size)
            .height(size)
            .content_fit(ContentFit::Cover)
            .border_radius(radius)
            .into()
    };
    let picture: Element<'a, Message> = match &dm.avatar {
        DmAvatar::User(avatar) => match media.avatar(avatar, Animate::hovered_if(hovered)) {
            crate::widgets::avatar::Source::Image(handle) => rounded(handle),
            crate::widgets::avatar::Source::Default(index) => {
                rounded(crate::widgets::avatar::default_avatar(index))
            }
            source @ crate::widgets::avatar::Source::Placeholder => {
                crate::widgets::avatar::view(source, size, None)
            }
        },
        avatar => super::dms::picture(
            dm.channel_id,
            avatar,
            None,
            size,
            crate::theme::view_color(|colors| colors.background_secondary),
            media,
            Animate::No,
        ),
    };
    // Half opacity: the rail's colour at 50 % over the picture.
    let veil = dm.muted.then(|| {
        container(space())
            .width(size)
            .height(size)
            .style(move |theme: &Theme| container::Style {
                background: Some(theme.colors().background_secondary.scale_alpha(0.5).into()),
                border: border::rounded(radius),
                ..container::Style::default()
            })
    });
    let content = stack![picture].push(veil).into();
    let item = slot(
        icon_button(content, false, 1.0, true).on_press(Message::SelectChannel(dm.channel_id)),
        &dm.name,
        images,
        left_edge(false, dm.unread, None),
        dm.mention_count,
        dm.voice,
        None,
    );
    menus::trigger(
        mouse_area(item)
            .on_enter(Message::Hover(target))
            .on_exit(Message::Unhover(target))
            .into(),
        menus::dm::target(dm.channel_id),
    )
}

/// The add button after the guilds (`AddGuildButton.tsx`, Daily use 34b): a click opens
/// "Create or join a community" on its landing view, a right press its menu at the cursor;
/// the tooltip is its label. While the menu is open the button keeps its hover look.
fn add_item<'a>(menu_open: bool) -> Element<'a, Message> {
    use super::modals::add_guild;
    let wrap = Message::AddGuild;
    let button = add_guild::rail_button(wrap(add_guild::Message::Open), menu_open);
    let tip = tooltip_for(button, t(add_guild::TOOLTIP), Position::Right);
    super::message_actions::row_input(
        container(tip)
            .center_x(Fill)
            .center_y(DARK.layout.guild_item_box)
            .into(),
        move |position| wrap(add_guild::Message::OpenMenu(position)),
        None,
    )
}

/// The icon of a voice badge (`getVoiceBadgeIcon`, all `weight="fill"`).
fn voice_badge_icon(badge: VoiceBadge) -> IconName {
    match badge {
        // `activity = 'screenshare'`: `MonitorPlayIcon`.
        VoiceBadge::ScreenShare => IconName::MonitorPlay,
        // `activity = 'video'`: `VideoCameraIcon`.
        VoiceBadge::Video => IconName::VideoCamera,
        // `activity = 'voice'`: `SpeakerHighIcon`.
        VoiceBadge::Voice => IconName::SpeakerHigh,
    }
}

/// The green disc with the badge's icon (`VoiceBadge`), ringed in the rail's colour, over
/// the icon's upper right corner; it reaches out of the item's box, into the gap above it.
fn voice_badge<'a>(badge: VoiceBadge) -> Element<'a, Message> {
    let glyph = svg(icons::svg(voice_badge_icon(badge)))
        .width(VOICE_BADGE_ICON)
        .height(VOICE_BADGE_ICON)
        .style(|_theme: &Theme, _| svg::Style {
            // `.guildVoiceBadgeInner { color: white }`
            color: Some(iced::Color::WHITE),
        });
    let disc = container(glyph)
        .center(VOICE_BADGE_SIZE)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().status_online.into()),
            border: border::rounded(VOICE_BADGE_SIZE / 2.0),
            ..container::Style::default()
        });
    corner_badge(disc.into())
}

/// `disc` ringed in the rail's colour, over the icon's upper right corner; it reaches out of
/// the item's box, into the gap above it.
fn corner_badge<'a>(disc: Element<'a, Message>) -> Element<'a, Message> {
    let layout = DARK.layout;
    let ringed = container(disc)
        .padding(VOICE_BADGE_RING)
        .style(|theme: &Theme| container::Style {
            // `--guild-badge-surface: var(--background-secondary)`, the rail's colour.
            background: Some(theme.colors().background_secondary.into()),
            border: border::rounded(VOICE_BADGE_SIZE / 2.0 + VOICE_BADGE_RING),
            ..container::Style::default()
        });
    // The icon is centred in the item's box.
    let icon_right = (layout.guild_list_width + layout.guild_icon) / 2.0;
    let icon_top = (layout.guild_item_box - layout.guild_icon) / 2.0;
    pin(ringed)
        .x(icon_right + VOICE_BADGE_INSET - VOICE_BADGE_SIZE - VOICE_BADGE_RING)
        .y(icon_top - VOICE_BADGE_INSET - VOICE_BADGE_RING)
        .into()
}

fn acronym_label<'a>(guild: &GuildRailItem) -> Element<'a, Message> {
    let layout = DARK.layout;
    let length = guild.acronym.chars().count().clamp(1, ACRONYM_SIZES.len());
    let size = ACRONYM_SIZES[length - 1] / ACRONYM_REFERENCE_ICON * layout.guild_icon;
    text(guild.acronym.clone())
        .size(size)
        .line_height(Pixels(size))
        .font(FONT_SANS_MEDIUM)
        .align_x(Center)
        .align_y(Center)
        .into()
}

/// The round 44 px button of a rail item: `--guilds-layout-item-bg` until it is hovered or
/// selected, then `--brand-primary` with the corners at 30 %. Under an icon picture there is
/// no fill (the picture is the background).
fn icon_button<'a>(
    content: Element<'a, Message>,
    selected: bool,
    opacity: f32,
    picture: bool,
) -> button::Button<'a, Message, Theme> {
    let size = DARK.layout.guild_icon;
    button(container(content).center(Fill))
        .width(size)
        .height(size)
        .padding(0)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let active =
                selected || matches!(status, button::Status::Hovered | button::Status::Pressed);
            let (background, text_color, radius) = if active {
                (
                    colors.brand_primary,
                    colors.brand_primary_fill,
                    size * SELECTED_RADIUS_RATIO,
                )
            } else {
                (
                    // `globals.css:351`: lighter in the light theme.
                    crate::theme::palette::guild_item(theme),
                    colors.text_primary,
                    size / 2.0,
                )
            };
            button::Style {
                background: (!picture).then(|| background.scale_alpha(opacity).into()),
                text_color: text_color.scale_alpha(opacity),
                border: border::rounded(radius),
                ..button::Style::default()
            }
        })
}

/// What a rail item draws on the rail's left edge (unread counts spec §8.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftEdge {
    /// The 40 px bar of the selected item.
    Bar,
    /// The count tab with this many unread messages (at least 1; 100 and more read "99+").
    Count(u32),
    /// The 8 px pill of an item with unread messages.
    Pill,
    /// Nothing: read, or muted.
    Nothing,
}

/// The left edge of a rail item (unread counts spec §8.3): the bar when it is `selected`
/// (whatever its count, §15 D7); else the count tab when its number is known and at least
/// 1; else the pill when it is `unread`; else nothing. The DM button and the DMs pass no
/// `count`.
#[must_use]
pub fn left_edge(selected: bool, unread: bool, count: Option<u32>) -> LeftEdge {
    match count {
        _ if selected => LeftEdge::Bar,
        Some(n) if n > 0 => LeftEdge::Count(n),
        _ if unread => LeftEdge::Pill,
        _ => LeftEdge::Nothing,
    }
}

/// The count tab's text (unread counts spec §8.1, D6): the number from 1 to 99, "99+" from
/// 100 on.
#[must_use]
pub fn count_tab_text(count: u32) -> String {
    badge::format_count(count.min(100))
}

/// The count tab's width for `text` (spec §8.1): the text's advance with 4 px on its left
/// and 5 px on its right, whole pixels, at least [`COUNT_TAB_MIN_WIDTH`]; the ring is
/// outside it.
#[must_use]
pub fn count_tab_width(text: &str) -> f32 {
    let advance =
        crate::widgets::inline_flow::measure_text(text, FONT_SANS_SEMIBOLD, COUNT_TAB_TEXT);
    (advance + COUNT_TAB_PAD_LEFT + COUNT_TAB_PAD_RIGHT)
        .ceil()
        .max(COUNT_TAB_MIN_WIDTH)
}

/// The count tab for `count` unread messages (unread counts spec §8.1): flush with the
/// rail's left edge and centred on the slot's `height`, as the pill; square on the left,
/// fully rounded on the right; `--text-primary` (the pill's white) with the number in the
/// rail's colour, ringed in the rail's colour above, below and to the right so it reads
/// where it overlaps the icon. It is not a button: a click goes to the icon.
fn count_tab<'a>(count: u32, height: f32) -> Element<'a, Message> {
    let shown = count_tab_text(count);
    let width = count_tab_width(&shown);
    let label = text(shown)
        .size(COUNT_TAB_TEXT)
        .line_height(Pixels(COUNT_TAB_TEXT))
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(text::Wrapping::None)
        .align_x(Center)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().background_secondary),
        });
    let tab = container(label)
        .width(width)
        .height(COUNT_TAB_HEIGHT)
        .padding(Padding {
            left: COUNT_TAB_PAD_LEFT,
            right: COUNT_TAB_PAD_RIGHT,
            ..Padding::ZERO
        })
        .align_x(Center)
        .align_y(Center)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().text_primary.into()),
            border: border::rounded(border::right(COUNT_TAB_HEIGHT / 2.0)),
            ..container::Style::default()
        });
    let ringed = container(tab)
        .padding(Padding {
            top: COUNT_TAB_RING,
            right: COUNT_TAB_RING,
            bottom: COUNT_TAB_RING,
            left: 0.0,
        })
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            border: border::rounded(border::right(COUNT_TAB_HEIGHT / 2.0 + COUNT_TAB_RING)),
            ..container::Style::default()
        });
    container(ringed).center_y(height).into()
}

/// The bar or the pill on the left edge, `bar_height` high, centred on the slot's `height`.
fn edge_bar<'a>(bar_height: f32, height: f32) -> Element<'a, Message> {
    container(
        container(space())
            .width(INDICATOR_WIDTH)
            .height(bar_height)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().text_primary.into()),
                // `border-radius: 0 var(--radius-full) var(--radius-full) 0`
                border: border::rounded(border::right(INDICATOR_WIDTH)),
                ..container::Style::default()
            }),
    )
    .center_y(height)
    .into()
}

/// One `--guild-list-item-box-size` high row of the rail: the button in the middle with its
/// tooltip, the `edge` on the left edge (the bar, the count tab, the pill or nothing), the
/// mention badge on the icon's lower right, the voice badge `voice` on its upper right. A
/// `muted` guild's tooltip has the filled BellSlash and "Muted" / "Muted until {datetime}"
/// under the name.
fn slot<'a>(
    icon: button::Button<'a, Message, Theme>,
    name: &str,
    images: Option<&EmojiImages<'_>>,
    edge: LeftEdge,
    mentions: u32,
    voice: Option<VoiceBadge>,
    muted: Option<&str>,
) -> Element<'a, Message> {
    let layout = DARK.layout;
    let height = layout.guild_item_box;

    let indicator = match edge {
        LeftEdge::Bar => Some(edge_bar(INDICATOR_SELECTED_HEIGHT, height)),
        LeftEdge::Count(count) => Some(count_tab(count, height)),
        LeftEdge::Pill => Some(edge_bar(INDICATOR_UNREAD_HEIGHT, height)),
        LeftEdge::Nothing => None,
    };

    // `.guildBadge { inset-inline-end: -0.25rem; bottom: -0.25rem }` from the icon, which is
    // centred in the rail; the box is only 2 px taller than the icon on each side.
    let badge_inset = (layout.guild_list_width - layout.guild_icon) / 2.0 - 4.0;
    let badge = (mentions > 0).then(|| {
        container(badge::mention(mentions))
            .align_right(Fill)
            .align_bottom(height)
            .padding(Padding {
                right: badge_inset,
                ..Padding::ZERO
            })
    });

    let tip: Element<'a, Message> = match muted {
        Some(muted) => {
            // A name's emoji as images (#655).
            name_tooltip_with(
                icon,
                name,
                images,
                muted_line(muted),
                MUTED_GAP,
                Position::Right,
            )
            .into()
        }
        None => name_tooltip_for(icon, name, images, Position::Right).into(),
    };
    stack![container(tip).center_x(Fill).center_y(height)]
        .push(indicator)
        .push(badge)
        .push(voice.map(voice_badge))
        .width(Fill)
        .height(height)
        .into()
}

/// The tooltip's mute line (`.guildMutedInfo`): the filled BellSlash and `muted`, both
/// `--text-primary-muted`.
fn muted_line<'a>(muted: &str) -> Element<'a, Message> {
    iced::widget::row![
        svg(icons::svg(IconName::BellSlash))
            .width(MUTED_ICON)
            .height(MUTED_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
        text(muted.to_owned())
            .size(MUTED_TEXT)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    ]
    .spacing(MUTED_GAP)
    .align_y(Center)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fluxer_proto::Snowflake;

    /// #1576: the label's tooltip ends with what a press does.
    #[test]
    fn label_tooltip_says_collapse_or_expand() {
        assert_eq!(
            label_tooltip("a.example", "a.example", None, false),
            COLLAPSE
        );
        assert_eq!(label_tooltip("a.example", "a.example", None, true), EXPAND);
        assert_eq!(
            label_tooltip("dora", "dora", Some("fluxer.example"), false),
            "fluxer.example\nCollapse"
        );
        assert_eq!(
            label_tooltip("elsewhere.example", "elsew…", None, true),
            "elsewhere.example\nExpand"
        );
        assert_eq!(
            label_tooltip("charlie-long", "charl…", Some("fluxer.example"), false),
            "charlie-long (fluxer.example)\nCollapse"
        );
    }

    /// #1579: each badge kind has the original's icon, the speaker for plain voice.
    #[test]
    fn voice_badge_icons_are_the_originals() {
        assert_eq!(
            voice_badge_icon(VoiceBadge::ScreenShare),
            IconName::MonitorPlay
        );
        assert_eq!(voice_badge_icon(VoiceBadge::Video), IconName::VideoCamera);
        assert_eq!(voice_badge_icon(VoiceBadge::Voice), IconName::SpeakerHigh);
    }

    /// Hovering an item of the front group does not draw the item with the same id in
    /// another group as hovered (review of PR #1383).
    #[test]
    fn only_the_front_groups_item_shows_the_hover() {
        let mut media = media::State::default();
        let guild = Hovered::Guild(Snowflake(7));
        let dm = Hovered::RailDm(Snowflake(8));
        media.hover(guild);
        assert!(shows_hover(&media, guild, true));
        assert!(!shows_hover(&media, guild, false));
        assert!(!shows_hover(&media, dm, true));
        media.hover(dm);
        assert!(shows_hover(&media, dm, true));
        assert!(!shows_hover(&media, dm, false));
    }
}

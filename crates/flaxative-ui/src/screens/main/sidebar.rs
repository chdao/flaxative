//! The channel sidebar: the guild's name, its channel tree (or the DM list, [`dms`]) and the user
//! area (`fork:fluxer_app/src/features/app/components/layout/{GuildHeader,ChannelItem}.module.css`).
//!
//! Under a voice channel are the people in it ([`voice_participants`]). Clicking a voice
//! channel joins it; clicking the one the user is in opens it, as in the web app. A click on
//! a category collapses it (`ChannelListContent.tsx`): only its selected, unread and
//! connected channels stay, and the people in its voice channels become a row of avatars.
//! Under a text channel are its open and joined threads ([`threads::sidebar_view`]).
//! What is collapsed is the user's guild settings' (the category override's `collapsed`,
//! [`notif_settings::is_collapsed`]); a click emits `UserAction::ToggleCategory`.
//! A right press on a guild channel's row, a category header or the guild's name opens its
//! [`menus`] at the cursor (Daily use 29); one on the rest of the channel list opens the
//! channel list's menu (`ChannelListContextMenu.tsx`, #663). A category the user may manage
//! channels in shows a "+" while hovered, which opens "Create channel" under it
//! (`ChannelItem.tsx` `.createChannelButton`, #663). A channel or category muted by its own override
//! is drawn at half opacity (`.channelItemMutedState`, Daily use 30); the store leaves out
//! the muted channels of a guild that hides them.
//!
//! Drag to reorder (Server administration 32, spec §3.8): when the store says a row of the
//! list can be dragged ([`reorder::draggable`]: MANAGE_CHANNELS), the channel list is drawn
//! through [`widgets::reorder`](crate::widgets::reorder) instead of a plain column, pixel for
//! pixel the same at rest. The targets are the original's (`ChannelItem.tsx`,
//! `ChannelReorderStateMachine.ts` `selectChannelReorderResolution`): a channel row takes a
//! drop before or after it; a category header takes a channel before it (its top quarter)
//! or into it (the rest: the original's lower half is `inside`), and a category before or
//! after it; the strip above the first category (the top `NullSpaceDropIndicator`, here the
//! list's top padding) takes a channel or a category out of any category, first. Thread
//! rows and the avatars of a collapsed category are neither dragged nor targets. What the
//! store refuses ([`drop_accepted`]: a category among a category's channels, a text channel
//! among voice channels, …) shows nothing and drops nothing. A drop
//! emits [`Message::MoveChannel`]. The original does not expand a collapsed category hovered
//! during a drag (`ChannelListContent.tsx` has no timer), so neither does this list; the
//! trailing drop zone under the last category has no move in the store and refuses drops.
//!
//! Drag a voice participant onto another voice channel (#1555; `VoiceParticipantItem.tsx`,
//! `ChannelItem.tsx:346-370`): each participant is a row of the list, dragged where the
//! viewer holds MOVE_MEMBERS ([`participant_menu::can_drag`]). While one is dragged only
//! the voice channels "Move to…" lists take it, onto them, highlighted as a category taking
//! a channel (`.channelItemOver`); the rest, its own channel among them, shows nothing. A
//! drop emits [`Message::DropParticipant`], the move "Move to…" sends.

use flaxative_core::admin::{ChannelMove, MoveTarget, reorder};
use flaxative_core::selectors::drop_accepted;
use flaxative_core::{App, channel_create, notif_settings};
use fluxer_proto::Snowflake;
use iced::widget::{
    Column, button, column, container, image, mouse_area, row, rule, scrollable, space, stack, svg,
    text,
};
use iced::{Center, Color, ContentFit, Fill, Padding, border, gradient};

use super::Message;
use super::media::{self, Hovered};
use super::menus::{self, Target};
use super::modals::channel_create::Message as CreateMessage;
use super::model::{ChannelItem, SidebarModel, SidebarSectionModel, UserAreaModel};
use super::participant_menu;
use super::voice_participants::{self, VoiceChannelModel};
use super::{dms, threads, user_area, voice_details, voice_panel};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::badge;
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;
use crate::widgets::reorder::{self as drag, Accepts, Drop, DropTarget};
use flaxative_core::selectors::sidebar::ChannelIcon;

/// `.guildName`: the body size, `font-weight: 600; line-height: 1.25rem`.
const TITLE_SIZE: f32 = 16.0;
/// `.channelItemLabel { font-size: 1rem; line-height: 1.25rem }`.
const LABEL_SIZE: f32 = 16.0;
const LABEL_LINE_HEIGHT: f32 = 20.0;
/// `.channelItemIcon { height: 1.25rem; width: 1.25rem }`.
const ICON_SIZE: f32 = 20.0;
/// `.channelItemMutedState { opacity: 0.5 }` (`ChannelItem.module.css:272`).
const MUTED_OPACITY: f32 = 0.5;
/// `.channelItemCore { border-radius: 0.375rem }`.
const ROW_RADIUS: f32 = 6.0;
/// `.channelItemCore { margin-inline-start: 0.5rem }`; the scroller keeps the same on the right.
const ROW_MARGIN: f32 = 8.0;
/// `.channelItemCore { padding: 0.375rem 0.5rem; gap: 0.375rem }`.
const ROW_PADDING: Padding = Padding {
    top: 6.0,
    right: 8.0,
    bottom: 6.0,
    left: 8.0,
};
const ROW_GAP: f32 = 6.0;
/// `.channelReorderTarget { padding-top: 0.0625rem }`: the space between two rows.
const ROW_SPACING: f32 = 1.0;
/// `.unreadIndicator { height: 0.5rem; width: 0.5rem; inset-inline-start: -0.25rem }`: half
/// of the 8 px pill shows at the sidebar's left edge.
const UNREAD_PILL_HEIGHT: f32 = 8.0;
const UNREAD_PILL_WIDTH: f32 = 4.0;
/// The category label: `font-weight: 600; font-size: 0.875rem; line-height: 1.25rem`.
const CATEGORY_SIZE: f32 = 14.0;
/// The category caret: `height: 0.75rem`.
const CATEGORY_CARET: f32 = 12.0;
/// `.createChannelButton`, `.createChannelIcon { height: 1rem; width: 1rem }`.
const CREATE_ICON: f32 = 16.0;
/// `.channelCategoryReorderTarget` and the category row's own padding.
const CATEGORY_PADDING: Padding = Padding {
    top: 16.0,
    right: 8.0,
    bottom: 6.0,
    left: 8.0,
};
/// How far the connection details float above the voice panel (`offsetMainAxis={16}`).
const DETAILS_OFFSET: f32 = 16.0;
/// `GUILD_BANNER_MAX_VIEWPORT_HEIGHT_FRACTION`: the banner is at most 30 % of the window high
/// (`GuildBannerCollapse.ts`), the detached one too (`GuildDetachedBanner.tsx`).
const BANNER_MAX_VIEWPORT_FRACTION: f32 = 0.3;
/// `GUILD_BANNER_HEADER_GLASS_MAX_OPACITY` and `_DISTANCE`: the frosted header fades in to
/// 0.72 over the first 16 px of scrolling.
const BANNER_GLASS_MAX_OPACITY: f32 = 0.72;
const BANNER_GLASS_DISTANCE: f32 = 16.0;
/// `DEFAULT_BANNER_HEIGHT` of a detached banner whose size is not known.
const DETACHED_BANNER_DEFAULT_HEIGHT: f32 = 240.0;
/// `.bannerGradient { height: 2.5rem; linear-gradient(to bottom, rgba(0,0,0,.3), transparent) }`
/// (`GuildHeader.module.css:74-82`).
const BANNER_GRADIENT_HEIGHT: f32 = 40.0;
const BANNER_GRADIENT_ALPHA: f32 = 0.3;

/// The integrated banner's height and how far the list scrolls before it is gone
/// (`resolveGuildBannerGeometry`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BannerGeometry {
    /// `width / aspect`, at most 30 % of the window, at least the header's height.
    pub height: f32,
    /// The height less the header's: the spacer at the top of the channel list.
    pub collapse: f32,
}

/// [`BannerGeometry`] of a banner `width` wide at `aspect` (width / height) under a header
/// `header` high, in a window `viewport` high when known.
#[must_use]
pub fn banner_geometry(
    width: f32,
    viewport: Option<f32>,
    header: f32,
    aspect: f32,
) -> BannerGeometry {
    if width <= 0.0 || aspect <= 0.0 || !aspect.is_finite() {
        return BannerGeometry {
            height: header,
            collapse: 0.0,
        };
    }
    let cap = viewport
        .filter(|height| *height > 0.0)
        .map_or(f32::INFINITY, |height| {
            height * BANNER_MAX_VIEWPORT_FRACTION
        });
    let height = (width / aspect).min(cap).max(header);
    BannerGeometry {
        height,
        collapse: (height - header).max(0.0),
    }
}

/// `resolveGuildBannerCollapseProgress`: 0 at the top, 1 once the list is scrolled past the
/// collapse distance.
#[must_use]
pub fn banner_collapse_progress(scroll: f32, collapse: f32) -> f32 {
    if collapse <= 0.0 {
        return 0.0;
    }
    (scroll / collapse).clamp(0.0, 1.0)
}

/// `resolveGuildBannerHeaderGlassOpacity`: the frosted header's opacity, up to 0.72 over the
/// first 16 px.
#[must_use]
pub fn banner_glass_opacity(scroll: f32) -> f32 {
    if scroll <= 0.0 {
        return 0.0;
    }
    (scroll / BANNER_GLASS_DISTANCE * BANNER_GLASS_MAX_OPACITY).min(BANNER_GLASS_MAX_OPACITY)
}

/// Whether the integrated banner is scrolled away (`collapsed`): its animation stops.
#[must_use]
pub fn banner_collapsed(
    sidebar: &SidebarModel,
    state: &State,
    guild: Option<Snowflake>,
    viewport: Option<f32>,
) -> bool {
    let Some(aspect) = sidebar
        .banner_layout
        .aspect
        .filter(|_| !sidebar.banner_layout.detached)
    else {
        return false;
    };
    let geometry = banner_geometry(
        f32::from(sidebar.width),
        viewport,
        DARK.layout.header_height,
        aspect,
    );
    geometry.collapse > 0.0
        && banner_collapse_progress(state.scroll_of(guild), geometry.collapse) >= 1.0
}

/// The sidebar's view state: it lives in the window, not in the store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// Whose devices are shown under the voice channels.
    pub voice: voice_participants::State,
    /// The voice connection details are open.
    voice_details: bool,
    /// How far the channel list of this guild is scrolled, for the banner (#208).
    scroll: Option<(Option<Snowflake>, OrderedOffset)>,
}

/// A scroll offset that is `Eq` (never NaN: the scrollable reports finite offsets).
#[derive(Clone, Copy, Debug, PartialEq)]
struct OrderedOffset(f32);

impl Eq for OrderedOffset {}

impl State {
    /// Whether the voice connection details are open.
    #[must_use]
    pub fn voice_details_open(&self) -> bool {
        self.voice_details
    }

    /// Opens the voice connection details, or closes them again.
    pub fn toggle_voice_details(&mut self) {
        self.voice_details = !self.voice_details;
    }

    /// The channel list of `guild` is scrolled `offset` down.
    pub fn scrolled(&mut self, guild: Option<Snowflake>, offset: f32) {
        let offset = if offset.is_finite() {
            offset.max(0.0)
        } else {
            0.0
        };
        self.scroll = Some((guild, OrderedOffset(offset)));
    }

    /// How far the channel list of `guild` is scrolled; 0 for a list not scrolled since it
    /// opened (another guild's offset does not count).
    #[must_use]
    pub fn scroll_of(&self, guild: Option<Snowflake>) -> f32 {
        match self.scroll {
            Some((of, offset)) if of == guild => offset.0,
            _ => 0.0,
        }
    }
}

/// The sidebar; its width is the caller's (the resizable split's first pane). Who is in the
/// voice channels, and the voice connection of the user area, are read from `app`;
/// `now_unix_ms` is the window's clock, for how long the call has lasted. `call_elsewhere`
/// is the panel of a call on another account ([`voice_panel::elsewhere`]), drawn when `app`
/// has none of its own. `menu_channel` is the channel whose context menu is open, if any;
/// `friends_shown`: the friends page shows, so "Friends" is the DM list's selected row, not
/// the DM it covers (#633).
#[expect(
    clippy::too_many_arguments,
    reason = "the sidebar's parts of the screen's state, borrowed"
)]
pub fn view<'a>(
    sidebar: &SidebarModel,
    user: &UserAreaModel,
    app: &'a App,
    state: &State,
    media: &media::State,
    now_unix_ms: Option<i64>,
    soundboard_open: bool,
    call_elsewhere: Option<&voice_panel::VoicePanelModel>,
    menu_channel: Option<Snowflake>,
    friends_shown: bool,
) -> Element<'a, Message> {
    let layout = DARK.layout;
    let spacing = DARK.spacing;

    let names = media::name_images(app, media);
    // With a banner, the header lies over its top (`GuildHeader.tsx:91-132`), the name white
    // on it in the light theme (`.guildNameWithBanner`, `palette::guild_name`).
    let guild_id = app.ui.selected_guild;
    let viewport = media.window_height;
    let layout_of = sidebar.banner_layout;
    let collapsed = banner_collapsed(sidebar, state, guild_id, viewport);
    // The animation stops once the banner is scrolled away (#208).
    let animate = if collapsed {
        media::Animate::No
    } else {
        media::banner_animates(app, media)
    };
    let banner_picture = sidebar
        .banner
        .as_ref()
        .filter(|_| sidebar.dms.is_none())
        .and_then(|banner| media.image(banner, animate));
    // The integrated banner (under the header, collapsing) or the detached one (#208).
    let (integrated, detached) = match (banner_picture, layout_of.detached) {
        (Some(handle), false) => (Some(handle), None),
        (Some(handle), true) => (None, Some(handle)),
        (None, _) => (None, None),
    };
    let scroll = state.scroll_of(guild_id);
    let geometry = integrated.as_ref().map(|_| {
        banner_geometry(
            f32::from(sidebar.width),
            viewport,
            layout.header_height,
            layout_of
                .aspect
                .unwrap_or(super::model::BANNER_DEFAULT_ASPECT),
        )
    });
    let collapse = geometry.map_or(0.0, |geometry| geometry.collapse);
    let glass = if collapse > 0.0 {
        banner_glass_opacity(scroll)
    } else {
        0.0
    };
    // `onBanner`: white on the banner until the header is frosted.
    let on_banner = integrated.is_some() && glass < BANNER_GLASS_MAX_OPACITY;
    let title = container(
        emoji_text::name(&sidebar.title, names.as_ref())
            .size(TITLE_SIZE)
            .line_height(LABEL_LINE_HEIGHT)
            .font(FONT_SANS_SEMIBOLD)
            .style(move |theme: &Theme| text::Style {
                color: Some(palette::guild_name(theme, on_banner)),
            }),
    )
    // `.headerContent { height: --layout-header-height; padding: 0 --spacing-4 }`, less the
    // 1 px border under it.
    .height(layout.header_height - 1.0)
    .width(Fill)
    .center_y(layout.header_height - 1.0)
    .padding(Padding {
        left: spacing.s4,
        right: spacing.s4,
        ..Padding::ZERO
    })
    .clip(true);

    let padding = Padding {
        top: spacing.s2,
        bottom: spacing.s2,
        ..Padding::ZERO
    };
    let channels: Element<'a, Message> = match &sidebar.dms {
        Some(rows) => scrollable(
            container(dms::list_in(
                app,
                rows,
                sidebar.notes.as_ref(),
                dms::list_selection(app, friends_shown),
                media,
                names.as_ref(),
            ))
            .padding(padding),
        )
        .width(Fill)
        .height(Fill)
        .into(),
        None => {
            let lines = sidebar.sections.iter().fold(Vec::new(), |lines, model| {
                section(lines, model, app, state, media, menu_channel)
            });
            // Above the rows: the integrated banner's spacer (`.bannerSpacer`, the collapse
            // distance), or the detached banner (#208).
            let top: Element<'a, Message> = match detached {
                Some(handle) => {
                    detached_banner(handle, layout_of, f32::from(sidebar.width), viewport)
                }
                None => space().width(Fill).height(collapse).into(),
            };
            if lines.iter().any(|line| line.draggable) {
                draggable_list(lines, app, padding, top)
            } else {
                let rows = lines
                    .into_iter()
                    .fold(Column::new().spacing(ROW_SPACING), |rows, line| {
                        rows.push(line.content)
                    });
                scrollable(column![top, container(rows).padding(padding)])
                    .on_scroll(|viewport| {
                        Message::ChannelListScrolled(viewport.absolute_offset().y)
                    })
                    .width(Fill)
                    .height(Fill)
                    .into()
            }
        }
    };
    // A right press beside the rows: the channel list's menu (`ChannelListContent.tsx`,
    // `handleContextMenu`). The rows' own menus take theirs first.
    let guild = app.ui.selected_guild.filter(|_| sidebar.dms.is_none());
    let channels: Element<'a, Message> = match guild {
        Some(guild) => menus::trigger(channels, Target::ChannelList(guild)),
        None => channels,
    };
    // `soundboard_open`: the soundboard popout is open from the panel's button. Without a
    // call of the shown account's, the call of another account (`call_elsewhere`, plan Task
    // 30), whose soundboard is never open here.
    let panel = voice_panel::model(app)
        .map(|panel| panel.with_soundboard_open(soundboard_open))
        .or_else(|| call_elsewhere.cloned());
    // The details float over the bottom of the channel list, above the panel.
    let details = panel
        .as_ref()
        .filter(|_| state.voice_details)
        .and_then(|_| voice_details::model(app, now_unix_ms))
        .map(|details| {
            container(voice_details::view(&details).map(Message::Voice))
                .width(Fill)
                .height(Fill)
                .align_bottom(Fill)
                .padding(Padding {
                    bottom: DETAILS_OFFSET,
                    left: ROW_MARGIN,
                    right: ROW_MARGIN,
                    ..Padding::ZERO
                })
        });

    // With a banner, the header lies over its top (`GuildHeader.tsx:91-132`); the banner
    // reaches over the top of the channel list (its spacer) and collapses as it scrolls.
    let (header, banner_layer): (Element<'a, Message>, Option<Element<'a, Message>>) =
        match (integrated, geometry) {
            (Some(handle), Some(geometry)) => {
                let progress = banner_collapse_progress(scroll, geometry.collapse);
                (
                    banner_header(title.into(), glass),
                    Some(banner(handle, f32::from(sidebar.width), geometry, progress)),
                )
            }
            _ => (column![title, divider()].into(), None),
        };
    // A right press anywhere on the guild header, the banner under the name included, opens
    // the guild menu (`GuildHeader.tsx`: `onContextMenu` on `.headerContainer`, which is as
    // high as the banner; the same menu as the rail's; #1321). Only right presses are taken.
    let header: Element<'a, Message> = match guild {
        Some(guild) => menus::trigger(header, Target::Guild(guild)),
        None => header,
    };
    // The banner's part under the header too, while it shows (#1321).
    let banner_layer = match (banner_layer, guild) {
        (Some(layer), Some(guild)) => Some(menus::trigger(layer, Target::Guild(guild))),
        (layer, _) => layer,
    };
    let list = stack![channels].push(details);
    let top: Element<'a, Message> = match banner_layer {
        // The banner over the header's place and the list's top, the header over it.
        Some(banner_layer) => stack![
            column![space().width(Fill).height(layout.header_height), list],
            banner_layer,
            header,
        ]
        .width(Fill)
        .height(Fill)
        .into(),
        None => column![header, list].height(Fill).into(),
    };
    container(column![
        top,
        divider(),
        user_area::view(
            user,
            &user_area::controls(app),
            panel.as_ref(),
            media,
            media::name_images(app, media).as_ref(),
        ),
    ])
    .width(Fill)
    .height(Fill)
    .style(palette::container::secondary)
    .into()
}

/// The guild banner of the integrated header (`useGuildBannerPresentation.ts:103-179`,
/// `GuildHeader.tsx:91-106`): `geometry.height` high, cropped from its top centre
/// (`.bannerImage { background-size: cover; background-position: top center }`), as a layer
/// over the header and the top of the channel list. As the list scrolls (`progress`, 0 to 1)
/// its clip rises with the list's spacer while the picture stays (`clipShift`, `imageShift`)
/// and it fades out (`imageOpacity`).
fn banner<'a>(
    handle: image::Handle,
    width: f32,
    geometry: BannerGeometry,
    progress: f32,
) -> Element<'a, Message> {
    let height = geometry.height;
    let crop = top_centre_crop(&handle, width / height);
    let mut picture = image(handle)
        .width(Fill)
        .height(height)
        .content_fit(ContentFit::Cover)
        .opacity(1.0 - progress);
    if let Some(region) = crop {
        picture = picture.crop(region);
    }
    let shown = (height - progress * geometry.collapse).max(0.0);
    column![
        mouse_area(container(picture).width(Fill).height(shown).clip(true))
            .on_enter(Message::Hover(Hovered::Banner))
            .on_exit(Message::Unhover(Hovered::Banner))
    ]
    .width(Fill)
    .into()
}

/// The header over the banner (`.headerContainerBanner`): the 40 px shade at its top
/// (`.bannerGradient`, fading as the glass comes in, `scrimOpacity`), the frosted glass
/// (`.headerGlass`: `--background-secondary` with the divider under it, at `glass`) and the
/// name.
fn banner_header<'a>(title: Element<'a, Message>, glass: f32) -> Element<'a, Message> {
    let header = DARK.layout.header_height;
    let scrim = 1.0 - glass / BANNER_GLASS_MAX_OPACITY;
    let shade = container(space())
        .width(Fill)
        .height(BANNER_GRADIENT_HEIGHT)
        .style(move |_theme: &Theme| container::Style {
            background: Some(
                gradient::Linear::new(std::f32::consts::PI)
                    .add_stop(0.0, palette::scrim(BANNER_GRADIENT_ALPHA * scrim))
                    .add_stop(1.0, Color::TRANSPARENT)
                    .into(),
            ),
            ..container::Style::default()
        });
    let frosted = container(space())
        .width(Fill)
        .height(header)
        .style(move |theme: &Theme| container::Style {
            background: Some(
                theme
                    .colors()
                    .background_secondary
                    .scale_alpha(glass)
                    .into(),
            ),
            ..container::Style::default()
        });
    let line = container(space())
        .width(Fill)
        .height(1)
        .style(move |theme: &Theme| container::Style {
            background: Some(
                theme
                    .colors()
                    .user_area_divider_color
                    .scale_alpha(glass / BANNER_GLASS_MAX_OPACITY)
                    .into(),
            ),
            ..container::Style::default()
        });
    column![
        stack![
            frosted,
            shade,
            column![title, space().height(Fill), line].height(header)
        ]
        .width(Fill)
        .height(header)
    ]
    .width(Fill)
    .into()
}

/// The detached banner at the top of the channel list (`GuildDetachedBanner.tsx`): the full
/// width at the banner's aspect (else its own height, 240 px when unknown), at most 30 % of
/// the window high, cropped from its centre (`object-fit: cover`), the divider under it.
fn detached_banner<'a>(
    handle: image::Handle,
    layout: super::model::BannerLayout,
    width: f32,
    viewport: Option<f32>,
) -> Element<'a, Message> {
    #[expect(clippy::cast_precision_loss, reason = "picture sizes")]
    let natural = layout.aspect.map_or_else(
        || {
            layout
                .height
                .map_or(DETACHED_BANNER_DEFAULT_HEIGHT, |height| height as f32)
        },
        |aspect| width / aspect,
    );
    let height = viewport
        .filter(|height| *height > 0.0)
        .map_or(natural, |viewport| {
            natural.min(viewport * BANNER_MAX_VIEWPORT_FRACTION)
        })
        .max(1.0);
    let picture = image(handle)
        .width(Fill)
        .height(height)
        .content_fit(ContentFit::Cover);
    mouse_area(column![
        container(picture).width(Fill).height(height).clip(true),
        divider()
    ])
    .on_enter(Message::Hover(Hovered::Banner))
    .on_exit(Message::Unhover(Hovered::Banner))
    .into()
}

/// The part of the picture of `handle` with the aspect `aspect` (width / height) that
/// `background-size: cover; background-position: top center` shows: centred across, from
/// the top down. `None` when the size of the picture is not known.
#[must_use]
pub fn top_centre_crop(handle: &image::Handle, aspect: f32) -> Option<iced::Rectangle<u32>> {
    let image::Handle::Rgba { width, height, .. } = handle else {
        return None;
    };
    if *width == 0 || *height == 0 || !aspect.is_finite() || aspect <= 0.0 {
        return None;
    }
    // Picture sizes are far below 2^24.
    #[expect(clippy::cast_precision_loss, reason = "small integers")]
    let (w, h) = (*width as f32, *height as f32);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to the picture"
    )]
    let region = if w / h > aspect {
        let crop = (h * aspect).round().clamp(1.0, w) as u32;
        iced::Rectangle {
            x: (width - crop) / 2,
            y: 0,
            width: crop,
            height: *height,
        }
    } else {
        let crop = (w / aspect).round().clamp(1.0, h) as u32;
        iced::Rectangle {
            x: 0,
            y: 0,
            width: *width,
            height: crop,
        }
    };
    Some(region)
}

/// `border-bottom: 0.0625rem solid var(--user-area-divider-color)`.
pub(super) fn divider<'a>() -> Element<'a, Message> {
    rule::horizontal(1)
        .style(|theme: &Theme| rule::Style {
            color: theme.colors().user_area_divider_color,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

/// What a row of the channel list stands for, to [`widgets::reorder`](crate::widgets::reorder).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// The strip above the first category (the original's top `NullSpaceDropIndicator`).
    NullSpace,
    Category(Snowflake),
    Channel(Snowflake),
    /// The row of `user` under the voice channel `channel`.
    Participant {
        channel: Snowflake,
        user: Snowflake,
    },
    /// Thread rows, a collapsed category's avatars: the n-th row.
    Other(usize),
}

/// A row of the channel list, with what the drag needs of it.
struct Line<'a> {
    slot: Slot,
    content: Element<'a, Message>,
    draggable: bool,
    accepts: Accepts,
    depth: u8,
}

/// Adds `content` to `lines` as a row that is neither dragged nor a target.
fn push_other<'a>(lines: &mut Vec<Line<'a>>, content: Option<Element<'a, Message>>) {
    if let Some(content) = content {
        let slot = Slot::Other(lines.len());
        lines.push(Line {
            slot,
            content,
            draggable: false,
            accepts: Accepts::None,
            depth: 0,
        });
    }
}

/// Adds the people in the voice channel `channel` to `lines`, a row each, dragged where the
/// viewer may move them ([`participant_menu::can_drag`]).
fn push_participants<'a>(
    lines: &mut Vec<Line<'a>>,
    app: &App,
    channel: Snowflake,
    voice: &VoiceChannelModel,
    media: &media::State,
) {
    let draggable = participant_menu::can_drag(app, channel);
    let rows = voice_participants::participant_rows(
        channel,
        voice.guild_id,
        &voice.participants,
        media,
        ROW_SPACING,
        draggable,
    );
    lines.extend(rows.into_iter().map(|(user, content)| Line {
        slot: Slot::Participant { channel, user },
        content,
        draggable,
        accepts: Accepts::None,
        depth: 0,
    }));
}

/// Whether `channel` is a voice channel (one a voice participant may be dropped on).
fn is_voice(app: &App, channel: Snowflake) -> bool {
    app.channels
        .by_id
        .get(&channel)
        .is_some_and(|channel| channel.r#type == fluxer_proto::ChannelType::GuildVoice)
}

/// The channel list through `widgets::reorder`: the strip above the first category takes
/// the place of the list's top padding (less the spacing under it), so the rows are where
/// the plain column puts them.
fn draggable_list<'a>(
    lines: Vec<Line<'a>>,
    app: &'a App,
    padding: Padding,
    top: Element<'a, Message>,
) -> Element<'a, Message> {
    // The banner's spacer (or the detached banner) heads the strip above the first row.
    let null_space = drag::Row::new(
        Slot::NullSpace,
        column![
            top,
            container(space())
                .width(Fill)
                .height((padding.top - ROW_SPACING).max(0.0))
        ],
    )
    .accepts(Accepts::Gap);
    let rows = std::iter::once(null_space)
        .chain(lines.into_iter().map(|line| {
            drag::Row::new(line.slot, line.content)
                .draggable(line.draggable)
                .accepts(line.accepts)
                .depth(line.depth)
        }))
        .collect();
    drag::List::new(rows, |drop: Drop<Slot>| drop_message(&drop))
        // A voice participant goes onto a voice channel's row, and nowhere else.
        .accepts_while(move |dragged, row, own| match (dragged, row) {
            (Slot::Participant { .. }, Slot::Channel(id)) if is_voice(app, *id) => Accepts::Onto,
            (Slot::Participant { .. }, _) => Accepts::None,
            _ => own,
        })
        .can_drop(move |dragged, target| match (*dragged, target) {
            (Slot::Participant { channel, user }, DropTarget::Onto(Slot::Channel(to))) => {
                participant_menu::can_drop_on(app, user, channel, *to)
            }
            (Slot::Participant { .. }, _) => false,
            _ => channel_move(*dragged, target)
                .is_some_and(|mv| drop_accepted(app, mv.channel, mv.target)),
        })
        .spacing(ROW_SPACING)
        .padding(Padding {
            top: 0.0,
            ..padding
        })
        .on_scroll(|viewport| Message::ChannelListScrolled(viewport.absolute_offset().y))
        .width(Fill)
        .height(Fill)
        .into()
}

/// The store's move for a row dropped on `target` (`selectChannelReorderResolution`): a
/// channel on a category's header goes before it (the top quarter) or into it (the rest), a
/// category before or after one; `None` for what has no move.
fn channel_move(dragged: Slot, target: &DropTarget<Slot>) -> Option<ChannelMove> {
    let (channel, is_category) = match dragged {
        Slot::Channel(id) => (id, false),
        Slot::Category(id) => (id, true),
        Slot::NullSpace | Slot::Participant { .. } | Slot::Other(_) => return None,
    };
    let target = match *target {
        DropTarget::Before(Slot::NullSpace) | DropTarget::After(Slot::NullSpace) => {
            MoveTarget::NoCategory
        }
        DropTarget::Before(Slot::Channel(id) | Slot::Category(id)) => MoveTarget::Before(id),
        DropTarget::After(Slot::Channel(id)) => MoveTarget::After(id),
        DropTarget::After(Slot::Category(id)) if is_category => MoveTarget::After(id),
        DropTarget::After(Slot::Category(id)) | DropTarget::Onto(Slot::Category(id))
            if !is_category =>
        {
            MoveTarget::IntoCategory(id)
        }
        _ => return None,
    };
    Some(ChannelMove { channel, target })
}

/// What a drop publishes. The list only drops where [`channel_move`] has a move (its
/// `can_drop`); anything else would become a drop of the row on itself, which the store
/// ignores.
fn drop_message(drop: &Drop<Slot>) -> Message {
    // A voice participant, on a voice channel (the list's `can_drop`).
    if let (Slot::Participant { channel, user }, DropTarget::Onto(Slot::Channel(to))) =
        (drop.dragged, &drop.target)
    {
        return Message::DropParticipant {
            user_id: user,
            from: channel,
            to: *to,
        };
    }
    Message::MoveChannel(channel_move(drop.dragged, &drop.target).unwrap_or_else(|| {
        let channel = match drop.dragged {
            Slot::Channel(id) | Slot::Category(id) => id,
            Slot::NullSpace | Slot::Participant { .. } | Slot::Other(_) => Snowflake::default(),
        };
        ChannelMove {
            channel,
            target: MoveTarget::Before(channel),
        }
    }))
}

fn section<'a>(
    mut lines: Vec<Line<'a>>,
    section: &SidebarSectionModel,
    app: &App,
    state: &State,
    media: &media::State,
    menu_channel: Option<Snowflake>,
) -> Vec<Line<'a>> {
    let collapsed = section
        .category_id
        .is_some_and(|category| notif_settings::is_collapsed(app, category));
    let names = media::name_images(app, media);
    let names = names.as_ref();
    // The "+" of a category the user may manage channels in (#663).
    let create = section
        .category_id
        .filter(|id| channel_create::can_create_in_category(app, *id))
        .and_then(|id| {
            let guild_id = app.channels.by_id.get(&id)?.guild_id?;
            Some(Message::ChannelCreate(CreateMessage::Open {
                guild_id,
                parent_id: Some(id),
            }))
        });
    if let Some(name) = section.category.as_ref() {
        let content = category(
            name,
            section.category_id,
            collapsed,
            section.category_muted,
            names,
            create,
        );
        match section.category_id {
            Some(id) => lines.push(Line {
                slot: Slot::Category(id),
                content,
                draggable: reorder::draggable(app, id),
                accepts: Accepts::Both,
                depth: 0,
            }),
            None => push_other(&mut lines, Some(content)),
        }
    }
    let depth = u8::from(section.category_id.is_some());
    let channel_line = |channel: &ChannelItem, content| Line {
        slot: Slot::Channel(channel.id),
        content,
        draggable: reorder::draggable(app, channel.id),
        accepts: Accepts::Gap,
        depth,
    };
    let channels: Vec<(&ChannelItem, Option<VoiceChannelModel>)> = section
        .channels
        .iter()
        .map(|channel| {
            let voice = icons::is_voice(channel.icon)
                .then(|| voice_participants::channel(app, channel.id, &state.voice));
            (channel, voice)
        })
        .collect();
    if !collapsed {
        for (channel, voice) in &channels {
            lines.push(channel_line(
                channel,
                channel_row(
                    channel,
                    voice.as_ref(),
                    media,
                    names,
                    menu_channel == Some(channel.id),
                ),
            ));
            if let Some(voice) = voice {
                push_participants(&mut lines, app, channel.id, voice, media);
            }
            push_other(&mut lines, thread_rows(app, channel, false, names));
        }
        return lines;
    }

    let connected = |voice: &Option<VoiceChannelModel>| voice.as_ref().is_some_and(|v| v.connected);
    // The people in the category's voice channels, unless the user is in one of them: that
    // channel then stays, with its own people under it.
    let everybody = (!channels.iter().any(|(_, voice)| connected(voice)))
        .then(|| {
            let voice_channels: Vec<Snowflake> = channels
                .iter()
                .filter(|(_, voice)| voice.is_some())
                .map(|(channel, _)| channel.id)
                .collect();
            voice_participants::collapsed_category(
                &voice_participants::stack(app, &voice_channels),
                media,
            )
        })
        .flatten();
    push_other(&mut lines, everybody);
    // `shouldShowChannelInCollapsedCategory`.
    for (channel, voice) in channels.iter().filter(|(channel, voice)| {
        channel.selected || channel.unread || channel.mentions > 0 || connected(voice)
    }) {
        lines.push(channel_line(
            channel,
            channel_row(
                channel,
                voice.as_ref(),
                media,
                names,
                menu_channel == Some(channel.id),
            ),
        ));
        push_other(&mut lines, thread_rows(app, channel, true, names));
        push_other(
            &mut lines,
            connected(voice)
                .then(|| {
                    voice_participants::collapsed_channel(
                        &voice_participants::stack(app, &[channel.id]),
                        media,
                    )
                })
                .flatten(),
        );
    }
    lines
}

/// The thread rows under `channel` (`SidebarThreadList.tsx`); in a collapsed category only
/// the open one (`onlySelected`).
fn thread_rows<'a>(
    app: &App,
    channel: &ChannelItem,
    only_selected: bool,
    names: Option<&EmojiImages<'_>>,
) -> Option<Element<'a, Message>> {
    if icons::is_voice(channel.icon) || channel.icon == ChannelIcon::Category {
        return None;
    }
    let mut rows = threads::sidebar_rows(app, channel.id);
    if only_selected {
        rows.retain(|row| row.selected);
        if let Some(row) = rows.last_mut() {
            row.last = true;
        }
    }
    threads::sidebar_view(&rows, names).map(|rows| {
        rows.map(|message| match message {
            // A rest on the row loads the thread, as a channel row's (#1323).
            threads::Message::SidebarHover { thread, hovered } => Message::ChannelRowHover {
                channel_id: thread,
                hovered,
            },
            message => Message::Threads(message),
        })
    })
}

/// A category's row. One the sidebar can remember (it has an id) collapses on a click. One
/// muted by its own override is at half opacity (`.channelItemMutedState`). With `create`,
/// its "+" shows while the row is hovered and sends `create`.
fn category<'a>(
    name: &str,
    id: Option<Snowflake>,
    collapsed: bool,
    muted: bool,
    names: Option<&EmojiImages<'_>>,
    create: Option<Message>,
) -> Element<'a, Message> {
    let alpha = if muted { MUTED_OPACITY } else { 1.0 };
    let content = row![
        svg(icons::svg(if collapsed {
            IconName::CaretRight
        } else {
            IconName::CaretDown
        }))
        .width(CATEGORY_CARET)
        .height(CATEGORY_CARET)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(palette::channel_item::category(theme).scale_alpha(alpha)),
        }),
        emoji_text::channel_name(name, names)
            .size(CATEGORY_SIZE)
            .line_height(LABEL_LINE_HEIGHT)
            .font(FONT_SANS_SEMIBOLD)
            .opacity(alpha)
            .style(move |theme: &Theme| text::Style {
                color: Some(palette::channel_item::category(theme).scale_alpha(alpha)),
            }),
    ]
    .spacing(4)
    .align_y(Center);
    let row: Element<'a, Message> = container(
        button(content)
            .width(Fill)
            .padding(CATEGORY_PADDING)
            .on_press_maybe(id.map(Message::ToggleCategory))
            .style(|_theme: &Theme, _status| button::Style::default()),
    )
    .width(Fill)
    .clip(true)
    .into();
    let row = match create {
        Some(create) => iced::widget::hover(row, create_button(create)),
        None => row,
    };
    match id {
        Some(id) => menus::trigger(row, Target::Category(id)),
        None => row,
    }
}

/// `.createChannelButton`: the bold 16 px "+" at the end of a hovered category's row,
/// `--text-tertiary-muted` (`--text-primary` in the light theme), `--text-primary` while
/// hovered, with the tooltip "Create channel" (`ChannelItem.tsx`, `handleCreateChannelClick`).
fn create_button<'a>(create: Message) -> Element<'a, Message> {
    let plus = button(
        svg(icons::svg(IconName::Plus))
            .width(CREATE_ICON)
            .height(CREATE_ICON)
            .style(|theme: &Theme, status| svg::Style {
                color: Some(palette::channel_item::create_button(
                    theme,
                    status == svg::Status::Hovered,
                )),
            }),
    )
    .width(CREATE_ICON)
    .height(CREATE_ICON)
    .padding(0)
    .style(|_: &Theme, _| button::Style::default())
    .on_press(create);
    let plus = crate::widgets::tooltip::tooltip_for(
        plus,
        flaxative_i18n::t(channel_create::CREATE_CHANNEL),
        iced::widget::tooltip::Position::Top,
    );
    container(
        row![
            space().width(Fill),
            container(plus).center_y(LABEL_LINE_HEIGHT)
        ]
        .align_y(Center),
    )
    .width(Fill)
    .padding(CATEGORY_PADDING)
    .into()
}

/// A channel's row; `voice` for a voice channel; `menu_open` while its context menu is open.
fn channel_row<'a>(
    channel: &ChannelItem,
    voice: Option<&VoiceChannelModel>,
    media: &media::State,
    names: Option<&EmojiImages<'_>>,
    menu_open: bool,
) -> Element<'a, Message> {
    let selected = channel.selected;
    let connected = voice.is_some_and(|voice| voice.connected);
    // An unread channel is written in the primary text colour, like a selected one; so is
    // the voice channel the user is in.
    let bright = selected || channel.unread || connected;
    // `.channelItemMutedState { opacity: 0.5 }`: a channel muted by its own override.
    let alpha = if channel.muted { MUTED_OPACITY } else { 1.0 };
    // `ChannelItem.tsx`, `handleSelect` (`row_click`): a voice channel is joined, the one
    // the user is in is opened, a link channel opens its URL.
    // The voice channel this client is in (its own connection, #111) opens.
    let on_press = if connected {
        Message::SelectChannel(channel.id)
    } else {
        channel.on_press()
    };

    let icon = svg(icons::svg(icons::for_channel(channel.icon)))
        .width(ICON_SIZE)
        .height(ICON_SIZE)
        .style(move |theme: &Theme, status| svg::Style {
            color: Some(
                icon_color(theme, bright, status == svg::Status::Hovered).scale_alpha(alpha),
            ),
        });
    let label = container(
        emoji_text::channel_name(&channel.name, names)
            .size(LABEL_SIZE)
            .line_height(LABEL_LINE_HEIGHT)
            .font(FONT_SANS_MEDIUM)
            .opacity(alpha),
    )
    .width(Fill)
    .clip(true);
    let content = row![icon, label]
        .push(
            voice
                .and_then(|voice| {
                    voice_participants::shown_user_count(
                        voice,
                        voice_participants::hover_affordances(
                            media.is_hovered(Hovered::VoiceChannel(channel.id)),
                            menu_open,
                            selected,
                        ),
                    )
                })
                .map(voice_participants::user_count_badge),
        )
        .push((channel.mentions > 0).then(|| badge::mention(channel.mentions)))
        .spacing(ROW_GAP)
        .align_y(Center);

    // "Require double-click to join voice channels" (Settings plan Task 20): a click opens
    // the channel, a double click joins. A button would take the first press, so the row is
    // a mouse area then, hovered as the sidebar tracks it.
    let double = if connected {
        None
    } else {
        channel.on_double_press()
    };
    let row_hover = Hovered::VoiceChannel(channel.id);
    let style = move |theme: &Theme, hovered: bool| {
        let colors = theme.colors();
        button::Style {
            background: if selected {
                Some(
                    colors
                        .background_modifier_selected
                        .scale_alpha(alpha)
                        .into(),
                )
            } else if hovered {
                Some(colors.background_modifier_hover.scale_alpha(alpha).into())
            } else {
                None
            },
            text_color: row_color(theme, bright, hovered).scale_alpha(alpha),
            border: border::rounded(ROW_RADIUS),
            ..button::Style::default()
        }
    };
    let core: Element<'a, Message> = if let Some(double) = double {
        let hovered = media.is_hovered(row_hover);
        mouse_area(container(content).width(Fill).padding(ROW_PADDING).style(
            move |theme: &Theme| {
                let style = style(theme, hovered);
                container::Style {
                    background: style.background,
                    text_color: Some(style.text_color),
                    border: style.border,
                    ..container::Style::default()
                }
            },
        ))
        .on_press(on_press)
        .on_double_click(double)
        .on_enter(Message::Hover(row_hover))
        .on_exit(Message::Unhover(row_hover))
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
    } else {
        button(content)
            .width(Fill)
            .padding(ROW_PADDING)
            .on_press(on_press)
            .style(move |theme: &Theme, status| {
                style(
                    theme,
                    matches!(status, button::Status::Hovered | button::Status::Pressed),
                )
            })
            .into()
    };
    let pill = (channel.unread && !selected).then(|| {
        container(
            container(space())
                .width(UNREAD_PILL_WIDTH)
                .height(UNREAD_PILL_HEIGHT)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().text_primary.into()),
                    border: border::rounded(border::right(UNREAD_PILL_WIDTH)),
                    ..container::Style::default()
                }),
        )
        .center_y(Fill)
    });

    let row: Element<'a, Message> = stack![container(core).padding(Padding {
        left: ROW_MARGIN,
        right: ROW_MARGIN,
        ..Padding::ZERO
    })]
    .push(pill)
    .width(Fill)
    .into();
    // A voice channel with a user limit hides its badge while hovered (Daily use 36).
    let row = if voice.is_some_and(|voice| voice.user_count.is_some()) {
        let hovered = Hovered::VoiceChannel(channel.id);
        mouse_area(row)
            .on_enter(Message::Hover(hovered))
            .on_exit(Message::Unhover(hovered))
            .into()
    } else {
        row
    };
    // A rest of 220 ms on the row loads the channel (`ChannelItem.tsx:224,511-516`,
    // `useChannelHoverPreload`, #1259).
    let row = mouse_area(row)
        .on_enter(Message::ChannelRowHover {
            channel_id: channel.id,
            hovered: true,
        })
        .on_exit(Message::ChannelRowHover {
            channel_id: channel.id,
            hovered: false,
        })
        .into();
    match channel.guild_id {
        Some(_) => menus::trigger(row, Target::Channel(channel.id)),
        None => row,
    }
}

/// A channel's icon: as its row ([`row_color`]), but `--text-tertiary` at rest in the light
/// theme (`.channelItemIconUnselected`, `ChannelItem.module.css:414-416`).
fn icon_color(theme: &Theme, bright: bool, hovered: bool) -> iced::Color {
    if bright || hovered {
        row_color(theme, bright, hovered)
    } else {
        palette::channel_item::icon_at_rest(theme)
    }
}

/// `.channelItemCoreUnselected { color: --text-tertiary-muted }`; selected, unread and
/// hovered rows are `--text-primary`.
fn row_color(theme: &Theme, bright: bool, hovered: bool) -> iced::Color {
    let colors = theme.colors();
    if bright || hovered {
        colors.text_primary
    } else {
        colors.text_tertiary_muted
    }
}

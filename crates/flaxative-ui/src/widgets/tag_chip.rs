//! The community tag chip (#1530): the badge and the tag's text in a small pill after a
//! user's name, the one widget every view draws a worn tag with.
//!
//! Metrics ([`ChipSize`]): 16 px tall in dense rows (the member list, voice rows, DM and friends
//! rows, compact messages, the user panel) and 18 px in cozy message headers and profiles; the
//! radius is half the height; the badge 12 or 14 px (a Unicode emoji through the Twemoji SVG,
//! a custom emoji through its still image, as reactions draw them), 4 px before the text; the
//! text in the UI font's semibold at 11 or 12 px, never wrapping, at most
//! [`ChipSize::text_cap`] wide (a wider text is cut there, never widening the row).
//!
//! Colours come from the theme: the pill is the surface it lies on with 12 % of the primary
//! text colour mixed in (a step lighter on the dark themes, a step darker on Light), opaque, so
//! that it stays readable over a name banner or a flag (whose scrim covers it too, as it covers
//! the name); the text is `text-primary`.
//!
//! Placement ([`fit`]): after the name, [`NAME_GAP`] from it; when the name and the chip do not
//! both fit, the name is cut first (with an ellipsis) down to [`MIN_NAME_ROOM`], and below
//! that the chip is dropped. A chip never changes a row's height: it is at most as tall as
//! the line it sits on.
//!
//! A click opens the tag card beside the chip ([`popout::trigger`](super::popout::trigger),
//! which takes the press, so the row's own click does not fire); the pointer over it shows the
//! community's name, or the text when the user is not in it.

use flaxative_core::guild_tags::TagChip;
use fluxer_proto::Snowflake;
use fluxer_proto::models::TagBadge;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::tooltip::Position;
use iced::widget::{Space, container, image, row, svg, text};
use iced::{Color, ContentFit, Font, Length, Padding, Pixels, Rectangle, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::widgets::emoji::{self, EmojiImages, EmojiRef};
use crate::widgets::inline_flow::measure_text;

/// The id of a chip's pill: tests find its bounds by it.
pub const CHIP_ID: &str = "guild-tag-chip";
/// Between a name and its chip.
pub const NAME_GAP: f32 = 4.0;
/// Between the badge and the text.
pub const BADGE_GAP: f32 = 4.0;
/// The least room a name keeps beside a chip: below it the chip is dropped ([`fit`]).
pub const MIN_NAME_ROOM: f32 = 32.0;
/// How much of the primary text colour the pill mixes into its surface, in percent.
pub const SURFACE_MIX: f32 = 12.0;

/// The two sizes of the chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipSize {
    /// 16 px: the member list, voice rows, DM and friends rows, compact messages, the user
    /// panel.
    Dense,
    /// 18 px: cozy message headers, the profile popout and modal, the tag card, previews.
    Cozy,
}

impl ChipSize {
    /// The pill's height.
    #[must_use]
    pub const fn height(self) -> f32 {
        match self {
            Self::Dense => 16.0,
            Self::Cozy => 18.0,
        }
    }

    /// The badge's side.
    #[must_use]
    pub const fn badge(self) -> f32 {
        match self {
            Self::Dense => 12.0,
            Self::Cozy => 14.0,
        }
    }

    /// The text's size.
    #[must_use]
    pub const fn text_size(self) -> f32 {
        match self {
            Self::Dense => 11.0,
            Self::Cozy => 12.0,
        }
    }

    /// The padding at each end.
    #[must_use]
    pub const fn padding_x(self) -> f32 {
        match self {
            Self::Dense => 5.0,
            Self::Cozy => 6.0,
        }
    }

    /// The widest the text is drawn: four wide letters. A text drawn wider (a wide script, a
    /// text the server should not have sent) is cut there.
    #[must_use]
    pub fn text_cap(self) -> f32 {
        self.text_size() * 4.0
    }
}

/// A badge ready to draw: what of its picture is loaded.
#[derive(Clone, Debug)]
pub enum BadgeArt {
    /// The Twemoji SVG.
    Svg(svg::Handle),
    /// A custom emoji's still picture.
    Image(image::Handle),
    /// A Unicode emoji whose SVG is not loaded yet: the system glyph.
    Glyph(String),
    /// A custom emoji not loaded yet: its box, empty.
    Empty,
}

/// What a chip draws, owned (a row's view is built from it more than once).
#[derive(Clone, Debug)]
pub struct ChipArt {
    pub guild_id: Snowflake,
    pub text: String,
    pub badge: Option<BadgeArt>,
    pub tooltip: String,
    /// The row's opacity (an offline member's row is drawn at 30 %).
    pub opacity: f32,
}

/// The emoji of a badge, as the emoji widget names it.
#[must_use]
pub fn badge_emoji(badge: &TagBadge) -> EmojiRef {
    match badge {
        TagBadge::Unicode(text) => EmojiRef::Unicode(text.clone()),
        TagBadge::Custom { id, name, .. } => EmojiRef::Custom {
            id: *id,
            name: name.clone().unwrap_or_default(),
            // Shown still.
            animated: false,
        },
    }
}

/// `chip` with its badge's picture from `images` (`None`: nothing loaded, as in tests).
#[must_use]
pub fn art(chip: &TagChip, size: ChipSize, images: Option<&EmojiImages<'_>>) -> ChipArt {
    let url = images.and_then(|images| badge_url(chip, images.endpoints, size));
    art_with(chip, images.map(|images| images.images), url.as_ref())
}

/// The URL of `chip`'s badge picture on `endpoints` (the Twemoji SVG or the custom emoji's
/// still WebP); `None` without a badge.
#[must_use]
pub fn badge_url(
    chip: &TagChip,
    endpoints: &fluxer_proto::Endpoints,
    size: ChipSize,
) -> Option<url::Url> {
    emoji::url(
        &badge_emoji(chip.badge.as_ref()?),
        endpoints,
        size.badge(),
        false,
    )
}

/// [`art`] from the picture at `url` in `images`, when it is loaded.
#[must_use]
pub fn art_with(
    chip: &TagChip,
    images: Option<&crate::images::Images>,
    url: Option<&url::Url>,
) -> ChipArt {
    let badge = chip.badge.as_ref().map(|badge| {
        let loaded = images.zip(url);
        match badge {
            TagBadge::Unicode(_) => loaded
                .and_then(|(images, url)| images.svg(url).cloned())
                .map_or_else(|| BadgeArt::Glyph(glyph(badge)), BadgeArt::Svg),
            TagBadge::Custom { .. } => loaded
                .and_then(|(images, url)| images.get(url).cloned())
                .map_or(BadgeArt::Empty, BadgeArt::Image),
        }
    });
    ChipArt {
        guild_id: chip.guild_id,
        text: chip.text.clone(),
        badge,
        tooltip: chip.tooltip.clone(),
        opacity: 1.0,
    }
}

fn glyph(badge: &TagBadge) -> String {
    match badge {
        TagBadge::Unicode(text) => text.clone(),
        TagBadge::Custom { .. } => String::new(),
    }
}

/// The text's width as drawn: measured in the chip's font, at most [`ChipSize::text_cap`].
#[must_use]
pub fn text_width(text: &str, size: ChipSize) -> f32 {
    measure_text(text, FONT_SANS_SEMIBOLD, size.text_size())
        .ceil()
        .min(size.text_cap())
}

/// The chip's width: its padding, the badge and its gap when there is one, the text.
#[must_use]
pub fn width(art: &ChipArt, size: ChipSize) -> f32 {
    let badge = if art.badge.is_some() {
        size.badge() + BADGE_GAP
    } else {
        0.0
    };
    2.0 * size.padding_x() + badge + text_width(&art.text, size)
}

/// How a name and its chip share `room`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// The room the name is cut to (its own width when it fits whole).
    pub name_room: f32,
    /// Whether the chip is drawn.
    pub chip: bool,
}

/// The rule of every place (the module's "Placement"): both whole when they fit; else the name
/// is cut to what the chip leaves, if that is at least [`MIN_NAME_ROOM`]; else no chip, and the
/// name is cut to `room` as without one.
#[must_use]
pub fn fit(name_width: f32, chip_width: f32, room: f32) -> Fit {
    let room = room.max(0.0);
    let with_chip = room - NAME_GAP - chip_width;
    if name_width <= with_chip {
        Fit {
            name_room: name_width,
            chip: true,
        }
    } else if with_chip >= MIN_NAME_ROOM.min(name_width) {
        Fit {
            name_room: with_chip,
            chip: true,
        }
    } else {
        Fit {
            name_room: room.min(name_width),
            chip: false,
        }
    }
}

/// The pill's colour over `surface` in `theme` (the module's "Colours").
#[must_use]
pub fn pill_color(theme: &Theme, surface: Color) -> Color {
    let mut color = crate::theme::palette::mix(surface, theme.colors().text_primary, SURFACE_MIX);
    color.a = 1.0;
    color
}

/// The chip of `art` at `size`, on `surface` (`None`: the surface of the view, read from the
/// theme's `background_secondary`). A click calls `on_press` with the community and the chip's
/// bounds in window coordinates.
pub fn view<'a, M: 'a>(
    art: &ChipArt,
    size: ChipSize,
    surface: impl Fn(&Theme) -> Color + 'a,
    on_press: Option<impl Fn(Snowflake, Rectangle) -> M + 'a>,
) -> Element<'a, M> {
    let height = size.height();
    let opacity = art.opacity;
    let badge: Option<Element<'a, M>> = art.badge.as_ref().map(|badge| {
        let side = size.badge();
        match badge {
            BadgeArt::Svg(handle) => svg(handle.clone())
                .width(side)
                .height(side)
                .content_fit(ContentFit::Contain)
                .opacity(opacity)
                .into(),
            BadgeArt::Image(handle) => image(handle.clone())
                .width(side)
                .height(side)
                .content_fit(ContentFit::Contain)
                .opacity(opacity)
                .into(),
            BadgeArt::Glyph(glyph) => container(
                text(glyph.clone())
                    .size(side * 0.85)
                    .line_height(LineHeight::Absolute(Pixels(side)))
                    .wrapping(Wrapping::None),
            )
            .width(side)
            .height(side)
            .clip(true)
            .into(),
            BadgeArt::Empty => Space::new().width(side).height(side).into(),
        }
    });
    let label = container(
        text(art.text.clone())
            .size(size.text_size())
            .line_height(LineHeight::Absolute(Pixels(height)))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary.scale_alpha(opacity)),
            }),
    )
    .width(Length::Fixed(text_width(&art.text, size)))
    .height(height)
    .clip(true);
    let content = row![]
        .push(badge)
        .push(label)
        .spacing(BADGE_GAP)
        .align_y(iced::Center)
        .height(height);
    let pill = container(content)
        .id(CHIP_ID)
        .padding(Padding {
            top: 0.0,
            right: size.padding_x(),
            bottom: 0.0,
            left: size.padding_x(),
        })
        .width(Length::Fixed(width(art, size)))
        .height(height)
        .clip(true)
        .style(move |theme: &Theme| container::Style {
            background: Some(
                pill_color(theme, surface(theme))
                    .scale_alpha(opacity)
                    .into(),
            ),
            border: border::rounded(height / 2.0),
            ..container::Style::default()
        });
    let pill: Element<'a, M> = match on_press {
        Some(on_press) => {
            let guild = art.guild_id;
            super::popout::trigger(pill, move |bounds| on_press(guild, bounds))
        }
        None => pill.into(),
    };
    super::tooltip::tooltip_for(pill, &art.tooltip, Position::Top).into()
}

/// A name and its chip on one line `line_height` tall, sharing the width the line is given
/// ([`fit`]): `name_view` draws the name cut to the text it is handed (`cut`: whether it was),
/// in `font` at `size`; the chip is centred on the line. Without `art`, the name alone, cut as
/// [`fit`] says for a name without a chip. The name is put on one line first
/// ([`super::emoji_text::one_line`], #1363): it is measured and handed on without paragraph
/// breaks.
#[expect(
    clippy::too_many_arguments,
    reason = "a name's look and its chip's, together"
)]
pub fn name_line<'a, M: 'a>(
    name: String,
    font: Font,
    size: f32,
    line_height: f32,
    art: Option<ChipArt>,
    chip_size: ChipSize,
    surface: impl Fn(&Theme) -> Color + Clone + 'a,
    on_chip: impl Fn(Snowflake, Rectangle) -> M + Clone + 'a,
    name_view: impl Fn(String, bool) -> Element<'a, M> + 'a,
) -> Element<'a, M> {
    container(name_line_within(
        |room| room,
        name,
        font,
        size,
        line_height,
        art,
        chip_size,
        surface,
        on_chip,
        name_view,
    ))
    .width(Length::Fill)
    .height(line_height)
    .into()
}

/// [`name_line`] as wide as the name and chip it draws, for a row where more follows them (a
/// compact message's text, a friend's username, a "(N)" button, a BOT tag): `budget` turns
/// the width left on the row into the room the name and the chip share ([`fit`]), less what
/// the rest of the row keeps.
#[expect(
    clippy::too_many_arguments,
    reason = "a name's look and its chip's, together"
)]
pub fn name_line_within<'a, M: 'a>(
    budget: impl Fn(f32) -> f32 + 'a,
    name: String,
    font: Font,
    size: f32,
    line_height: f32,
    art: Option<ChipArt>,
    chip_size: ChipSize,
    surface: impl Fn(&Theme) -> Color + Clone + 'a,
    on_chip: impl Fn(Snowflake, Rectangle) -> M + Clone + 'a,
    name_view: impl Fn(String, bool) -> Element<'a, M> + 'a,
) -> Element<'a, M> {
    let name = super::emoji_text::one_line(&name).into_owned();
    iced::widget::responsive(move |bounds| {
        let room = budget(bounds.width).max(0.0);
        let name_width = measure_text(&name, font, size).ceil();
        let (fit, chip) = match &art {
            Some(art) => {
                let fit = fit(name_width, width(art, chip_size), room);
                (fit, fit.chip.then_some(art))
            }
            None => (
                Fit {
                    name_room: room.min(name_width),
                    chip: false,
                },
                None,
            ),
        };
        let shown = if fit.name_room + 0.5 >= name_width {
            name.clone()
        } else {
            crate::screens::main::status_popout::ellipsize_in(&name, fit.name_room, size, font)
        };
        let cut = shown != name;
        let name_part = container(name_view(shown, cut))
            .width(Length::Fixed(fit.name_room.max(0.0)))
            .height(line_height)
            .clip(true);
        let line = row![name_part].align_y(iced::Center).height(line_height);
        match chip {
            Some(art) => line
                .push(view(art, chip_size, surface.clone(), Some(on_chip.clone())))
                .spacing(NAME_GAP)
                .into(),
            None => line.into(),
        }
    })
    .width(Length::Shrink)
    .height(line_height)
    .into()
}

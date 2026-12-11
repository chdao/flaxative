//! The "Built-in banners" choice of the cosmetics picker (preset banners spec §7.2): in "Edit
//! community profile" and Settings → Profile's "Name style", after the "Flag" choice (or the
//! "Your banner" card, or the sample rows) and before "Name banner".
//!
//! ```text
//! Built-in banners                                   [Remove built-in banner]
//! Drawn by Flaxative. People on other apps see the banner below instead.
//! [ Borealis ] [ Sunset ] [ Ocean ] [ Ember ]        the tiles: 160 x 32, the art with
//! [ Forest   ] [ Dusk   ] [ Grape ]                  the name on it over the tiles' scrim;
//! [ Carbon   ] [ Blueprint ] [ Halftone ] ...        a new line starts at each group
//! [ Graphite ] [ Crimson ] [ Cobalt ] ...
//! ```
//!
//! A personal recipe (personal presets spec 2026-12-09, `catalogue::personal`) shows only to
//! the users the server assigns it to (the loaded cosmetics' `personal_presets`,
//! `PresetSection::personal`): first, on its own line under [`YOURS`]. To anyone else it is not
//! there at all; picking and saving one is as for any preset.
//!
//! Open, not folded (spec D13): choosing by eye is the point. The tiles are stills, unmarked,
//! as every tile is; each is the recipe painted by the client at the tile's texture size
//! ([`tile_texture`], `media::presets_wanted`), nothing requested. The member wears one of a
//! flag, a built-in banner, their own banner, or none (the banner tiles keep their "shown
//! where the first choice isn't" meaning): picking one takes the flag off and turns "Wear it
//! here" off ([`super::cosmetics_picker`]). Shown only on a server with preset banners
//! (`App::preset_banners_shown`).

use flaxative_core::selectors::cosmetics::{PresetSection, picker_presets};
use fluxer_proto::models::PresetCode;
use iced::widget::text::Wrapping;
use iced::widget::{Column, Row, Stack, button, container, image, row, space, text};
use iced::{Background, Center, Fill, Pixels, Size, border};

use super::cosmetics_picker::{
    Context, ITEMS_GAP, Message, SUBTITLE_LINE, SUBTITLE_SIZE, TILE_GAP, TILE_HEIGHT,
    TILE_NAME_LINE, TILE_NAME_SIZE, TILE_PADDING, TILE_RADIUS, TILE_WIDTH, choice_style, fitted,
    section_title, shown_preset,
};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::palette;
use crate::widgets::button as buttons;
use crate::widgets::inline_flow::measure_text;
use crate::widgets::nameplate;
use crate::widgets::preset_banner::{Lookup, Recipe, catalogue, texture_for_row};
use flaxative_i18n::{msg, t};

/// The section's title and its button (new strings, preset banners spec §7.2).
pub const BUILT_IN_BANNERS: &str = msg!("Built-in banners");
pub const REMOVE_BUILT_IN_BANNER: &str = msg!("Remove built-in banner");
/// The line under the title.
pub const EXPLANATION: &str =
    msg!("Drawn by Flaxative. People on other apps see the banner below instead.");
/// Under it while members do not see presets here (`preset_displayed: false`).
pub const NOT_DISPLAYED: &str =
    msg!("Built-in banners aren't shown right now. Members see the banner below instead.");
/// A save refused for its built-in banner (`MISSING_PERMISSIONS`), and the button that saves
/// the rest.
pub const PRESET_REFUSED: &str = msg!("Built-in banners aren't available to you here.");
pub const SAVE_WITHOUT_IT: &str = msg!("Save without it");
/// Over the user's personal built-in banners, before the shared ones.
pub const YOURS: &str = msg!("Yours");

/// How far the name sits from the tile's left edge.
const NAME_INSET: f32 = 8.0;
/// How far past the name the tile's scrim fades out.
const SCRIM_FADE: f32 = 24.0;

/// The texture size a tile paints its preset at: the tile, at twice its size (as a member
/// row's, `preset_banner::texture_for_row`).
#[must_use]
pub fn tile_texture() -> (u32, u32) {
    texture_for_row(Size::new(TILE_WIDTH, TILE_HEIGHT))
}

/// The twenty names the tiles show, in the catalogue's order.
#[must_use]
pub fn names() -> Vec<&'static str> {
    catalogue::all()
        .iter()
        .map(|recipe| t(recipe.name))
        .collect()
}

/// The personal recipes `section` offers, in the catalogue's order: those whose code the
/// loaded cosmetics list as the user's own. None for anyone else.
pub fn personal_offered(section: &PresetSection) -> impl Iterator<Item = &'static Recipe> + '_ {
    catalogue::personal()
        .iter()
        .filter(|recipe| section.owns(recipe.code))
}

fn line<'a>(content: &str, style: fn(&Theme) -> text::Style) -> Element<'a, Message> {
    text(content.to_owned())
        .size(SUBTITLE_SIZE)
        .line_height(Pixels(SUBTITLE_LINE))
        .style(style)
        .into()
}

/// A tile: `recipe`'s painted still (an empty tile until it is painted) with its name on it,
/// over the tile's own scrim (the theme's surface, as a member row's scrim behind its text);
/// bordered when `selected`.
fn tile<'a>(
    cx: Context<'_>,
    recipe: &'static Recipe,
    selected: bool,
) -> Option<Element<'a, Message>> {
    let code = PresetCode::new(recipe.code)?;
    let art: Element<'a, Message> = match cx.media.presets.lookup(&code, tile_texture()) {
        Lookup::Ready(banner) => image(banner.handle)
            .width(TILE_WIDTH)
            .height(TILE_HEIGHT)
            .content_fit(iced::ContentFit::Cover)
            .border_radius(TILE_RADIUS)
            .into(),
        Lookup::Pending | Lookup::Unknown => container(text(String::new()))
            .width(TILE_WIDTH)
            .height(TILE_HEIGHT)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_secondary.into()),
                border: border::rounded(TILE_RADIUS),
                ..container::Style::default()
            })
            .into(),
    };
    let name = fitted(
        t(recipe.name),
        FONT_SANS_MEDIUM,
        TILE_NAME_SIZE,
        TILE_WIDTH - 2.0 * NAME_INSET,
    );
    let reach = NAME_INSET + measure_text(&name, FONT_SANS_MEDIUM, TILE_NAME_SIZE);
    let end = ((reach + nameplate::SCRIM_PAD) / TILE_WIDTH).clamp(0.0, 1.0);
    let fade = ((reach + nameplate::SCRIM_PAD + SCRIM_FADE) / TILE_WIDTH).clamp(end, 1.0);
    let label = container(
        text(name)
            .size(TILE_NAME_SIZE)
            .line_height(Pixels(TILE_NAME_LINE))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
    )
    .width(TILE_WIDTH)
    .height(TILE_HEIGHT)
    .padding([0.0, NAME_INSET])
    .align_y(Center)
    .clip(true)
    .style(move |theme: &Theme| {
        let scrim = nameplate::scrim_alpha(theme);
        container::Style {
            background: Some(Background::Gradient(nameplate::horizontal(
                &[(0.0, scrim), (end, scrim), (fade, 0.0)],
                theme.colors().background_secondary,
            ))),
            border: border::rounded(TILE_RADIUS),
            ..container::Style::default()
        }
    });
    Some(
        button(
            Stack::new()
                .width(TILE_WIDTH)
                .height(TILE_HEIGHT)
                .push(art)
                .push(label),
        )
        .padding(TILE_PADDING)
        .style(choice_style(selected))
        .on_press(Message::PickPreset(Some(code)))
        .into(),
    )
}

/// The "Built-in banners" section of the picker, or `None` without the capability.
#[must_use]
pub fn section<'a>(cx: Context<'_>) -> Option<Element<'a, Message>> {
    let presets = picker_presets(cx.app, cx.guild);
    if !presets.shown {
        return None;
    }
    let chosen = shown_preset(cx.app, cx.state, cx.guild);
    let mut head = row![section_title(t(BUILT_IN_BANNERS)), space().width(Fill)].align_y(Center);
    if chosen.is_some() {
        head =
            head.push(buttons::link(t(REMOVE_BUILT_IN_BANNER)).on_press(Message::PickPreset(None)));
    }
    let mut column = Column::new()
        .spacing(ITEMS_GAP)
        .push(head)
        .push(line(t(EXPLANATION), palette::text::muted));
    if !presets.displayed {
        column = column.push(line(t(NOT_DISPLAYED), palette::text::muted));
    }
    // A save refused for its built-in banner: say so, and offer to save the rest.
    if cx.app.cosmetics.picker.preset_refused && cx.state.sent.is_some() {
        column = column.push(
            row![
                text(t(PRESET_REFUSED))
                    .size(SUBTITLE_SIZE)
                    .line_height(Pixels(SUBTITLE_LINE))
                    .style(palette::text::danger)
                    .width(Fill),
                buttons::secondary(t(SAVE_WITHOUT_IT))
                    .width(iced::Length::Shrink)
                    .on_press(Message::SaveWithoutPreset),
            ]
            .spacing(8.0)
            .align_y(Center),
        );
    }
    // The user's own first, under their line.
    let personal: Vec<Element<'a, Message>> = personal_offered(&presets)
        .filter_map(|recipe| {
            let selected = chosen.is_some_and(|code| code.as_str() == recipe.code);
            tile(cx, recipe, selected)
        })
        .collect();
    if !personal.is_empty() {
        column = column.push(line(t(YOURS), palette::text::secondary)).push(
            Row::with_children(personal)
                .spacing(TILE_GAP)
                .wrap()
                .vertical_spacing(TILE_GAP),
        );
    }
    // A new line at each group.
    for (_, recipes) in catalogue::groups() {
        let tiles: Vec<Element<'a, Message>> = recipes
            .iter()
            .filter_map(|recipe| {
                let selected = chosen.is_some_and(|code| code.as_str() == recipe.code);
                tile(cx, recipe, selected)
            })
            .collect();
        column = column.push(
            Row::with_children(tiles)
                .spacing(TILE_GAP)
                .wrap()
                .vertical_spacing(TILE_GAP),
        );
    }
    Some(column.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_paints_at_twice_its_size() {
        assert_eq!(tile_texture(), (320, 64));
        assert_eq!(names().len(), 20);
    }
}

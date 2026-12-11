//! The image source picker (`fluxer_app/src/features/expressions/components/modals/
//! AssetSourceModal.{tsx,module.css}`): a small modal whose cards choose where a picture
//! comes from, "Upload a file" (its hint lists the formats, the size limit and the
//! recommended size) and, where animated pictures are allowed, the GIF provider ("Search
//! GIFs and pick your favorite"). One card fills the width; two share it.
//!
//! ```text
//! +-------------------------------------------+
//! | Change icon                            x  |
//! | +-------------------+ +-----------------+ |
//! | |        (^)        | |      (GIF)      | |
//! | |   Upload a file   | |     Tenor       | |
//! | | PNG, JPEG, … Max… | | Search GIFs and | |
//! | +-------------------+ +-----------------+ |
//! +-------------------------------------------+
//! ```

use flaxative_i18n::{msg, t};
use iced::widget::{Row, button, column, container, svg, text};
use iced::{Center, Fill, Pixels, border};

use crate::Element;
use crate::screens::main::modals::centre_lines;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::modal;

/// `UPLOAD_A_FILE_DESCRIPTOR`.
pub const UPLOAD_A_FILE: &str = msg!("Upload a file");
/// `SEARCH_AND_PICK_A_GIF_DESCRIPTOR`.
pub const SEARCH_GIFS: &str = msg!("Search GIFs and pick your favorite");

/// `.cards { gap: 0.75rem }`.
const CARDS_GAP: f32 = 12.0;
/// `.card { gap: 0.5rem; padding: 1.25rem 0.75rem; border-radius: 0.5rem }`.
const CARD_GAP: f32 = 8.0;
const CARD_PADDING: [f32; 2] = [20.0, 12.0];
const CARD_RADIUS: f32 = 8.0;
/// `.cardIcon { width: 3rem; height: 3rem }`, its icon 24 px.
const CARD_ICON: f32 = 48.0;
const CARD_GLYPH: f32 = 24.0;

/// The GIF provider's card: its name (`RuntimeConfig.gifProviderDisplayName`) and what it
/// publishes.
#[derive(Clone, Debug)]
pub struct GifCard<M> {
    pub provider: String,
    pub on_press: M,
}

/// The modal: `title` ("Change icon", "Change banner"), the upload card with `hint`, and
/// the GIF card when given; `close` is its "x".
pub fn view<'a, M: Clone + 'a>(
    title: &str,
    hint: String,
    on_upload: M,
    gif: Option<GifCard<M>>,
    close: M,
) -> Element<'a, M> {
    let mut cards = Row::new().spacing(CARDS_GAP).push(card(
        IconName::UploadSimpleBold,
        t(UPLOAD_A_FILE).to_owned(),
        hint,
        on_upload,
    ));
    if let Some(gif) = gif {
        cards = cards.push(card(
            IconName::Gif,
            gif.provider,
            t(SEARCH_GIFS).to_owned(),
            gif.on_press,
        ));
    }
    modal::card(title, Some(close), cards.into(), Vec::new(), modal::SMALL)
}

/// `.card`: the round icon, the label and the hint, centred; the border turns
/// `--brand-primary-light` on hover. In Light the icon, its disc and the hover border are
/// `--brand-primary` (`AssetSourceModal.module.css:63-70`, [`palette::asset_source_accent`]).
fn card<'a, M: Clone + 'a>(
    icon: IconName,
    label: String,
    hint: String,
    on_press: M,
) -> Element<'a, M> {
    let glyph = container(
        svg(icons::svg(icon))
            .width(CARD_GLYPH)
            .height(CARD_GLYPH)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(palette::asset_source_accent(theme)),
            }),
    )
    .center(CARD_ICON)
    .style(|theme: &Theme| container::Style {
        background: Some(
            iced::Color {
                a: 0.12,
                ..palette::asset_source_accent(theme)
            }
            .into(),
        ),
        border: border::rounded(CARD_ICON / 2.0),
        ..container::Style::default()
    });
    let content = column![
        glyph,
        centre_lines(
            text(label)
                .size(15)
                .line_height(Pixels(20.0))
                .font(FONT_SANS_SEMIBOLD)
        ),
        centre_lines(
            text(hint)
                .size(12)
                .line_height(Pixels(16.0))
                .style(palette::text::muted)
        ),
    ]
    .spacing(CARD_GAP)
    .align_x(Center)
    .width(Fill);
    button(content)
        .padding(CARD_PADDING)
        .width(Fill)
        .on_press(on_press)
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(
                    if hovered {
                        colors.background_modifier_hover
                    } else {
                        colors.background_secondary
                    }
                    .into(),
                ),
                text_color: colors.text_primary,
                border: border::rounded(CARD_RADIUS).width(1).color(if hovered {
                    palette::asset_source_accent(theme)
                } else {
                    colors.background_modifier_accent
                }),
                ..button::Style::default()
            }
        })
        .into()
}

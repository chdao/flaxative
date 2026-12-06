//! Stickers of a message (`fork:fluxer_app/src/features/channel/components/MessageStickers.tsx`):
//! 10 rem squares, the picture contained in them, asked for at 320 px
//! (`getStickerURL({size: 320})`). Animated stickers play as `animate_stickers` says:
//! always (0, the default), while the message is hovered (1), or never (2).

use std::time::Duration;

use flaxative_core::{App, Auth};
use fluxer_proto::{Message, Snowflake};
use iced::widget::{Row, container, image, tooltip};
use iced::{ContentFit, border};
use url::Url;

use crate::Element;
use crate::images::Images;
use crate::theme::Theme;

/// `width: 10rem; height: 10rem`.
pub const SIZE: f32 = 160.0;
/// The size the proxy is asked for: twice the layout size.
const URL_SIZE: u16 = 320;
const GAP: f32 = 8.0;

/// One sticker.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub id: Snowflake,
    pub name: String,
    pub still: Url,
    /// The animated variant, for an animated sticker.
    pub animated: Option<Url>,
}

/// The stickers of `message` that have a usable URL.
#[must_use]
pub fn models(app: &App, message: &Message) -> Vec<Model> {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Vec::new();
    };
    message
        .sticker_items
        .iter()
        .filter_map(|item| {
            let still = flaxative_core::media_urls::sticker(endpoints, item.id, false, URL_SIZE)?;
            let animated = item
                .animated
                .then(|| flaxative_core::media_urls::sticker(endpoints, item.id, true, URL_SIZE))
                .flatten();
            Some(Model {
                id: item.id,
                name: item.name.clone(),
                still,
                animated,
            })
        })
        .collect()
}

/// "Sticker animations" (`animate_stickers`: always, on interaction, never; always when
/// missing) under reduced motion while playback is allowed
/// (`screens::main::media::sticker_animates`, the one source).
#[must_use]
pub fn animates(app: &App, hovered: bool) -> bool {
    crate::screens::main::media::sticker_animates(app, hovered)
}

/// The URLs the stickers of `message` need now: the stills, and the animated variants when
/// they play.
#[must_use]
pub fn wanted(app: &App, message: &Message, hovered: bool) -> (Vec<Url>, Vec<Url>) {
    let play = animates(app, hovered);
    let models = models(app, message);
    let still = models.iter().map(|model| model.still.clone()).collect();
    let animated = models
        .iter()
        .filter(|_| play)
        .filter_map(|model| model.animated.clone())
        .collect();
    (still, animated)
}

/// The stickers in a row; a sticker not loaded yet is an empty square.
pub fn view<'a, M: 'a>(
    models: &[Model],
    images: Option<&Images>,
    elapsed: Duration,
    play: bool,
) -> Element<'a, M> {
    Row::with_children(models.iter().map(|model| {
        let picture = images.and_then(|images| {
            let animated = model
                .animated
                .as_ref()
                .filter(|_| play)
                .and_then(|url| images.picture(url));
            animated
                .map(|picture| picture.frame_at(elapsed).clone())
                .or_else(|| images.get(&model.still).cloned())
        });
        let content: Element<'a, M> = match picture {
            Some(handle) => image(handle)
                .width(SIZE)
                .height(SIZE)
                .content_fit(ContentFit::Contain)
                .into(),
            None => container(iced::widget::space())
                .width(SIZE)
                .height(SIZE)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_modifier_accent.into()),
                    border: border::rounded(8),
                    ..container::Style::default()
                })
                .into(),
        };
        crate::widgets::tooltip::tooltip_for(content, &model.name, tooltip::Position::Top).into()
    }))
    .spacing(GAP)
    .into()
}

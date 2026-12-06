//! The emoji of a sound someone just played, shown for a moment over their call tile
//! (48 px) and after their name in the sidebar (16 px)
//! (`fork:fluxer_app/src/features/voice/components/soundboard/{SoundboardEffectEmoji,SoundboardEmoji}.{tsx,module.css}`,
//! `features/voice/utils/SoundboardSounds.ts:getSoundboardEmojiURL`).
//!
//! The store keeps one effect per user (`selectors::active_effects`) until its timer; this
//! module turns it into what a view draws: the emoji as an image (the Twemoji SVG, or the
//! guild emoji's WebP) at the size it is drawn, which [`wanted`] asks the image loader for,
//! or the speaker the original falls back to when the sound has no emoji. An animated
//! custom emoji plays for as long as the effect shows, unless motion is reduced or the
//! window is not active (`media::sound_playing_animates`, #1525): [`wanted_animated`] asks
//! for its animation, and [`resolve`] draws its frame at the window's clock.

use std::time::Duration;

use flaxative_core::App;
use flaxative_core::selectors::{ActiveEffect, active_effects};
use fluxer_proto::Snowflake;
use iced::widget::{Space, container, image, svg, text};
use iced::{ContentFit, Pixels};
use url::Url;

use super::{EmojiImage, edit, endpoints};
use crate::Element;
use crate::images::Images;
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};
use crate::widgets::emoji::EmojiRef;

/// `EMOJI_SIZE.tile`.
pub const TILE_SIZE: f32 = 48.0;
/// `EMOJI_SIZE.inline`.
pub const INLINE_SIZE: f32 = 16.0;
/// `.fallbackIcon { width: 80%; height: 80% }`.
const FALLBACK_SHARE: f32 = 0.8;

/// The effect of a user, as one view draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectModel {
    /// Different for every play (`key={effect.key}`).
    pub key: u64,
    /// The sound's emoji and the URL of its image at the size it is drawn; `None` for a
    /// sound without one (the speaker is drawn).
    pub emoji: Option<EmojiImage>,
    /// The sound's name (`title`), when its guild's list is loaded.
    pub sound_name: Option<String>,
}

/// The emoji of a played sound (`getSoundboardEmojiURL`): the custom emoji by id (animated
/// when the guild emoji this client knows is, #1525), else the Unicode one, whose name may
/// also be written as a shortcode (`UnicodeEmojis.normalizeEmojiNameToSurrogate`).
#[must_use]
pub fn emoji_of(
    app: &App,
    emoji_id: Option<Snowflake>,
    emoji_name: Option<&str>,
) -> Option<EmojiRef> {
    if let Some(id) = emoji_id {
        return Some(edit::display(
            app,
            &flaxative_core::voice::SoundEmoji::Custom(id),
        ));
    }
    let trimmed = emoji_name?.trim();
    let name = trimmed
        .strip_prefix(':')
        .and_then(|name| name.strip_suffix(':'))
        .filter(|name| !name.is_empty())
        .unwrap_or(trimmed);
    if name.is_empty() {
        return None;
    }
    let surrogates = flaxative_emoji::dataset()
        .by_name(name)
        .map_or_else(|| trimmed.to_owned(), |emoji| emoji.surrogates().to_owned());
    Some(EmojiRef::Unicode(surrogates))
}

fn to_model(app: &App, effect: &ActiveEffect, size: f32) -> EffectModel {
    let plays = crate::screens::main::media::sound_playing_animates(app);
    let emoji = emoji_of(app, effect.emoji_id, effect.emoji_name.as_deref()).map(|emoji| {
        let url = endpoints(app)
            .and_then(|endpoints| crate::widgets::emoji::url(&emoji, endpoints, size, false));
        // The rung of the still, as the message's emoji of that size animate.
        let animated = plays
            .then(|| super::animation_url(&emoji, app, crate::widgets::emoji::rung(size)))
            .flatten();
        EmojiImage {
            emoji,
            url,
            animated,
        }
    });
    EffectModel {
        key: effect.key,
        emoji,
        sound_name: effect.sound_name.clone(),
    }
}

/// The effect `user_id` shows in the voice channel `channel_id` (`getActiveEffect`), drawn
/// at `size`.
#[must_use]
pub fn of_user(
    app: &App,
    user_id: Snowflake,
    channel_id: Snowflake,
    size: f32,
) -> Option<EffectModel> {
    active_effects(app)
        .iter()
        .find(|effect| effect.user_id == user_id && effect.channel_id == channel_id)
        .map(|effect| to_model(app, effect, size))
}

/// The images of every effect shown now, at both sizes: the tile's and the sidebar's.
#[must_use]
pub fn wanted(app: &App) -> Vec<Url> {
    active_effects(app)
        .iter()
        .flat_map(|effect| {
            [TILE_SIZE, INLINE_SIZE]
                .into_iter()
                .filter_map(|size| to_model(app, effect, size).emoji?.url)
        })
        .collect()
}

/// The animations of the effects shown now that play, at both sizes (#1525); none while
/// motion is reduced or the window is not active.
#[must_use]
pub fn wanted_animated(app: &App) -> Vec<Url> {
    active_effects(app)
        .iter()
        .flat_map(|effect| {
            [TILE_SIZE, INLINE_SIZE]
                .into_iter()
                .filter_map(|size| to_model(app, effect, size).emoji?.animated)
        })
        .collect()
}

/// What an effect draws once its images are looked at: kept apart from the element so that
/// a layout that draws its tiles more than once (`responsive`) can clone it.
#[derive(Clone, Debug)]
pub enum Glyph {
    /// The Twemoji SVG, loaded.
    Svg(svg::Handle),
    /// The custom emoji, loaded.
    Image(image::Handle),
    /// A Unicode emoji whose image has not loaded: the system font's glyph meanwhile.
    Text(String),
    /// A custom emoji whose image has not loaded: its box, empty.
    Blank,
    /// A sound without an emoji: `SpeakerHighIcon weight="fill"`.
    Speaker,
}

/// What `effect` draws at `size` with the images loaded so far: an animation that plays
/// at its frame at `elapsed`, the window's clock.
#[must_use]
pub fn resolve(effect: &EffectModel, images: &Images, elapsed: Duration) -> Glyph {
    let Some(emoji) = &effect.emoji else {
        return Glyph::Speaker;
    };
    let loaded = match &emoji.emoji {
        EmojiRef::Unicode(_) => emoji
            .url
            .as_ref()
            .and_then(|url| images.svg(url).cloned())
            .map(Glyph::Svg),
        EmojiRef::Custom { .. } => super::custom_handle(emoji, images, elapsed).map(Glyph::Image),
    };
    loaded.unwrap_or_else(|| match &emoji.emoji {
        EmojiRef::Unicode(glyph) => Glyph::Text(glyph.clone()),
        EmojiRef::Custom { .. } => Glyph::Blank,
    })
}

/// `SoundboardEmoji` in a `size` box: the emoji's image (`object-fit: contain`), or the
/// filled speaker at 80 % in `--text-tertiary`.
pub fn view<'a, M: 'a>(glyph: Glyph, size: f32) -> Element<'a, M> {
    let content: Element<'a, M> = match glyph {
        Glyph::Svg(handle) => svg(handle)
            .width(size)
            .height(size)
            .content_fit(ContentFit::Contain)
            .into(),
        Glyph::Image(handle) => image(handle)
            .width(size)
            .height(size)
            .content_fit(ContentFit::Contain)
            .into(),
        Glyph::Text(glyph) => text(glyph)
            .size(size * 0.8)
            .line_height(Pixels(size))
            .into(),
        Glyph::Blank => Space::new().width(size).height(size).into(),
        Glyph::Speaker => svg(icons::svg(IconName::SpeakerHigh))
            .width(size * FALLBACK_SHARE)
            .height(size * FALLBACK_SHARE)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            })
            .into(),
    };
    container(content).center(size).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcode_name_is_its_emoji() {
        let app = App::new(flaxative_core::CoreConfig::new(
            Url::parse("https://fluxer.forked.io").expect("instance URL"),
        ));
        assert_eq!(
            emoji_of(&app, None, Some("📯")),
            Some(EmojiRef::Unicode("📯".to_owned()))
        );
        assert_eq!(
            emoji_of(&app, None, Some(":heart:")),
            Some(EmojiRef::Unicode(
                flaxative_emoji::dataset()
                    .by_name("heart")
                    .expect("heart")
                    .surrogates()
                    .to_owned()
            ))
        );
        assert_eq!(emoji_of(&app, None, Some("  ")), None);
        assert_eq!(emoji_of(&app, None, None), None);
        assert!(matches!(
            emoji_of(&app, Some(Snowflake(7)), Some("ignored")),
            Some(EmojiRef::Custom {
                id: Snowflake(7),
                animated: false,
                ..
            })
        ));
    }
}

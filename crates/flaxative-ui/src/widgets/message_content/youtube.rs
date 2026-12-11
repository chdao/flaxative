//! YouTube embeds (`fork:fluxer_app/src/features/channel/components/embeds/media/EmbedYouTube.tsx`,
//! `EmbedYouTube.module.css`): the video's poster, darkened while it loads, with the "Play
//! video" and "Open in new tab" buttons in the middle.
//!
//! Divergence (spec §15): there is no in-window player, so "Play video" opens the video in
//! the browser as "Open in new tab" does.

use flaxative_i18n::{msg, t};
use iced::widget::image::Handle;
use iced::widget::{center, stack, tooltip};

use super::embed::Message;
use super::embed_media::{button_group, frame, overlay_button};
use crate::Element;
use crate::theme::icons::IconName;
use crate::widgets::tooltip::tooltip_for;

/// `PLAY_VIDEO_DESCRIPTOR`.
pub const PLAY_VIDEO: &str = msg!("Play video");
/// `OPEN_IN_NEW_TAB_DESCRIPTOR`.
pub const OPEN_IN_NEW_TAB: &str = msg!("Open in new tab");
/// The provider host the original recognises (`getUrlHostname(embed.provider?.url)`).
const YOUTUBE_HOST: &str = "www.youtube.com";

/// The embed comes from YouTube: its provider's URL is on `www.youtube.com`.
#[must_use]
pub fn is_youtube(embed: &fluxer_proto::models::Embed) -> bool {
    embed
        .provider
        .as_ref()
        .and_then(|provider| provider.url.as_deref())
        .and_then(|url| url::Url::parse(url).ok())
        .is_some_and(|url| url.host_str() == Some(YOUTUBE_HOST))
}

/// The poster `width` × `height` with its two buttons; both open `url`.
pub fn view<'a>(
    poster: Option<Handle>,
    width: f32,
    height: f32,
    url: Option<String>,
) -> Element<'a, Message> {
    let open = url.map(Message::OpenUrl);
    let play = tooltip_for(
        overlay_button(IconName::Play, open.clone()),
        t(PLAY_VIDEO),
        tooltip::Position::Top,
    )
    .into();
    let new_tab = tooltip_for(
        overlay_button(IconName::ArrowSquareOut, open),
        t(OPEN_IN_NEW_TAB),
        tooltip::Position::Top,
    )
    .into();
    stack![
        frame(poster, width, height),
        center(button_group(vec![play, new_tab]))
    ]
    .width(width)
    .height(height)
    .into()
}

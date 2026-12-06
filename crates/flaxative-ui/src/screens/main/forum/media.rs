//! Media channels (Text chat spec §18.2.2; `fork:fluxer_app/src/features/forum/utils/
//! {ForumChannelUtils,MediaDownloadPolicy}.ts`).
//!
//! A media channel is the forum view with these differences: always the gallery and no
//! "View as" (the store's `forum_view` says so: `layout`, `layout_choice_visible`), each card
//! its starter's picture or video, else the `ChatCircle` placeholder
//! ([`post_card::media_placeholder`](super::post_card::media_placeholder)), and, with the
//! channel flag `HIDE_MEDIA_DOWNLOAD_OPTIONS` (1 << 15), no Download, Open in browser or Copy
//! link on the pictures and videos of its posts: the [`MediaPolicy`] of [`policy`], which
//! the attachments of a message row and the lightbox apply.

use flaxative_core::App;
use fluxer_proto::models::{Channel, ChannelFlags};
use fluxer_proto::{ChannelType, Snowflake};

use crate::widgets::message_content::MediaPolicy;

/// `isMediaChannel`: a guild media channel (type 16).
#[must_use]
pub fn is_media(channel: &Channel) -> bool {
    channel.r#type == ChannelType::GuildMedia
}

/// `hidesMediaDownloads`: a media channel with `HIDE_MEDIA_DOWNLOAD_OPTIONS`.
#[must_use]
pub fn hides_downloads(channel: &Channel) -> bool {
    is_media(channel)
        && channel
            .channel_flags()
            .contains(ChannelFlags::HIDE_MEDIA_DOWNLOAD_OPTIONS)
}

/// Whether `channel` is a media channel the store knows.
#[must_use]
pub fn is_media_channel(app: &App, channel: Snowflake) -> bool {
    app.channels.by_id.get(&channel).is_some_and(is_media)
}

/// The channel `id`, a guild channel or a thread.
fn channel(app: &App, id: Snowflake) -> Option<&Channel> {
    app.channels
        .by_id
        .get(&id)
        .or_else(|| app.chat.threads.by_id.get(&id))
}

/// What the viewers of channel `id` may do with its media (`isMediaDownloadHidden`): no
/// downloads in the posts of a media channel that hides them (and in the channel itself,
/// which has no messages of its own); everything elsewhere, and in a channel the store does
/// not know.
#[must_use]
pub fn policy(app: &App, id: Snowflake) -> MediaPolicy {
    let Some(channel) = channel(app, id) else {
        return MediaPolicy::default();
    };
    let forum = if is_media(channel) {
        Some(channel)
    } else {
        channel
            .parent_id
            .and_then(|parent| app.channels.by_id.get(&parent))
    };
    MediaPolicy {
        downloads: !forum.is_some_and(hides_downloads),
    }
}

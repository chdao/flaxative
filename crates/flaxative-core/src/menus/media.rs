//! The media context menu (#1211; `MediaMenuData.tsx:735-870`): a right click on a picture,
//! a GIF or a video of a message (an attachment, an embed's image, thumbnail or video), and
//! on the media viewer's picture.
//!
//! The rows the client can carry out, in the original's groups and order:
//!
//! 1. the star: "Add to favorites" / "Remove from favorites", for a GIF or a GIFV "Add to
//!    saved media" / "Remove from saved media" (the original's saved-media row of a GIF;
//!    its URL-only GIF favourites have no counterpart here), on a sent message;
//! 2. unless the channel hides media downloads (`isMediaDownloadHidden`: a media channel's
//!    post, for pictures, GIFs and videos): "Copy image" (`CopyAttachmentImage`),
//!    "Download image" (`SaveAttachment`), "Copy image link" (not for a file:
//!    [`UserAction::CopyMediaLink`]) and "Open image link", each label naming the kind
//!    (`getCopyLabel`, `getDownloadLabel`, `getCopyLinkLabel`, `getOpenLinkLabel`).
//!
//! Left out, as features this client does not have: "Edit alt text", the developer rows, and
//! the message's own rows the desktop original draws around these (`MediaContextMenu.tsx`
//! puts the media rows into the message context menu).
//!
//! The star's row sends `FavoriteAttachment` with an empty name: on a saved item the store
//! removes it; on another, the view opens "Add to saved media" instead of telling the store
//! (as the hover star does).

use flaxative_i18n::{msg, t};
use fluxer_proto::models::{AttachmentFlags, Embed, EmbedMedia};
use fluxer_proto::{EmbedType, Message, Snowflake};
use url::Url;

use super::{MenuItem, MenuItemKind, MenuModel};
use crate::app::App;
use crate::chat::attachment_actions;
use crate::event::{MediaItem, UserAction};
use crate::messages::MessageState;

/// What a media item is, for its rows' labels (`MediaType` of `MediaMenuData.tsx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Gif,
    Gifv,
    Video,
    Audio,
    File,
}

impl MediaKind {
    /// Whether a media channel's policy hides its download rows (`HIDEABLE_MEDIA_TYPES`).
    #[must_use]
    pub fn hideable(self) -> bool {
        matches!(self, Self::Image | Self::Gif | Self::Gifv | Self::Video)
    }

    fn copy_label(self) -> &'static str {
        match self {
            Self::Image => t(msg!("Copy image")),
            Self::Gif | Self::Gifv => t(msg!("Copy GIF")),
            Self::Video => t(msg!("Copy video")),
            Self::Audio => t(msg!("Copy audio")),
            Self::File => t(msg!("Copy link")),
        }
    }

    fn download_label(self) -> &'static str {
        match self {
            Self::Image => t(msg!("Download image")),
            Self::Gif | Self::Gifv => t(msg!("Download GIF")),
            Self::Video => t(msg!("Download video")),
            Self::Audio => t(msg!("Download audio")),
            Self::File => t(msg!("Download file")),
        }
    }

    fn copy_link_label(self) -> &'static str {
        match self {
            Self::Image => t(msg!("Copy image link")),
            Self::Gif | Self::Gifv => t(msg!("Copy GIF link")),
            Self::Video => t(msg!("Copy video link")),
            Self::Audio => t(msg!("Copy audio link")),
            Self::File => t(msg!("Copy file link")),
        }
    }

    fn open_link_label(self) -> &'static str {
        match self {
            Self::Image => t(msg!("Open image link")),
            Self::Gif | Self::Gifv => t(msg!("Open GIF link")),
            Self::Video => t(msg!("Open video link")),
            Self::Audio => t(msg!("Open audio link")),
            Self::File => t(msg!("Open file link")),
        }
    }

    /// `defaultExtensionFor` (`FileDownloadUtils.ts:63-76`).
    fn default_extension(self) -> &'static str {
        match self {
            Self::Gif => ".gif",
            Self::Image => ".png",
            Self::Video | Self::Gifv => ".mp4",
            Self::Audio => ".mp3",
            Self::File => "",
        }
    }
}

/// "Add to favorites" / "Remove from favorites" (`CommonMessageDescriptors.ts:331-338`).
pub const ADD_TO_FAVORITES: &str = msg!("Add to favorites");
pub const REMOVE_FROM_FAVORITES: &str = msg!("Remove from favorites");
/// A GIF's saved-media row (`MediaMenuData.tsx:186-193`).
pub const ADD_TO_SAVED_MEDIA: &str = msg!("Add to saved media");
pub const REMOVE_FROM_SAVED_MEDIA: &str = msg!("Remove from saved media");

/// One media item resolved: what it is, where it is, what it is called.
#[derive(Clone, PartialEq, Eq)]
pub struct MediaFile {
    pub kind: MediaKind,
    /// The original's URL (`originalSrc`): what the link rows copy and open. Signed for an
    /// attachment.
    pub url: String,
    /// What "Download" fetches: an attachment's own file (as its hover button), an embed's
    /// proxy copy (`baseProxyURL || originalSrc`).
    pub download_url: String,
    /// The name the save dialog proposes.
    pub filename: String,
    /// An embed's link leaves the client through the external-link warning.
    pub external: bool,
}

/// Leaves out the signed URLs.
impl std::fmt::Debug for MediaFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaFile")
            .field("kind", &self.kind)
            .field("filename", &self.filename)
            .finish_non_exhaustive()
    }
}

/// `media` of `message`, resolved; `None` when the message has no such item.
#[must_use]
pub fn media_file(message: &Message, media: MediaItem) -> Option<MediaFile> {
    match media {
        MediaItem::Attachment(id) => {
            let attachment = message.attachments.iter().find(|a| a.id == id)?;
            let content_type = attachment
                .content_type
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let animated = attachment.is_animated();
            let kind = if content_type.starts_with("video/") {
                if animated {
                    MediaKind::Gifv
                } else {
                    MediaKind::Video
                }
            } else if content_type == "image/gif"
                || (content_type.starts_with("image/") && animated)
            {
                MediaKind::Gif
            } else if content_type.starts_with("image/") {
                MediaKind::Image
            } else if content_type.starts_with("audio/") {
                MediaKind::Audio
            } else {
                MediaKind::File
            };
            // The file's own URL, else its proxy's (the hover button's).
            let url = if attachment.url.is_empty() {
                attachment.proxy_url.clone()
            } else {
                attachment.url.clone()
            };
            Some(MediaFile {
                kind,
                download_url: url.clone(),
                url,
                filename: attachment.filename.clone(),
                external: false,
            })
        }
        MediaItem::Embed(index) => {
            let embed = message.embeds.get(usize::try_from(index).ok()?)?;
            let (kind, media) = embed_media(embed)?;
            let download_url = media
                .proxy_url
                .as_deref()
                .filter(|proxy| !proxy.is_empty())
                .and_then(attachment_actions::strip_proxy_params)
                .unwrap_or_else(|| media.url.clone());
            Some(MediaFile {
                kind,
                url: media.url.clone(),
                download_url,
                filename: suggested_name(&media.url, kind),
                external: true,
            })
        }
    }
}

/// The media a right click on an embed is about: its video (a GIFV's), else its image, else
/// its thumbnail, as the store resolves an embed's media item.
fn embed_media(embed: &Embed) -> Option<(MediaKind, &EmbedMedia)> {
    let animated = |media: &EmbedMedia| {
        media.content_type.as_deref() == Some("image/gif")
            || AttachmentFlags::from_bits_retain(media.flags).contains(AttachmentFlags::IS_ANIMATED)
    };
    if let Some(video) = embed.video.as_ref().filter(|media| !media.url.is_empty()) {
        let kind = if embed.r#type == EmbedType::Gifv {
            MediaKind::Gifv
        } else {
            MediaKind::Video
        };
        return Some((kind, video));
    }
    let still = embed
        .image
        .as_ref()
        .or(embed.thumbnail.as_ref())
        .filter(|media| !media.url.is_empty())?;
    let kind = if embed.r#type == EmbedType::Gifv {
        MediaKind::Gifv
    } else if animated(still) {
        MediaKind::Gif
    } else {
        MediaKind::Image
    };
    Some((kind, still))
}

/// `deriveSuggestedName` (`FileDownloadUtils.ts:35-48`): the URL's last path segment,
/// decoded, with the kind's extension when it has none (a GIF's always `.gif`), else
/// `download` with it.
#[must_use]
pub fn suggested_name(url: &str, kind: MediaKind) -> String {
    let extension = kind.default_extension();
    let last = Url::parse(url).ok().and_then(|url| {
        let segment = url
            .path_segments()?
            .rev()
            .find(|s| !s.is_empty())?
            .to_owned();
        Some(percent_decode(&segment).unwrap_or(segment))
    });
    let Some(name) = last else {
        return format!("download{extension}");
    };
    if extension.is_empty() {
        return name;
    }
    match name.rfind('.') {
        None => format!("{name}{extension}"),
        Some(dot) if kind == MediaKind::Gif && !name[dot..].eq_ignore_ascii_case(".gif") => {
            format!("{}{extension}", &name[..dot])
        }
        Some(_) => name,
    }
}

/// `decodeURIComponent`, `None` when the result is not UTF-8.
fn percent_decode(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The media menu of `media` of the message `message_id` in `channel_id`; `downloads` is the
/// channel's media policy (`false` in a media channel's post that hides downloads). Empty
/// when the message or the item is not known.
#[must_use]
pub fn media(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    media: MediaItem,
    downloads: bool,
) -> MenuModel {
    let Some((state, message)) = crate::chat::known::message(app, channel_id, message_id) else {
        return MenuModel::default();
    };
    let Some(file) = media_file(message, media) else {
        return MenuModel::default();
    };
    let mut favorite = Vec::new();
    if state == MessageState::Sent {
        let saved = attachment_actions::is_favorited(app, channel_id, message_id, media);
        let gif = matches!(file.kind, MediaKind::Gif | MediaKind::Gifv);
        let label = match (gif, saved) {
            (false, false) => ADD_TO_FAVORITES,
            (false, true) => REMOVE_FROM_FAVORITES,
            (true, false) => ADD_TO_SAVED_MEDIA,
            (true, true) => REMOVE_FROM_SAVED_MEDIA,
        };
        let id = if saved { "unfavorite" } else { "favorite" };
        favorite.push(MenuItem::action(
            id,
            t(label),
            UserAction::FavoriteAttachment {
                channel_id,
                message_id,
                media,
                name: String::new(),
                alt_text: None,
                tags: Vec::new(),
            },
        ));
    }
    let mut actions = Vec::new();
    if downloads || !file.kind.hideable() {
        actions.push(MenuItem::action(
            "copy-media",
            file.kind.copy_label(),
            UserAction::CopyAttachmentImage {
                channel_id,
                message_id,
                media,
            },
        ));
        if !file.download_url.is_empty() {
            actions.push(MenuItem::action(
                "download-media",
                file.kind.download_label(),
                UserAction::SaveAttachment {
                    url: file.download_url.clone(),
                    filename: file.filename.clone(),
                },
            ));
        }
        if file.kind != MediaKind::File {
            actions.push(MenuItem::action(
                "copy-media-link",
                file.kind.copy_link_label(),
                UserAction::CopyMediaLink {
                    channel_id,
                    message_id,
                    media,
                },
            ));
        }
        let open = if file.external {
            Some(UserAction::OpenExternal {
                url: file.url.clone(),
            })
        } else {
            Url::parse(&file.url).ok().map(UserAction::OpenUrl)
        };
        if let Some(open) = open {
            actions.push(MenuItem::action(
                "open-media-link",
                file.kind.open_link_label(),
                open,
            ));
        }
    }
    MenuModel {
        groups: vec![favorite, actions],
    }
}

/// The "More options" menu of a text or code attachment's preview (#377;
/// `TextualPreviewContextMenu.tsx`): "Download" (unless `downloads` is off: the channel's
/// media policy or "Show the download button"), then the "Wrap text" checkbox (not for a CSV
/// file's table). Empty when the message or the attachment is not known.
#[must_use]
pub fn text_preview(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    attachment_id: Snowflake,
    downloads: bool,
) -> MenuModel {
    let Some((_, message)) = crate::chat::known::message(app, channel_id, message_id) else {
        return MenuModel::default();
    };
    let Some(attachment) = message
        .attachments
        .iter()
        .find(|attachment| attachment.id == attachment_id)
    else {
        return MenuModel::default();
    };
    let mut rows = Vec::new();
    // `attachment.proxy_url ?? attachment.url`.
    let url = if attachment.proxy_url.is_empty() {
        &attachment.url
    } else {
        &attachment.proxy_url
    };
    if downloads && !url.is_empty() {
        rows.push(MenuItem::action(
            "download-text",
            t(msg!("Download")),
            UserAction::SaveAttachment {
                url: url.clone(),
                filename: attachment.filename.clone(),
            },
        ));
    }
    if !crate::chat::text_previews::is_csv(attachment) {
        rows.push(MenuItem {
            id: "wrap-text".into(),
            label: t(msg!("Wrap text")).to_owned(),
            kind: MenuItemKind::Toggle {
                checked: app.chat.text_previews.wrap,
                action: UserAction::ToggleTextPreviewWrap,
            },
            danger: false,
            hint: None,
        });
    }
    MenuModel { groups: vec![rows] }
}

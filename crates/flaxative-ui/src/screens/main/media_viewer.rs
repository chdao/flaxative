//! The lightbox (spec §9.4): a message's pictures and videos full size over the whole window
//! (`fork:fluxer_app/src/features/messaging/components/modals/MediaViewerModal.tsx`,
//! `MediaModal.module.css`, `media_modal/MediaControls.tsx`, `media_modal/pan_zoom/PanZoomMath.ts`,
//! `media_modal/MediaRotationMath.ts`).
//!
//! The store says what is shown (`app.chat.media.lightbox`: a message and the index of one of
//! its media items, `flaxative_core::chat::media::lightbox_items`: its image and video
//! attachments, or an embed's gallery, picture or GIFV, #319, #475); previous and next wrap
//! around and ask the store for the other item. An embed's item is drawn as an attachment
//! made of its picture ([`ViewerModel::attachment`]); it has no "Delete attachment". Zoom, pan and rotation are view state ([`State`]): zoom
//! 1–5 by steps of 1.25 (the wheel, the toolbar), 2.5 on a double click at the pointer and 1
//! on the next; a zoomed picture is dragged within its overhang; rotation is by quarter turns.
//!
//! A video is the video player filling the viewer (Text chat 67): the store opens its
//! `VideoTarget::Lightbox` player with the lightbox, autoplaying from where the inline one
//! was; zoom, pan and rotation are off for it, as in the original.
//!
//! The toolbar is the original's ([`toolbar`], `MediaControls.tsx:167-375`, Daily use 37a):
//! Close; Open in browser, Copy link, "Copy media to clipboard", the star ("Add to favorites"
//! / "Remove from favorites"), "Download media", "Delete attachment" (the author's, "Show the
//! delete button"; Shift skips its confirm); the rotations, reset and zoom; "Reply to message"
//! (where the user may send) and "Forward media" (the forward modal with this one item).

use flaxative_core::chat::Lightbox;
use flaxative_core::chat::media::{EmbedItem, LightboxItem, LightboxSource, lightbox_items};
use flaxative_core::{App, MediaItem, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::{Attachment, Snowflake};
use iced::widget::image::Handle;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::tooltip::Position;
use iced::widget::{
    Row, button, center, container, image, mouse_area, pin, row, sensor, space, stack, svg, text,
};
use iced::{
    Alignment, Color, ContentFit, Fill, Padding, Pixels, Point, Radians, Rotation, Size, Vector,
    border, mouse,
};
use url::Url;

use crate::Element;
use crate::images::{ImageState, Images};
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::message_content::MediaPolicy;
use crate::widgets::message_content::attachments::fit;
use crate::widgets::tooltip::tooltip_for;

/// `MIN_ZOOM_SCALE`.
pub const MIN_ZOOM: f32 = 1.0;
/// `MAX_ZOOM_SCALE`.
pub const MAX_ZOOM: f32 = 5.0;
/// `DEFAULT_ZOOM_SCALE`: a double click (`zoomedScale={2.5}`).
pub const DOUBLE_CLICK_ZOOM: f32 = 2.5;
/// `ZOOM_STEP`: the toolbar's and the wheel's factor.
pub const ZOOM_STEP: f32 = 1.25;
/// `ZOOM_STATE_EPSILON`.
const EPSILON: f32 = 0.015;
/// `ROTATION_STEP_DEGREES`.
const ROTATION_STEP: i32 = 90;
/// `--media-content-padding`: 1 rem on either side.
const SIDE_INSET: f32 = 16.0;
/// The top and bottom strips the picture keeps clear of: `--media-top-overlay-height` /
/// `--media-bottom-overlay-height` (3 rem) and `--media-overlay-gap` (0.75 rem).
const STRIP: f32 = 48.0 + 12.0;
/// `.modalBackdrop`: `rgb(0 0 0 / 0.78)`.
const BACKDROP: Color = palette::scrim(0.78);
/// `.controlButton`: 2.375 rem, radius 0.75 rem, icons 20 px, white; hover
/// `rgb(255 255 255 / 0.14)`.
const CONTROL: f32 = 38.0;
const CONTROL_RADIUS: f32 = 12.0;
const CONTROL_ICON: f32 = 20.0;
const CONTROL_HOVER: Color = palette::on_dark(0.14);
/// `.overlayActionBar`: gap 0.125 rem.
const BAR_GAP: f32 = 2.0;
/// `TAP_MOVE_THRESHOLD` (`PanZoomMath.ts`): a press and release closer than this is a tap.
const TAP_MOVE_THRESHOLD: f32 = 8.0;
/// The largest picture the proxy is asked for.
const MAX_REQUEST: u32 = 2048;
/// The window before the first resize report.
const DEFAULT_VIEWPORT: Size = Size::new(1280.0, 720.0);

/// `CLOSE_MEDIA_VIEWER_DESCRIPTOR`.
pub const CLOSE_TEXT: &str = msg!("Close media viewer");
/// `OPEN_IN_BROWSER_DESCRIPTOR`.
pub const OPEN_IN_BROWSER_TEXT: &str = msg!("Open in browser");
/// The link button's label.
pub const COPY_LINK_TEXT: &str = msg!("Copy link");
/// What the lightbox shows in place of a picture that could not be loaded (#609); the
/// original shows the browser's broken image.
pub const LOAD_FAILED_TEXT: &str = msg!("This image could not be loaded.");
/// `DOWNLOAD_MEDIA_DESCRIPTOR`.
pub const DOWNLOAD_TEXT: &str = msg!("Download media");
/// `ROTATE_COUNTERCLOCKWISE_DESCRIPTOR`.
pub const ROTATE_COUNTERCLOCKWISE_TEXT: &str = msg!("Rotate counterclockwise");
/// `ROTATE_CLOCKWISE_DESCRIPTOR`.
pub const ROTATE_CLOCKWISE_TEXT: &str = msg!("Rotate clockwise");
/// `RESET_MEDIA_POSITION_DESCRIPTOR`.
pub const RESET_TEXT: &str = msg!("Reset media position");
/// `ZOOM_IN_DESCRIPTOR`.
pub const ZOOM_IN_TEXT: &str = msg!("Zoom in");
/// `ZOOM_OUT_DESCRIPTOR`.
pub const ZOOM_OUT_TEXT: &str = msg!("Zoom out");
/// `REPLY_TO_MEDIA_MESSAGE_DESCRIPTOR`.
pub const REPLY_TEXT: &str = msg!("Reply to message");
/// `COPY_MEDIA_TO_CLIPBOARD_DESCRIPTOR`.
pub const COPY_MEDIA_TEXT: &str = msg!("Copy media to clipboard");
/// `ADD_TO_FAVORITES_DESCRIPTOR`, `REMOVE_FROM_FAVORITES_DESCRIPTOR`.
pub const ADD_TO_FAVORITES_TEXT: &str = msg!("Add to favorites");
pub const REMOVE_FROM_FAVORITES_TEXT: &str = msg!("Remove from favorites");
/// `DELETE_ATTACHMENT_DESCRIPTOR`.
pub const DELETE_ATTACHMENT_TEXT: &str = msg!("Delete attachment");
/// `FORWARD_MEDIA_DESCRIPTOR`.
pub const FORWARD_TEXT: &str = msg!("Forward media");
/// `.overlayActionGap` (0.375 rem) and `.overlayActionLargeGap` (1 rem).
const BAR_GROUP_GAP: f32 = 6.0;
const BAR_LARGE_GAP: f32 = 16.0;
/// `.controlButtonPrimaryActive`: a saved star's background.
const CONTROL_ACTIVE: Color = palette::on_dark(0.16);
/// `PREVIOUS_ATTACHMENT_DESCRIPTOR`.
pub const PREVIOUS_TEXT: &str = msg!("Previous attachment");
/// `NEXT_ATTACHMENT_DESCRIPTOR`.
pub const NEXT_TEXT: &str = msg!("Next attachment");

/// The window and the picture's fitted size, for the zoom and pan limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub viewport: Size,
    pub content: Size,
}

/// Zoom, pan (from the centre, in window pixels) and rotation (degrees, any multiple of 90).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub scale: f32,
    pub x: f32,
    pub y: f32,
    pub rotation: i32,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            scale: MIN_ZOOM,
            x: 0.0,
            y: 0.0,
            rotation: 0,
        }
    }
}

/// `clampPanForScale`: within half the overhang of the scaled picture; centred unzoomed.
fn clamp_pan(point: Vector, scale: f32, metrics: Metrics) -> Vector {
    if scale <= MIN_ZOOM + EPSILON {
        return Vector::ZERO;
    }
    let max_x = ((metrics.content.width * scale - metrics.viewport.width) / 2.0).max(0.0);
    let max_y = ((metrics.content.height * scale - metrics.viewport.height) / 2.0).max(0.0);
    Vector::new(point.x.clamp(-max_x, max_x), point.y.clamp(-max_y, max_y))
}

impl Transform {
    #[must_use]
    pub fn can_zoom_in(&self) -> bool {
        self.scale < MAX_ZOOM - EPSILON
    }

    #[must_use]
    pub fn can_zoom_out(&self) -> bool {
        self.scale > MIN_ZOOM + EPSILON
    }

    /// The picture is on its side: its fitted box is the window's swapped.
    #[must_use]
    pub fn sideways(&self) -> bool {
        self.rotation.rem_euclid(180) == ROTATION_STEP
    }

    /// `zoomTo`: `scale` at `origin` (from the centre), the point under it staying put
    /// (`getAnchoredZoomPoint`).
    fn zoom_to(&mut self, scale: f32, origin: Vector, metrics: Metrics) {
        let next = scale.clamp(MIN_ZOOM, MAX_ZOOM);
        if next <= MIN_ZOOM + EPSILON {
            self.scale = MIN_ZOOM;
            self.x = 0.0;
            self.y = 0.0;
            return;
        }
        let ratio = next / self.scale.max(MIN_ZOOM);
        let point = clamp_pan(
            Vector::new(
                origin.x - (origin.x - self.x) * ratio,
                origin.y - (origin.y - self.y) * ratio,
            ),
            next,
            metrics,
        );
        self.scale = next;
        self.x = point.x;
        self.y = point.y;
    }

    /// `zoomBy`: the scale times `factor`, clamped, at `origin`.
    pub fn zoom_by(&mut self, factor: f32, origin: Vector, metrics: Metrics) {
        let next = (self.scale * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (next - self.scale).abs() > f32::EPSILON {
            self.zoom_to(next, origin, metrics);
        }
    }

    /// The toolbar's zoom in, at the centre.
    pub fn zoom_in(&mut self, metrics: Metrics) {
        self.zoom_by(ZOOM_STEP, Vector::ZERO, metrics);
    }

    /// The toolbar's zoom out, at the centre.
    pub fn zoom_out(&mut self, metrics: Metrics) {
        self.zoom_by(1.0 / ZOOM_STEP, Vector::ZERO, metrics);
    }

    /// A double click: 2.5 at `origin` when unzoomed, else back to 1.
    pub fn toggle_zoom(&mut self, origin: Vector, metrics: Metrics) {
        if self.can_zoom_out() {
            self.zoom_to(MIN_ZOOM, origin, metrics);
        } else {
            self.zoom_to(DOUBLE_CLICK_ZOOM, origin, metrics);
        }
    }

    /// A drag by `delta`, within the limits.
    pub fn pan_by(&mut self, delta: Vector, metrics: Metrics) {
        let point = clamp_pan(
            Vector::new(self.x + delta.x, self.y + delta.y),
            self.scale,
            metrics,
        );
        self.x = point.x;
        self.y = point.y;
    }

    pub fn rotate_clockwise(&mut self) {
        self.rotation += ROTATION_STEP;
    }

    pub fn rotate_counterclockwise(&mut self) {
        self.rotation -= ROTATION_STEP;
    }

    /// "Reset media position": unzoomed, centred, upright.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The size a picture of `natural` size is drawn at in a window of `window`: within the
/// window less 1 rem on either side and the toolbar strips, never above its own size. A
/// `sideways` picture fits the swapped box.
#[must_use]
pub fn fitted(natural: Size, window: Size, sideways: bool) -> Size {
    let mut max = Size::new(
        (window.width - 2.0 * SIDE_INSET).max(1.0),
        (window.height - 2.0 * STRIP).max(1.0),
    );
    if sideways {
        max = Size::new(max.height, max.width);
    }
    let pixels = |value: f32| -> u32 {
        // Window sizes and picture sizes are far below 2^24.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to a positive range"
        )]
        let value = value.clamp(0.0, 1.0e7).round() as u32;
        value
    };
    let (width, height) = fit(
        pixels(natural.width),
        pixels(natural.height),
        pixels(max.width),
        pixels(max.height),
    );
    #[expect(clippy::cast_precision_loss, reason = "sizes far below 2^24")]
    let size = Size::new(width as f32, height as f32);
    size
}

/// The item `delta` away from `index` among `count`, wrapping around (`navigateMediaViewer`).
#[must_use]
pub fn step(index: usize, count: usize, delta: i32) -> usize {
    if count == 0 {
        return 0;
    }
    let count_i = i64::try_from(count).unwrap_or(i64::MAX);
    let index = i64::try_from(index).unwrap_or(0);
    usize::try_from((index + i64::from(delta)).rem_euclid(count_i)).unwrap_or(0)
}

/// The view state of the lightbox (in `Local::media`).
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub transform: Transform,
    /// Where a drag is, while the picture is being dragged.
    pub drag: Option<Point>,
    /// Where the button went down, until it comes up: a tap on the backdrop closes.
    press: Option<Point>,
    /// The pointer over the picture's area.
    pointer: Point,
    /// The window, as the lightbox last measured it.
    viewport: Size,
    /// The item the transform belongs to.
    shown: Option<Lightbox>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            transform: Transform::default(),
            drag: None,
            press: None,
            pointer: Point::new(DEFAULT_VIEWPORT.width / 2.0, DEFAULT_VIEWPORT.height / 2.0),
            viewport: DEFAULT_VIEWPORT,
            shown: None,
        }
    }
}

impl State {
    /// Another item (or none) starts unzoomed, centred and upright.
    pub fn sync(&mut self, app: &App) {
        let lightbox = app.chat.media.lightbox;
        if lightbox != self.shown {
            self.shown = lightbox;
            self.transform = Transform::default();
            self.drag = None;
            self.press = None;
        }
    }

    /// The transform of what the store shows now.
    fn transform_for(&self, lightbox: Option<Lightbox>) -> Transform {
        if lightbox == self.shown {
            self.transform
        } else {
            Transform::default()
        }
    }

    fn metrics(&self, model: &ViewerModel) -> Metrics {
        let content = fitted(model.natural, self.viewport, self.transform.sideways());
        let content = if self.transform.sideways() {
            Size::new(content.height, content.width)
        } else {
            content
        };
        Metrics {
            viewport: self.viewport,
            content,
        }
    }

    /// Whether `point` of the picture's area is on the picture as it is drawn (fitted,
    /// zoomed, panned and turned); the rest is the backdrop.
    fn on_picture(&self, model: &ViewerModel, point: Point) -> bool {
        let metrics = self.metrics(model);
        let size = metrics.content * self.transform.scale;
        let centre = Point::new(
            self.viewport.width / 2.0 + self.transform.x,
            self.viewport.height / 2.0 + self.transform.y,
        );
        iced::Rectangle::new(
            Point::new(centre.x - size.width / 2.0, centre.y - size.height / 2.0),
            size,
        )
        .contains(point)
    }

    /// A point of the picture's area relative to its centre.
    fn offset_from_centre(&self, point: Point) -> Vector {
        Vector::new(
            point.x - self.viewport.width / 2.0,
            point.y - self.viewport.height / 2.0,
        )
    }
}

/// What the user did in the lightbox.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Close,
    Previous,
    Next,
    ZoomIn,
    ZoomOut,
    Reset,
    RotateClockwise,
    RotateCounterclockwise,
    /// A double click at this point of the picture's area.
    DoubleClick(Point),
    /// A double click where the pointer is.
    DoubleClicked,
    /// A press at this point: a drag starts when zoomed.
    DragStart(Point),
    /// A press where the pointer is.
    Pressed,
    /// The pointer moved here; it drags the picture during a drag.
    DragTo(Point),
    DragEnd,
    /// The wheel turned: up zooms in where the pointer is.
    Scrolled(mouse::ScrollDelta),
    /// The picture's area has this size (the window).
    Viewport(Size),
    OpenInBrowser,
    /// "Copy link": the shell writes it to the clipboard.
    CopyLink(String),
    Download,
    Reply,
    /// "Copy media to clipboard".
    CopyMedia,
    /// The star: remove from saved media, or open "Add to saved media".
    Favorite,
    /// "Delete attachment".
    Delete,
    /// "Forward media".
    Forward,
    /// Something on the video player (`main::update` takes it).
    Video(crate::widgets::video_player::Message),
    /// A right press on the picture, at `position` in the window: the media menu (#1211;
    /// `main::update` takes it).
    Menu(Point),
}

/// What the lightbox shows.
#[derive(Clone, PartialEq)]
pub struct ViewerModel {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub index: usize,
    /// The message's media items.
    pub count: usize,
    pub filename: String,
    /// The file's URL (signed): Open in browser, Copy link, Download.
    pub url: String,
    /// The picture's own size; 0 × 0 when the server gave none.
    pub natural: Size,
    pub is_video: bool,
    /// Download, Open in browser, Copy link and "Copy media to clipboard" are drawn (the
    /// channel's [`MediaPolicy`]).
    pub downloads: bool,
    /// The star: `Some(saved)` when it is drawn (a picture or a video of a sent message).
    pub favorite: Option<bool>,
    /// "Delete attachment" is drawn: the user wrote the message, "Show the delete button".
    pub delete: bool,
    /// "Reply to message": the user may send in the channel.
    pub reply: bool,
    /// "Forward media": the user may see the channel and the message is a user's.
    pub forward: bool,
    /// The attachment shown; for an embed's item, one made of its picture (its id 0).
    pub attachment: Attachment,
    /// Whose items the lightbox steps through.
    pub source: LightboxSource,
    /// The item, for the star, the copy and the forward.
    pub media: MediaItem,
    /// An embed's GIFV: its clip plays muted and looping, without controls (#475).
    pub gifv: bool,
}

/// Leaves out the signed URL.
impl std::fmt::Debug for ViewerModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewerModel")
            .field("message_id", &self.message_id)
            .field("index", &self.index)
            .field("count", &self.count)
            .field("filename", &self.filename)
            .finish_non_exhaustive()
    }
}

/// The policy of the channel the lightbox is open in ([`forum::media::policy`]): a post of a
/// media channel with `HIDE_MEDIA_DOWNLOAD_OPTIONS` has no Download, Open in browser or Copy
/// link (spec §18.2.2, `MediaViewerModal.tsx` `downloadHidden`). The default while closed.
///
/// [`forum::media::policy`]: crate::screens::main::forum::media::policy
#[must_use]
pub fn channel_policy(app: &App) -> MediaPolicy {
    app.chat
        .media
        .lightbox
        .map_or_else(MediaPolicy::default, |lightbox| {
            crate::screens::main::forum::media::policy(app, lightbox.channel_id)
        })
}

/// The lightbox's model, while it is open on an item the store has: loaded, or a pin, a
/// search result or an inbox entry (#849).
#[must_use]
pub fn model(app: &App, policy: MediaPolicy) -> Option<ViewerModel> {
    let lightbox = app.chat.media.lightbox?;
    let (state, message) =
        flaxative_core::chat::known::message(app, lightbox.channel_id, lightbox.message_id)?;
    let items = lightbox_items(message, lightbox.source);
    let (attachment, media, gifv) = match *items.get(lightbox.index)? {
        LightboxItem::Attachment(attachment) => (
            attachment.clone(),
            MediaItem::Attachment(attachment.id),
            false,
        ),
        LightboxItem::Embed(item) => (
            embed_attachment(&item),
            MediaItem::Embed(u32::try_from(item.embed_index).unwrap_or(u32::MAX)),
            item.clip.is_some(),
        ),
    };
    let url = if attachment.url.is_empty() {
        attachment.proxy_url.clone()
    } else {
        attachment.url.clone()
    };
    #[expect(
        clippy::cast_precision_loss,
        reason = "picture sizes are far below 2^24"
    )]
    let natural = Size::new(
        attachment.width.unwrap_or(0) as f32,
        attachment.height.unwrap_or(0) as f32,
    );
    let sent = state == flaxative_core::MessageState::Sent;
    let chat = app
        .machine
        .settings
        .as_ref()
        .map(|settings| &settings.chat.settings);
    let favorite = (sent && chat.is_none_or(|chat| chat.show_media_favorite_button)).then(|| {
        flaxative_core::chat::attachment_actions::is_favorited(
            app,
            lightbox.channel_id,
            lightbox.message_id,
            media,
        )
    });
    // An embed is not an attachment to delete.
    let delete = matches!(media, MediaItem::Attachment(_))
        && chat.is_none_or(|chat| chat.show_media_delete_button)
        && flaxative_core::chat::attachment_actions::can_delete_attachment(
            app,
            lightbox.channel_id,
            lightbox.message_id,
        );
    let (reply, forward) = rights(app, lightbox.channel_id, message);
    Some(ViewerModel {
        channel_id: lightbox.channel_id,
        message_id: lightbox.message_id,
        index: lightbox.index,
        count: items.len(),
        filename: attachment.filename.clone(),
        favorite,
        delete,
        reply: reply && sent,
        forward: forward && sent,
        downloads: policy.downloads && !url.is_empty(),
        url,
        natural,
        is_video: gifv
            || attachment
                .content_type
                .as_deref()
                .is_some_and(|kind| kind.to_ascii_lowercase().starts_with("video/")),
        attachment,
        source: lightbox.source,
        media,
        gifv,
    })
}

/// An embed's item as the attachment the lightbox draws: its picture's URLs, size and type
/// (a GIFV: its clip's original URL, the one Open in browser and Download use), named after
/// the last part of its URL, as the original's viewer names it (`MediaViewerModal.tsx`
/// `getFileName`).
fn embed_attachment(item: &EmbedItem<'_>) -> Attachment {
    let picture = item.picture;
    let link = item.clip.unwrap_or(picture);
    let filename = Url::parse(&link.url)
        .ok()
        .and_then(|url| {
            url.path_segments()
                .and_then(|mut segments| segments.next_back().map(str::to_owned))
        })
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| link.url.clone());
    Attachment {
        id: Snowflake(0),
        filename,
        title: None,
        description: picture.description.clone(),
        content_type: picture.content_type.clone(),
        size: 0,
        url: link.url.clone(),
        proxy_url: picture.proxy_url.clone().unwrap_or_default(),
        width: link.width.or(picture.width),
        height: link.height.or(picture.height),
        placeholder: picture.placeholder.clone(),
        flags: picture.flags,
        nsfw: false,
        duration: None,
        waveform: None,
        expires_at: None,
        expired: false,
        content_hash: picture.content_hash.clone(),
    }
}

/// Whether the user may reply in the channel (`canSendMessages`) and forward the message
/// (`canForwardMessage`: a user's message in a channel they see).
fn rights(app: &App, channel_id: Snowflake, message: &fluxer_proto::Message) -> (bool, bool) {
    let (Some(me), Some(channel)) = (app.session.user(), app.channels.by_id.get(&channel_id))
    else {
        return (false, false);
    };
    let permissions = app.guilds.permissions_in(me.id, channel);
    let has = |permission| channel.guild_id.is_none() || permissions.contains(permission);
    let user_message = matches!(
        message.r#type,
        fluxer_proto::MessageType::Default | fluxer_proto::MessageType::Reply
    );
    (
        has(fluxer_proto::Permissions::SEND_MESSAGES),
        user_message && has(fluxer_proto::Permissions::VIEW_CHANNEL),
    )
}

/// A button of the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Close,
    OpenInBrowser,
    CopyLink,
    CopyMedia,
    /// The star, filled while saved.
    Favorite {
        saved: bool,
    },
    Download,
    Delete,
    /// `.overlayActionGap`.
    Gap,
    RotateCounterclockwise,
    RotateClockwise,
    Reset,
    ZoomIn,
    ZoomOut,
    /// `.overlayActionLargeGap`, before Reply and Forward.
    LargeGap,
    Reply,
    Forward,
}

impl Tool {
    /// The tooltip; nothing for a gap.
    #[must_use]
    pub fn label(self) -> &'static str {
        t(match self {
            Tool::Close => CLOSE_TEXT,
            Tool::OpenInBrowser => OPEN_IN_BROWSER_TEXT,
            Tool::CopyLink => COPY_LINK_TEXT,
            Tool::CopyMedia => COPY_MEDIA_TEXT,
            Tool::Favorite { saved: false } => ADD_TO_FAVORITES_TEXT,
            Tool::Favorite { saved: true } => REMOVE_FROM_FAVORITES_TEXT,
            Tool::Download => DOWNLOAD_TEXT,
            Tool::Delete => DELETE_ATTACHMENT_TEXT,
            Tool::RotateCounterclockwise => ROTATE_COUNTERCLOCKWISE_TEXT,
            Tool::RotateClockwise => ROTATE_CLOCKWISE_TEXT,
            Tool::Reset => RESET_TEXT,
            Tool::ZoomIn => ZOOM_IN_TEXT,
            Tool::ZoomOut => ZOOM_OUT_TEXT,
            Tool::Reply => REPLY_TEXT,
            Tool::Forward => FORWARD_TEXT,
            Tool::Gap | Tool::LargeGap => "",
        })
    }
}

/// The toolbar of `model`, in the original's order (`MediaOverlayActions`): the reset and
/// zoom buttons are drawn for videos too, disabled; the rotations only for pictures.
#[must_use]
pub fn toolbar(model: &ViewerModel) -> Vec<Tool> {
    let mut tools = vec![Tool::Close, Tool::Gap];
    if model.downloads {
        tools.extend([Tool::OpenInBrowser, Tool::CopyLink, Tool::CopyMedia]);
    }
    if let Some(saved) = model.favorite {
        tools.push(Tool::Favorite { saved });
    }
    if model.downloads {
        tools.push(Tool::Download);
    }
    if model.delete {
        tools.push(Tool::Delete);
    }
    tools.push(Tool::Gap);
    if zooms(model) {
        tools.extend([Tool::RotateCounterclockwise, Tool::RotateClockwise]);
    }
    tools.extend([Tool::Reset, Tool::ZoomIn, Tool::ZoomOut]);
    if model.reply || model.forward {
        tools.push(Tool::LargeGap);
    }
    if model.reply {
        tools.push(Tool::Reply);
    }
    if model.forward {
        tools.push(Tool::Forward);
    }
    tools
}

/// What a toolbar press opens on the screen besides telling the store.
#[derive(Debug)]
pub enum Open {
    /// "Add to saved media" for the item.
    SavedMedia(crate::screens::main::modals::add_saved_media::State),
    /// The forward modal with the item.
    Forward(crate::screens::main::message_actions::forward::State),
}

/// What a message of the lightbox does: what the store is told and what opens.
#[derive(Debug, Default)]
pub struct Outcome {
    pub actions: Vec<UserAction>,
    pub open: Option<Open>,
}

/// The player target of the lightbox's video, when it shows one.
#[must_use]
pub fn video_target(model: &ViewerModel) -> Option<flaxative_core::chat::video::VideoTarget> {
    use flaxative_core::chat::video::VideoTarget;
    if !model.is_video {
        return None;
    }
    Some(match model.source {
        LightboxSource::Embed(embed_index) => VideoTarget::EmbedLightbox {
            message_id: model.message_id,
            embed_index,
            index: model.index,
        },
        LightboxSource::Attachments => VideoTarget::Lightbox {
            message_id: model.message_id,
            index: model.index,
        },
    })
}

/// Whether the shown item zooms, pans and rotates: pictures do, videos do not.
#[must_use]
pub fn zooms(model: &ViewerModel) -> bool {
    !model.is_video
}

/// The picture the lightbox shows (a video's poster): whole, at its own size up to 2048 px.
/// The request keeps the picture's aspect ratio (`resolveProxyRequestSize`), since the proxy
/// crops to any box it is given both edges of; when the ladder's rung covers the picture, or
/// its size is unknown, it is asked for as it is, as the original's `buildViewerMediaURL`
/// always does (#1563).
#[must_use]
pub fn picture_url(model: &ViewerModel) -> Option<Url> {
    let animated = !model.is_video
        && (model.attachment.content_type.as_deref() == Some("image/gif")
            || model.attachment.is_animated());
    let (width, height) = match (model.attachment.width, model.attachment.height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => {
            let (width, height) = fit(width, height, MAX_REQUEST, MAX_REQUEST);
            (f64::from(width), f64::from(height))
        }
        // No layout box: no size asked for.
        _ => (0.0, 0.0),
    };
    flaxative_core::media_urls::attachment_picture(&model.attachment, width, height, 1.0, animated)
}

/// The size the lightbox fits: the attachment's own, else (when its payload has none) the
/// decoded picture's.
#[must_use]
pub fn natural_size(natural: Size, decoded: Option<(u32, u32)>) -> Size {
    if natural.width > 0.0 && natural.height > 0.0 {
        return natural;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "picture sizes are far below 2^24"
    )]
    decoded
        .filter(|&(width, height)| width > 0 && height > 0)
        .map_or(natural, |(width, height)| {
            Size::new(width as f32, height as f32)
        })
}

/// Applies `message` to the view state and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    act(state, message, app, false).actions
}

/// [`update`] with Shift (`shift`: "Delete attachment" without its confirm), saying also
/// what opens on the screen: "Add to saved media" for the star of an item not saved yet, the
/// forward modal for "Forward media".
pub fn act(state: &mut State, message: Message, app: &App, shift: bool) -> Outcome {
    let item = |model: &ViewerModel| model.media;
    match message {
        Message::CopyMedia | Message::Favorite | Message::Delete | Message::Forward => {
            let Some(model) = model(app, channel_policy(app)) else {
                return Outcome::default();
            };
            let (channel_id, message_id) = (model.channel_id, model.message_id);
            match message {
                Message::CopyMedia if model.downloads => Outcome {
                    actions: vec![UserAction::CopyAttachmentImage {
                        channel_id,
                        message_id,
                        media: item(&model),
                    }],
                    open: None,
                },
                Message::Favorite if model.favorite.is_some() => {
                    use crate::screens::main::modals::add_saved_media::{Favorite, favorite};
                    match favorite(app, channel_id, message_id, item(&model)) {
                        Some(Favorite::Remove(action)) => Outcome {
                            actions: vec![action],
                            open: None,
                        },
                        Some(Favorite::Open(form)) => Outcome {
                            actions: Vec::new(),
                            open: Some(Open::SavedMedia(form)),
                        },
                        None => Outcome::default(),
                    }
                }
                Message::Delete if model.delete => Outcome {
                    actions: vec![UserAction::DeleteAttachment {
                        channel_id,
                        message_id,
                        attachment_id: model.attachment.id,
                        confirmed: shift,
                    }],
                    open: None,
                },
                Message::Forward if model.forward => Outcome {
                    actions: Vec::new(),
                    open: Some(Open::Forward(
                        crate::screens::main::message_actions::forward::State::for_media(
                            channel_id,
                            message_id,
                            item(&model),
                        ),
                    )),
                },
                _ => Outcome::default(),
            }
        }
        message => Outcome {
            actions: update_view(state, message, app),
            open: None,
        },
    }
}

/// The messages of the picture, the video and the links.
fn update_view(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    state.sync(app);
    let Some(model) = model(app, channel_policy(app)) else {
        return match message {
            Message::Close => vec![UserAction::CloseMedia],
            _ => Vec::new(),
        };
    };
    let metrics = state.metrics(&model);
    // A video does not zoom, pan or rotate.
    if !zooms(&model)
        && matches!(
            message,
            Message::ZoomIn
                | Message::ZoomOut
                | Message::Reset
                | Message::RotateClockwise
                | Message::RotateCounterclockwise
                | Message::DoubleClick(_)
                | Message::DoubleClicked
                | Message::DragStart(_)
                | Message::Pressed
                | Message::DragTo(_)
                | Message::Scrolled(_)
        )
    {
        return Vec::new();
    }
    let open = |index: usize| {
        if index == model.index {
            Vec::new()
        } else {
            vec![match model.source {
                LightboxSource::Attachments => UserAction::OpenMedia {
                    channel_id: model.channel_id,
                    message_id: model.message_id,
                    index,
                },
                LightboxSource::Embed(embed_index) => UserAction::OpenEmbedMedia {
                    channel_id: model.channel_id,
                    message_id: model.message_id,
                    embed_index,
                    index,
                },
            }]
        }
    };
    match message {
        Message::Close => return vec![UserAction::CloseMedia],
        Message::Previous => return open(step(model.index, model.count, -1)),
        Message::Next => return open(step(model.index, model.count, 1)),
        Message::ZoomIn => state.transform.zoom_in(metrics),
        Message::ZoomOut => state.transform.zoom_out(metrics),
        Message::Reset => state.transform.reset(),
        Message::RotateClockwise => state.transform.rotate_clockwise(),
        Message::RotateCounterclockwise => state.transform.rotate_counterclockwise(),
        Message::DoubleClick(point) => {
            state.pointer = point;
            let origin = state.offset_from_centre(point);
            state.transform.toggle_zoom(origin, metrics);
        }
        Message::DoubleClicked => {
            let origin = state.offset_from_centre(state.pointer);
            state.transform.toggle_zoom(origin, metrics);
        }
        Message::DragStart(point) => {
            state.pointer = point;
            state.press = Some(point);
            if state.transform.can_zoom_out() {
                state.drag = Some(point);
            }
        }
        Message::Pressed => {
            state.press = Some(state.pointer);
            if state.transform.can_zoom_out() {
                state.drag = Some(state.pointer);
            }
        }
        Message::DragTo(point) => {
            state.pointer = point;
            if let Some(from) = state.drag {
                state.transform.pan_by(point - from, metrics);
                state.drag = Some(point);
            }
        }
        Message::DragEnd => {
            state.drag = None;
            // A tap that started on the backdrop closes (`usePanZoomSurface.ts`
            // `onBackdropTap`); one on the picture, or a drag, does not.
            if let Some(press) = state.press.take() {
                let moved = state.pointer.distance(press) >= TAP_MOVE_THRESHOLD;
                if !moved && !state.on_picture(&model, press) {
                    return vec![UserAction::CloseMedia];
                }
            }
        }
        Message::Scrolled(delta) => {
            let lines = match delta {
                mouse::ScrollDelta::Lines { y, .. } => y,
                mouse::ScrollDelta::Pixels { y, .. } => y / 40.0,
            };
            if lines.abs() > f32::EPSILON {
                let factor = if lines > 0.0 {
                    ZOOM_STEP
                } else {
                    1.0 / ZOOM_STEP
                };
                let origin = state.offset_from_centre(state.pointer);
                state.transform.zoom_by(factor, origin, metrics);
            }
        }
        Message::Viewport(size) => state.viewport = size,
        // Hidden by the channel's policy: nothing to do (a click that raced the flag).
        Message::OpenInBrowser | Message::CopyLink(_) | Message::Download if !model.downloads => {}
        Message::OpenInBrowser => {
            return Url::parse(&model.url)
                .map(|url| vec![UserAction::OpenUrl(url)])
                .unwrap_or_default();
        }
        // The shell writes the link; nothing for the store.
        Message::CopyLink(_) => {}
        Message::Download => {
            return vec![UserAction::SaveAttachment {
                url: model.url.clone(),
                filename: model.filename.clone(),
            }];
        }
        Message::Video(_)
        | Message::Menu(_)
        | Message::CopyMedia
        | Message::Favorite
        | Message::Delete
        | Message::Forward => {}
        // Not drawn where the user may not send.
        Message::Reply if !model.reply => {}
        Message::Reply => {
            return vec![
                UserAction::CloseMedia,
                UserAction::StartReply {
                    channel_id: model.channel_id,
                    message_id: model.message_id,
                    mention: true,
                },
            ];
        }
    }
    Vec::new()
}

fn glyph<'a>(name: IconName, size: f32) -> Element<'a, Message> {
    glyph_in(name, size, Color::WHITE)
}

fn glyph_in<'a>(name: IconName, size: f32, color: Color) -> Element<'a, Message> {
    svg(icons::svg(name))
        .width(size)
        .height(size)
        .style(move |_theme: &Theme, _| svg::Style { color: Some(color) })
        .into()
}

/// A toolbar button (`.controlButton.controlButtonDefault`) with its tooltip; a disabled one
/// (`.controlButtonDisabled`) is dimmed.
fn control<'a>(icon: IconName, label: &str, on_press: Option<Message>) -> Element<'a, Message> {
    control_in(icon, label, on_press, false)
}

/// [`control`], `active` (`.controlButtonPrimaryActive`: a saved star) on its own background.
fn control_in<'a>(
    icon: IconName,
    label: &str,
    on_press: Option<Message>,
    active: bool,
) -> Element<'a, Message> {
    let color = if on_press.is_some() {
        Color::WHITE
    } else {
        palette::on_dark(0.4)
    };
    let button = button(center(glyph_in(icon, CONTROL_ICON, color)))
        .width(CONTROL)
        .height(CONTROL)
        .padding(0)
        .style(move |_theme: &Theme, status| button::Style {
            background: match status {
                button::Status::Hovered | button::Status::Pressed => Some(CONTROL_HOVER.into()),
                button::Status::Active | button::Status::Disabled if active => {
                    Some(CONTROL_ACTIVE.into())
                }
                button::Status::Active | button::Status::Disabled => None,
            },
            text_color: Color::WHITE,
            border: border::rounded(CONTROL_RADIUS),
            ..button::Style::default()
        })
        .on_press_maybe(on_press);
    tooltip_for(button, label, Position::Top).into()
}

/// The failed picture's box: a warning and [`LOAD_FAILED_TEXT`].
fn load_failed<'a>() -> Element<'a, Message> {
    iced::widget::column![
        glyph_in(IconName::WarningCircle, 32.0, palette::on_dark(0.72)),
        text(t(LOAD_FAILED_TEXT))
            .size(14)
            .line_height(LineHeight::Absolute(Pixels(20.0)))
            .color(palette::on_dark(0.72)),
    ]
    .spacing(8)
    .align_x(Alignment::Center)
    .into()
}

/// The picture (or poster) under its transform, centred in the window.
fn picture<'a>(
    model: &ViewerModel,
    transform: Transform,
    viewport: Size,
    images: Option<&Images>,
    elapsed: std::time::Duration,
) -> Element<'a, Message> {
    let url = picture_url(model);
    let handle: Option<Handle> = images.zip(url.as_ref()).and_then(|(images, url)| {
        images
            .picture(url)
            .map(|picture| picture.frame_at(elapsed).clone())
    });
    let natural = natural_size(
        model.natural,
        handle
            .as_ref()
            .and_then(crate::widgets::message_content::attachments::decoded_size),
    );
    let size = fitted(natural, viewport, transform.sideways());
    // A load that failed says so instead of staying the empty box of one in progress (#609).
    let failed = images
        .zip(url.as_ref())
        .is_some_and(|(images, url)| matches!(images.state(url), ImageState::Failed { .. }));
    let drawn: Element<'a, Message> = match handle {
        Some(handle) => image(handle)
            .width(size.width)
            .height(size.height)
            .content_fit(ContentFit::Contain)
            .scale(transform.scale)
            .rotation(Rotation::Floating(Radians(
                #[expect(clippy::cast_precision_loss, reason = "a few turns")]
                (transform.rotation as f32).to_radians(),
            )))
            .into(),
        None => container(if failed {
            load_failed()
        } else {
            space().into()
        })
        .center(Fill)
        .width(size.width)
        .height(size.height)
        .clip(true)
        .style(|_theme: &Theme| container::Style {
            background: Some(palette::on_dark(0.06).into()),
            border: border::rounded(8),
            ..container::Style::default()
        })
        .into(),
    };
    let drawn = crate::screens::main::message_actions::row_input(drawn, Message::Menu, None);
    let drawn: Element<'a, Message> = if model.is_video {
        stack![
            drawn,
            center(
                button(center(glyph(IconName::Play, 28.0)))
                    .width(64)
                    .height(64)
                    .padding(0)
                    .style(|_theme: &Theme, _| button::Style {
                        background: Some(palette::scrim(0.6).into()),
                        border: border::rounded(32),
                        ..button::Style::default()
                    })
                    .on_press(Message::OpenInBrowser)
            )
            .width(size.width)
            .height(size.height)
        ]
        .into()
    } else {
        drawn
    };
    let position = Point::new(
        (viewport.width - size.width) / 2.0 + transform.x,
        (viewport.height - size.height) / 2.0 + transform.y,
    );
    pin(drawn)
        .position(position)
        .width(Fill)
        .height(Fill)
        .into()
}

/// The lightbox over `screen`, drawing `model` with the view state in `state`.
///
/// `videos` draws a video as its player; without it, a video is its poster with a play
/// button that opens it in the browser.
pub fn over<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    model: &ViewerModel,
    state: &State,
    images: Option<&Images>,
    elapsed: std::time::Duration,
    videos: Option<crate::widgets::video_player::Videos<'_>>,
    map: impl Fn(Message) -> M + Copy + 'a,
) -> Element<'a, M> {
    let lightbox = Some(Lightbox {
        channel_id: model.channel_id,
        message_id: model.message_id,
        index: model.index,
        source: model.source,
    });
    let transform = state.transform_for(lightbox);
    let dragging = state.drag.is_some() && transform.can_zoom_out();
    let player = video_target(model).zip(videos).map(|(target, videos)| {
        let inline = videos.inline(target, model.gifv);
        let size = fitted(model.natural, state.viewport, false);
        let poster: Option<Handle> =
            images.and_then(|images| picture_url(model).and_then(|url| images.get(&url).cloned()));
        let player = crate::widgets::video_player::inline_view(
            &inline,
            poster.as_ref(),
            size,
            model.downloads.then(|| model.url.clone()),
        )
        .map(Message::Video);
        let position = Point::new(
            (state.viewport.width - size.width) / 2.0,
            (state.viewport.height - size.height) / 2.0,
        );
        pin(player).position(position).width(Fill).height(Fill)
    });
    let area: Element<'a, Message> = match player {
        // A video's player: no zoom, pan or rotation.
        Some(player) => container(player).width(Fill).height(Fill).into(),
        None => mouse_area(
            container(picture(model, transform, state.viewport, images, elapsed))
                .width(Fill)
                .height(Fill),
        )
        .on_move(Message::DragTo)
        .on_press(Message::Pressed)
        .on_release(Message::DragEnd)
        .on_double_click(Message::DoubleClicked)
        .on_scroll(Message::Scrolled)
        .interaction(if dragging {
            mouse::Interaction::Grabbing
        } else if transform.can_zoom_out() {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::ZoomIn
        })
        .into(),
    };
    let area = sensor(area)
        .on_show(Message::Viewport)
        .on_resize(Message::Viewport);

    // The file's name and its place, top left.
    let title = container(
        row![
            text(model.filename.clone())
                .size(14)
                .line_height(LineHeight::Absolute(Pixels(20.0)))
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None)
                .color(Color::WHITE),
            text(format!("{} / {}", model.index + 1, model.count))
                .size(14)
                .line_height(LineHeight::Absolute(Pixels(20.0)))
                .color(palette::on_dark(0.72)),
        ]
        .spacing(8),
    )
    .padding(Padding {
        top: 14.0,
        left: SIDE_INSET,
        ..Padding::ZERO
    });

    let mut bar = Row::new().spacing(BAR_GAP).align_y(Alignment::Center);
    for tool in toolbar(model) {
        let (icon, on_press) = match tool {
            Tool::Gap => {
                bar = bar.push(space().width(BAR_GROUP_GAP - BAR_GAP));
                continue;
            }
            Tool::LargeGap => {
                bar = bar.push(space().width(BAR_LARGE_GAP - BAR_GAP));
                continue;
            }
            Tool::Close => (IconName::X, Some(Message::Close)),
            Tool::OpenInBrowser => (IconName::ArrowSquareOutBold, Some(Message::OpenInBrowser)),
            Tool::CopyLink => (IconName::Link, Some(Message::CopyLink(model.url.clone()))),
            Tool::CopyMedia => (IconName::CopySimpleBold, Some(Message::CopyMedia)),
            Tool::Favorite { saved } => (
                if saved {
                    IconName::StarFill
                } else {
                    IconName::StarBold
                },
                Some(Message::Favorite),
            ),
            Tool::Download => (IconName::DownloadSimple, Some(Message::Download)),
            Tool::Delete => (IconName::TrashBold, Some(Message::Delete)),
            Tool::RotateCounterclockwise => (
                IconName::ArrowCounterClockwise,
                Some(Message::RotateCounterclockwise),
            ),
            Tool::RotateClockwise => (IconName::ArrowClockwise, Some(Message::RotateClockwise)),
            Tool::Reset => (
                IconName::ArrowsInSimple,
                (zooms(model) && transform != Transform::default()).then_some(Message::Reset),
            ),
            Tool::ZoomIn => (
                IconName::MagnifyingGlassPlus,
                (zooms(model) && transform.can_zoom_in()).then_some(Message::ZoomIn),
            ),
            Tool::ZoomOut => (
                IconName::MagnifyingGlassMinus,
                (zooms(model) && transform.can_zoom_out()).then_some(Message::ZoomOut),
            ),
            Tool::Reply => (IconName::ArrowBendUpLeftBold, Some(Message::Reply)),
            Tool::Forward => (IconName::ArrowBendUpRightBold, Some(Message::Forward)),
        };
        let active = tool == Tool::Favorite { saved: true };
        bar = bar.push(control_in(icon, tool.label(), on_press, active));
    }
    let bar = container(bar)
        .width(Fill)
        .height(Fill)
        .align_y(Alignment::End)
        .padding(Padding {
            bottom: 12.0,
            left: SIDE_INSET,
            ..Padding::ZERO
        });

    let mut layers: Vec<Element<'a, Message>> = vec![
        // A click on the backdrop closes (`.modalBackdrop`, `.nonZoomBackdrop`): the
        // picture's area above takes the clicks around a picture itself (a tap there closes,
        // [`update`]); those beside a video come here.
        mouse_area(
            container(space())
                .width(Fill)
                .height(Fill)
                .style(|_theme: &Theme| container::Style {
                    background: Some(BACKDROP.into()),
                    ..container::Style::default()
                }),
        )
        .on_press(Message::Close)
        .into(),
        area.into(),
        title.into(),
        bar.into(),
    ];
    if model.count > 1 {
        let nav = |icon, label: &str, message| {
            container(control(icon, label, Some(message)))
                .height(Fill)
                .align_y(Alignment::Center)
                .padding([0.0, SIDE_INSET])
        };
        layers.push(
            row![
                nav(IconName::CaretLeft, t(PREVIOUS_TEXT), Message::Previous),
                space().width(Fill),
                nav(IconName::CaretRight, t(NEXT_TEXT), Message::Next),
            ]
            .height(Fill)
            .into(),
        );
    }
    let lightbox: Element<'a, Message> = iced::widget::Stack::with_children(layers)
        .width(Fill)
        .height(Fill)
        .into();
    stack![crate::widgets::covered::covered(screen), lightbox.map(map)].into()
}

/// The picture the open lightbox shows, for the shell to load, and whether it is animated.
#[must_use]
pub fn wanted(app: &App) -> Option<(Url, bool)> {
    let model = model(app, MediaPolicy::default())?;
    let animated = !model.is_video
        && (model.attachment.content_type.as_deref() == Some("image/gif")
            || model.attachment.is_animated());
    Some((picture_url(&model)?, animated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pan_is_centred_when_unzoomed() {
        let metrics = Metrics {
            viewport: Size::new(100.0, 100.0),
            content: Size::new(50.0, 50.0),
        };
        assert_eq!(
            clamp_pan(Vector::new(10.0, 10.0), 1.0, metrics),
            Vector::ZERO
        );
    }
}

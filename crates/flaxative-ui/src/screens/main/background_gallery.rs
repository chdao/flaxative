//! The "Choose background" gallery (camera backgrounds spec §3.6, §5.3; plan Task 11;
//! `fork:fluxer_app/src/features/theme/components/modals/{BackgroundImageGalleryModal.tsx,BackgroundImageGalleryModal.module.css}`).
//!
//! ```text
//! limit 1 (free tier)                         limit above 1
//! +-- Choose background ------------ x -+     +-- Choose background ------------ x -+
//! | +---------------------------------+ |     | [No background] [Blur]   [Upload]   |
//! | |  the custom one (hover: Replace | |     | [newest custom] [older]  ...        |
//! | |  background, Remove background) | |     |  (hover: trash; right press: menu)  |
//! | |  or "Upload custom background"  | |     |      1 / 15 custom background       |
//! | +---------------------------------+ |     |          Max size: 10 MB.           |
//! | [No background]      [Blur]         |     +-------------------------------------+
//! |      1 / 1 custom background        |
//! |         Max size: 10 MB.            |
//! | (atom) Unlock more backgrounds with |
//! |  Plutonium ... [Get Plutonium]      |
//! +-------------------------------------+
//! ```
//!
//! The gallery is a modal over "Camera preview", in both places the preview is drawn (the
//! call's and the settings' camera test), while the store's gallery is open
//! (`Backgrounds::gallery_open`) and the preview is. The store keeps the gallery's rules
//! (`flaxative_core::voice::camera::backgrounds`): picking a tile stores the choice and
//! closes the gallery; adding under the limit imports, at the limit of one asks "Replace
//! background?", above it says the maximum; removing the chosen one chooses "No background".
//!
//! - **Tiles** are 16:9 with a 2 px border, the chosen one in `--brand-primary-foreground`
//!   with the check badge. Built-in tiles show their icon (filled when chosen) and name. A
//!   custom tile is the [`video`] widget on `VideoKey::CameraBackground { id }`, covering the
//!   tile: the runtime publishes the background's first frame there (spec §5.3, D15); while
//!   no frame is on the bus it says "Failed to load" with "Try again", which asks the store
//!   for the list again (`BackgroundAction::OpenGallery`), and with it the thumbnails.
//! - **Limit 1**: the one custom background (the newest), with "Replace background" and
//!   "Remove background" on hover; or the dashed "Upload custom background" placeholder;
//!   then "No background" and "Blur" in two columns.
//! - **Limit above 1**: one grid, three columns from a 1024 px wide window, two from 640 px,
//!   one below (`.premiumGrid`): "No background", "Blur", "Upload", then the custom ones,
//!   newest first, each with a trash button on hover and a context menu with the one danger
//!   item "Remove background".
//! - **Upload** opens the file dialog filtered to [`ACCEPTED_EXTENSIONS`] ([`FILE_FILTER`]);
//!   the file picked, or the first file dropped on the window while the gallery is open,
//!   goes to the store as `BackgroundAction::Add`. While files are dragged over the window,
//!   "Drop to upload background" covers the tiles.
//! - **Under the tiles**: the counter ([`counter`]) and "Max size: 10 MB."; at the limit of
//!   one where the client shows premium features (`Session::premium_features`, as the camera
//!   quality's premium card), the upsell, whose "Get Plutonium" opens Settings → Plutonium as
//!   that card's does.
//! - **Notices**: an error is the original's generic error modal ("Something went wrong" and
//!   the store's message); "Replace background?" is a confirm with "Cancel" and "Replace";
//!   toasts (uploaded, replaced, removed) join the client's toast ([`take_toast`]).
//!
//! - **A GIF** (plan Task 14, spec §5.3, D10): where the instance has a GIF provider
//!   (`Session::gif`), the grid has the provider's tile (named after it) after "Upload"; at
//!   the limit of one, the custom background has "Replace with a GIF" between its two
//!   buttons, and the placeholder "or pick a GIF from {provider}" under its title. Each opens
//!   "Choose a GIF", the GIF picker in its select mode as #1568 uses it for a community icon
//!   ([`overview::gif_picker_modal`]). The GIF picked is downloaded by the shell from the
//!   media host ([`download`]: `ImageLoader::download`, at most 10 MiB, then
//!   `LocalFiles::keep_downloaded`) and goes to the store as an upload does
//!   (`BackgroundAction::Add`): the store's rules (the confirm at the limit of one, the
//!   maximum) follow it. A GIF that cannot be had says the upload's error,
//!   "Failed to upload background image. Try again." (`handlePickGifClick`).

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use flaxative_core::chat::GifView;
use flaxative_core::chat::port::FileRef;
use flaxative_core::voice::camera::CameraAction;
use flaxative_core::voice::camera::backgrounds::{
    ADD_FAILED, BackgroundAction, BackgroundId, GalleryNotice, MAX_BACKGROUND_BYTES, MediaKind,
    REPLACE_BODY, REPLACE_BUTTON, REPLACE_TITLE, effective_background, max_backgrounds,
};
use flaxative_core::voice::settings::CameraBackground;
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_i18n::{msg, t, tf};
use flaxative_video::{FrameBus, VideoKey};
use iced::advanced::layout;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, Row, button, column, container, hover, mouse_area, responsive, row, space, stack, svg,
    text,
};
use iced::{
    Center, Color, Element as IcedElement, Event, Fill, Length, Padding, Point, Rectangle, Size,
    Vector, border, mouse,
};

use super::camera_preview::CANCEL;
use super::expressions::gifs;
use super::media;
use super::message_actions::confirm::SOMETHING_WENT_WRONG;
use super::modals::centre_lines;
use super::modals::upload_errors::ErrorModal;
use super::modals::voice_refusal;
use crate::Element;
use crate::files::{FileFilter, LocalFiles};
use crate::images::ImageLoader;
use crate::screens::entity_settings::guild::overview;
use crate::screens::login::centred;
use crate::screens::settings::voice_video::screenshare::PREMIUM_PRODUCT;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::button as buttons;
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::covered::covered;
use crate::widgets::modal;
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::video::{Fit, video};

/// `CHOOSE_BACKGROUND_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:128`): the title.
pub const CHOOSE_BACKGROUND: &str = msg!("Choose background");
/// `NO_BACKGROUND_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:69`).
pub const NO_BACKGROUND: &str = msg!("No background");
/// `BLUR_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:77`).
pub const BLUR: &str = msg!("Blur");
/// `UPLOAD_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:85`): the grid's upload tile.
pub const UPLOAD: &str = msg!("Upload");
/// `REPLACE_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:81`): the upload tile at the limit
/// of one with one stored, and the confirm's button.
pub const REPLACE: &str = REPLACE_BUTTON;
/// `UPLOAD_CUSTOM_BACKGROUND_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:140, 924`).
pub const UPLOAD_CUSTOM_BACKGROUND: &str = msg!("Upload custom background");
/// `REPLACE_BACKGROUND_2_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:136`).
pub const REPLACE_BACKGROUND: &str = msg!("Replace background");
/// `REMOVE_BACKGROUND_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:64`).
pub const REMOVE_BACKGROUND: &str = msg!("Remove background");
/// `MAX_BACKGROUND_SIZE_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:57`), with the
/// original's `formatFileSize` of 10 MiB, in English ([`max_size`] draws it in the interface
/// language).
pub const MAX_SIZE: &str = "Max size: 10 MB.";
/// [`MAX_SIZE`]'s message, with [`MAX_SIZE_LABEL`].
const MAX_SIZE_MESSAGE: &str = msg!("Max size: {BACKGROUND_MEDIA_MAX_SIZE_LABEL}.");
/// The original's `formatFileSize` of 10 MiB, in [`MAX_SIZE_MESSAGE`].
const MAX_SIZE_LABEL: &str = "10 MB";

/// "Max size: 10 MB.", in the interface language.
#[must_use]
pub fn max_size() -> String {
    tf!(
        MAX_SIZE_MESSAGE,
        BACKGROUND_MEDIA_MAX_SIZE_LABEL = MAX_SIZE_LABEL
    )
}
/// `BackgroundImageGalleryModal.tsx:790`.
pub const DROP_TO_UPLOAD: &str = msg!("Drop to upload background");
/// `BackgroundImageGalleryModal.tsx:312`.
pub const FAILED_TO_LOAD: &str = msg!("Failed to load");
/// `TRY_AGAIN_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:75`).
pub const TRY_AGAIN: &str = msg!("Try again");
/// `BackgroundImageGalleryModal.tsx:1007-1009`: the upsell's text.
pub const UPSELL_DESCRIPTION: &str = msg!(
    "Upgrade to store up to 15 custom backgrounds and unlock HD video quality, higher frame rates, and more."
);

/// `REPLACE_WITH_A_GIF_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:154`): the GIF button
/// of the custom background at the limit of one.
pub const REPLACE_WITH_A_GIF: &str = msg!("Replace with a GIF");
/// `CHOOSE_A_GIF_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:145`): the GIF picker's title.
pub const CHOOSE_A_GIF: &str = overview::CHOOSE_A_GIF;
/// The GIF's file type for the store (`keep_downloaded`).
const GIF_TYPE: &str = "image/gif";

/// `OR_PICK_A_GIF_FROM_PROVIDER_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:149`): the
/// link under "Upload custom background", in the interface language.
#[must_use]
pub fn or_pick_a_gif(provider: &str) -> String {
    tf!(
        "or pick a GIF from {gifProviderName}",
        gifProviderName = provider
    )
}

/// The instance's GIF provider by name (`RuntimeConfig.gifProviderDisplayName`, "GIFs" when
/// it names none); `None` on an instance without GIFs, where the gallery offers none.
#[must_use]
pub fn gif_provider(app: &App) -> Option<String> {
    app.session.gif.as_ref()?;
    Some(
        flaxative_core::selectors::gif_picker(app)
            .provider_name
            .unwrap_or_else(|| overview::GIF_PROVIDER_FALLBACK.to_owned()),
    )
}

/// `ALLOWED_FILE_EXTENSIONS` (`BackgroundImageGalleryModal.tsx:185`): what the file dialog
/// shows. The store decides by the bytes (spec §7).
pub const ACCEPTED_EXTENSIONS: [&str; 7] = ["jpg", "jpeg", "png", "gif", "webp", "mp4", "webm"];
/// The open dialog's filter for "Upload".
pub const FILE_FILTER: FileFilter = FileFilter {
    name: msg!("Backgrounds"),
    extensions: &ACCEPTED_EXTENSIONS,
};

/// `UNLOCK_MORE_BACKGROUNDS_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:73`), in the
/// interface language.
#[must_use]
pub fn unlock_more(product: &str) -> String {
    tf!(
        "Unlock more backgrounds with {premiumProductName}",
        premiumProductName = product
    )
}

/// `GET_PREMIUM_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:815`), in the interface
/// language.
#[must_use]
pub fn get_premium(product: &str) -> String {
    tf!("Get {premiumProductName}", premiumProductName = product)
}

/// `CUSTOM_BACKGROUND(S)_DESCRIPTOR` (`BackgroundImageGalleryModal.tsx:144-155`): "1 / 15
/// custom background", "3 / 15 custom backgrounds"; in the interface language.
#[must_use]
pub fn counter(count: u32, max: u32) -> String {
    tf!(
        "{backgroundCount} / {maxBackgroundImages} {backgroundCount, plural, one {custom background} other {custom backgrounds}}",
        backgroundCount = count,
        maxBackgroundImages = max
    )
}

/// `.root.medium { width: 37.5rem }`.
const WIDTH: f32 = 600.0;
/// The content's width: the card less `.content { padding: 0 1rem }`.
const CONTENT_WIDTH: f32 = WIDTH - 2.0 * modal::CONTENT_PADDING;
/// `.selectionSection { gap: 1rem }`.
const SECTION_GAP: f32 = 16.0;
/// `.freeUserContainer`, `.builtInGrid`, `.premiumGrid { gap: 0.75rem }`.
const TILE_GAP: f32 = 12.0;
/// `.backgroundItem { border: 0.125rem solid; border-radius: 0.5rem }`.
const TILE_BORDER: f32 = 2.0;
const TILE_RADIUS: f32 = 8.0;
/// `.backgroundItemIcon`: `remFromPx(24)`; `.backgroundItemInner { gap: 0.5rem }`.
const TILE_ICON: f32 = 24.0;
const TILE_INNER_GAP: f32 = 8.0;
/// `.backgroundItemName { font-weight: 500; font-size: 0.875rem }`.
const NAME_SIZE: f32 = 14.0;
/// `.selectedBadge { top: 0.5rem; inset-inline-start: 0.5rem; padding: 0.375rem }` round,
/// its check 16 px.
const BADGE_INSET: f32 = 8.0;
const BADGE_PADDING: f32 = 6.0;
const BADGE_ICON: f32 = 16.0;
/// `.deleteButton`, `.actionButton`: 2 rem round, 0.5 rem from the corner, 16 px icon;
/// `.actionButtons { gap: 0.5rem }`.
const ACTION_SIZE: f32 = 32.0;
const ACTION_ICON: f32 = 16.0;
const ACTION_INSET: f32 = 8.0;
const ACTION_GAP: f32 = 8.0;
/// `.gifLinkButton { margin-top: 0.25rem; font-size: 0.75rem }`.
const GIF_LINK_GAP: f32 = 4.0;
const GIF_LINK_SIZE: f32 = 12.0;
/// `.uploadIcon`: `remFromPx(48)`; `.uploadPlaceholderContent { gap: 0.75rem }`.
const UPLOAD_ICON: f32 = 48.0;
const UPLOAD_GAP: f32 = 12.0;
/// The dashes of a 2 px dashed border, as a browser draws them (as the soundboard's drop
/// zone).
const DASH: f32 = 6.0;
const DASH_GAP: f32 = 4.0;
/// `.errorContainer { padding: 1rem; gap: 0.5rem }`, its icon 24 px, `.errorText`
/// `0.75rem`, `.errorButton { padding: 0.25rem 0.5rem; border-radius: 0.25rem }`.
const ERROR_PADDING: f32 = 16.0;
const ERROR_GAP: f32 = 8.0;
const ERROR_ICON: f32 = 24.0;
const ERROR_TEXT_SIZE: f32 = 12.0;
/// `.statsText { font-size: 0.875rem }`; `.infoText { font-size: 0.75rem }`.
const STATS_SIZE: f32 = 14.0;
const INFO_SIZE: f32 = 12.0;
/// `.premiumUpsell { border: 1px; border-radius: 0.5rem; padding: 1rem }`, `.premiumHeader
/// { gap: 0.5rem; margin-bottom: 0.5rem }`, its atom 18 px, `.premiumDesc { margin-bottom:
/// 0.75rem }`.
const UPSELL_PADDING: f32 = 16.0;
const UPSELL_HEADER_GAP: f32 = 8.0;
const UPSELL_ICON: f32 = 18.0;
const UPSELL_TITLE_GAP: f32 = 8.0;
const UPSELL_DESC_GAP: f32 = 12.0;
/// `Button small`: 2.125 rem high, `0.375rem 0.625rem` padding.
const SMALL_BUTTON_HEIGHT: f32 = 34.0;
/// `.dragIcon`: `remFromPx(48)` bold; `.dragText { font-size: 1.125rem; font-weight: 500 }`;
/// `.dragContent { gap: 0.5rem }`.
const DRAG_ICON: f32 = 48.0;
const DRAG_TEXT_SIZE: f32 = 18.0;
const DRAG_GAP: f32 = 8.0;
/// `.premiumGrid`'s media queries: two columns from 640 px, three from 1024 px.
const TWO_COLUMNS_FROM: f32 = 640.0;
const THREE_COLUMNS_FROM: f32 = 1024.0;

/// A tile of the gallery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tile {
    /// "No background".
    None,
    /// "Blur".
    Blur,
    /// "Upload", or "Replace" at the limit of one with one stored.
    Upload { replace: bool },
    /// A custom background, its thumbnail from the bus.
    Custom { id: BackgroundId, kind: MediaKind },
    /// The GIF provider's tile, named after it ([`GalleryModel::gif_provider`]): "Choose a
    /// GIF".
    Gif,
}

/// The gallery's two layouts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layout {
    /// The limit is one: the custom background (or the upload placeholder) over the built-in
    /// tiles ([`GalleryModel::tiles`]: "No background" and "Blur").
    One { custom: Option<BackgroundId> },
    /// Any other limit: one grid of [`GalleryModel::tiles`].
    Grid,
}

/// What the gallery shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GalleryModel {
    pub layout: Layout,
    pub tiles: Vec<Tile>,
    /// The background in use (an id the gallery does not hold is "No background").
    pub selected: CameraBackground,
    /// The custom backgrounds stored.
    pub count: u32,
    /// `max_custom_backgrounds` for the account.
    pub max: u32,
    /// The premium product's name, where the upsell is shown.
    pub upsell: Option<String>,
    /// The store's error or confirm (toasts are not the gallery's to draw).
    pub notice: Option<GalleryNotice>,
    /// Files are dragged over the window: "Drop to upload background".
    pub dropping: bool,
    /// The instance's GIF provider by name ([`gif_provider`]); `None` without GIFs, and
    /// then no GIF tile or action.
    pub gif_provider: Option<String>,
}

/// The gallery while the store has it open over the preview; `None` otherwise.
#[must_use]
pub fn model(app: &App) -> Option<GalleryModel> {
    let backgrounds = &app.machine.voice.backgrounds;
    if !backgrounds.gallery_open || !app.voice.camera.preview_open() {
        return None;
    }
    let entries = &backgrounds.entries;
    let max = max_backgrounds(app);
    let count = u32::try_from(entries.len()).unwrap_or(u32::MAX);
    let provider = gif_provider(app);
    let (layout, tiles) = if max == 1 {
        (
            Layout::One {
                custom: entries.first().map(|entry| entry.id.clone()),
            },
            vec![Tile::None, Tile::Blur],
        )
    } else {
        let mut tiles = vec![
            Tile::None,
            Tile::Blur,
            Tile::Upload {
                replace: max == 1 && count >= 1,
            },
        ];
        if provider.is_some() {
            tiles.push(Tile::Gif);
        }
        tiles.extend(entries.iter().map(|entry| Tile::Custom {
            id: entry.id.clone(),
            kind: entry.kind,
        }));
        (Layout::Grid, tiles)
    };
    Some(GalleryModel {
        layout,
        tiles,
        selected: effective_background(&app.machine.voice.settings.video, entries),
        count,
        max,
        upsell: (max == 1 && app.session.premium_features).then(|| PREMIUM_PRODUCT.to_owned()),
        notice: notice(app),
        dropping: false,
        gif_provider: provider,
    })
}

/// The store's error or confirm while the preview is open, with the gallery open or not (an
/// add answered after the gallery closed still says why it failed).
#[must_use]
pub fn notice(app: &App) -> Option<GalleryNotice> {
    if !app.voice.camera.preview_open() {
        return None;
    }
    app.machine
        .voice
        .backgrounds
        .notice
        .clone()
        .filter(|notice| !matches!(notice, GalleryNotice::Toast(_)))
}

/// A GIF picked in "Choose a GIF", for the shell to download ([`State::take_download_request`],
/// then [`download`]): its files in the original's order, the first that comes whole wins.
#[derive(Clone, PartialEq, Eq)]
pub struct GifDownload {
    pub urls: Vec<url::Url>,
    /// `{id}.gif`, the id made safe ([`overview::gif_file_name`]).
    pub name: String,
    /// At most this many bytes: a background's limit, 10 MiB.
    pub max: u64,
}

impl fmt::Debug for GifDownload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // No URL or name: what the user picked is not logged.
        f.debug_struct("GifDownload")
            .field("urls", &self.urls.len())
            .field("max", &self.max)
            .finish_non_exhaustive()
    }
}

/// What the gallery keeps in the window: its context menu, a drag over the window, the open
/// dialog it asks for, the toast it showed last, and "Choose a GIF" with its download.
#[derive(Clone, Default)]
pub struct State {
    /// The custom background whose context menu is open, and where (window coordinates).
    pub menu: Option<(BackgroundId, Point)>,
    /// Files are dragged over the window.
    pub dragging: bool,
    /// "Upload" was pressed: the shell opens the dialog ([`State::take_pick_request`]).
    pick: bool,
    /// The first file of the drop under way.
    dropped: Option<PathBuf>,
    /// The toast shown last, while the store still holds it.
    toasted: Option<&'static str>,
    /// "Choose a GIF", while open: its picker's scroll and hovered tile.
    pub gif: Option<gifs::State>,
    /// The GIF picked, until the shell takes it.
    download: Option<GifDownload>,
    /// A picked GIF could not be had: the upload's error, until dismissed.
    pub gif_failed: bool,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // No path: paths are never logged.
        f.debug_struct("State")
            .field("menu", &self.menu)
            .field("dragging", &self.dragging)
            .field("pick", &self.pick)
            .field("dropped", &self.dropped.is_some())
            .field("toasted", &self.toasted)
            .field("gif", &self.gif.is_some())
            .field("download", &self.download)
            .field("gif_failed", &self.gif_failed)
            .finish()
    }
}

impl State {
    /// Whether "Upload" asked for the open dialog since the last call.
    pub fn take_pick_request(&mut self) -> bool {
        std::mem::take(&mut self.pick)
    }

    /// The GIF picked in "Choose a GIF", once (the shell downloads it, [`download`]).
    pub fn take_download_request(&mut self) -> Option<GifDownload> {
        self.download.take()
    }

    /// The gallery closed: "Choose a GIF" and its error go with it.
    pub fn closed(&mut self) {
        self.menu = None;
        self.dragging = false;
        self.gif = None;
        self.gif_failed = false;
    }

    /// Files are dragged over the window.
    pub fn hovered(&mut self) {
        self.dragging = true;
    }

    /// The drag left the window.
    pub fn left(&mut self) {
        self.dragging = false;
    }

    /// A file of a drop: the first is kept, the others are left out (`handleDrop` takes
    /// `files[0]`). Whether it is the first.
    pub fn dropped(&mut self, path: PathBuf) -> bool {
        self.dragging = false;
        if self.dropped.is_some() {
            return false;
        }
        self.dropped = Some(path);
        true
    }

    /// The first file of the drop that ended.
    pub fn take_drop(&mut self) -> Option<PathBuf> {
        self.dropped.take()
    }
}

/// Whether a file dropped on the window is the gallery's: while it is open.
#[must_use]
pub fn takes_drops(app: &App) -> bool {
    model(app).is_some()
}

/// The store's toast (uploaded, replaced, removed) when it was not shown yet; `None`
/// otherwise. Remembers it in `state`, so each shows once; the shell then dismisses it in
/// the store, so the same toast twice in a row shows twice.
pub fn take_toast(state: &mut State, app: &App) -> Option<&'static str> {
    let toast = match &app.machine.voice.backgrounds.notice {
        Some(GalleryNotice::Toast(toast)) => Some(*toast),
        _ => None,
    };
    if toast == state.toasted {
        return None;
    }
    state.toasted = toast;
    toast
}

/// What the user did in the gallery.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A tile was picked ("No background", "Blur", a custom one).
    Select(CameraBackground),
    /// "Upload", "Replace", "Upload custom background", "Replace background": the dialog.
    Upload,
    /// The dialog answered, or a drop was named: the file, if any.
    Picked(Option<FileRef>),
    /// "Remove background" (the trash, the context menu, the action button).
    Remove(BackgroundId),
    /// A custom tile was right-pressed at this point (window coordinates).
    OpenMenu(BackgroundId, Point),
    /// A click beside the context menu.
    CloseMenu,
    /// "Try again" of a tile that failed to load.
    Retry,
    /// The X, the backdrop or Escape.
    Close,
    /// "Replace" in "Replace background?".
    ConfirmReplace,
    /// "Cancel", the X, the backdrop or Escape of "Replace background?".
    CancelReplace,
    /// The error modal was closed.
    DismissNotice,
    /// The upsell's "Get Plutonium".
    GetPremium,
    /// The GIF tile, "Replace with a GIF", "or pick a GIF from …": "Choose a GIF".
    ChooseGif,
    /// What the user did in "Choose a GIF"'s picker.
    Gif(gifs::Message),
    /// "Choose a GIF"'s X, its backdrop or Escape.
    CloseGif,
    /// The GIF picked could not be downloaded or kept.
    GifFailed,
    /// Its error was closed.
    DismissGifFailed,
}

/// What the store has to hear of `message`; `state` keeps the menu and the dialog asked for.
#[must_use]
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let tell = |action| vec![UserAction::CameraBackground(action)];
    match message {
        Message::Select(choice) => {
            state.menu = None;
            tell(BackgroundAction::Select(choice))
        }
        Message::Upload => {
            state.menu = None;
            state.pick = true;
            Vec::new()
        }
        Message::Picked(Some(file)) => tell(BackgroundAction::Add(file)),
        Message::Picked(None) => Vec::new(),
        Message::Remove(id) => {
            state.menu = None;
            tell(BackgroundAction::Remove(id))
        }
        Message::OpenMenu(id, at) => {
            state.menu = Some((id, at));
            Vec::new()
        }
        Message::CloseMenu => {
            state.menu = None;
            Vec::new()
        }
        Message::Retry => tell(BackgroundAction::OpenGallery),
        Message::Close => {
            state.menu = None;
            tell(BackgroundAction::CloseGallery)
        }
        Message::ConfirmReplace => tell(BackgroundAction::ConfirmReplace),
        Message::CancelReplace => tell(BackgroundAction::CancelReplace),
        Message::DismissNotice => tell(BackgroundAction::DismissNotice),
        // `PremiumModalCommands.open()`: as the premium card of the video settings, Settings
        // → Plutonium, which the gallery and the preview leave for.
        Message::GetPremium => {
            state.menu = None;
            vec![
                UserAction::CameraBackground(BackgroundAction::CloseGallery),
                UserAction::Camera(CameraAction::ClosePreview),
                UserAction::OpenSettings(Some(SettingsTab::Plutonium)),
            ]
        }
        // `handlePickGifClick`: the GIF picker opens on its default view, as the expression
        // picker's GIFs tab does when it shows. The store's rules follow the GIF's add.
        Message::ChooseGif => {
            state.menu = None;
            if gif_provider(app).is_none() {
                return Vec::new();
            }
            state.gif = Some(gifs::State::default());
            vec![UserAction::OpenGifView(GifView::Default)]
        }
        Message::Gif(message) => gif_message(state, app, message),
        Message::CloseGif => {
            state.gif = None;
            Vec::new()
        }
        Message::GifFailed => {
            state.gif_failed = true;
            Vec::new()
        }
        Message::DismissGifFailed => {
            state.gif_failed = false;
            Vec::new()
        }
    }
}

/// A message of "Choose a GIF"'s picker: the store hears its searches and views; a pick
/// closes it and asks the shell for the GIF's file.
fn gif_message(state: &mut State, app: &App, message: gifs::Message) -> Vec<UserAction> {
    let Some(picker) = state.gif.as_mut() else {
        return Vec::new();
    };
    match gifs::update(picker, message, app) {
        gifs::Outcome::Store(actions) => actions,
        // Saved media are not the provider's GIFs: the favourites view stays as it is.
        gifs::Outcome::SavedMedia => Vec::new(),
        gifs::Outcome::Pick(pick_id) => {
            state.gif = None;
            match overview::chosen_gif(app, &pick_id) {
                Some((urls, name)) if !urls.is_empty() => {
                    state.download = Some(GifDownload {
                        urls,
                        name,
                        max: MAX_BACKGROUND_BYTES,
                    });
                }
                _ => state.gif_failed = true,
            }
            Vec::new()
        }
    }
}

/// The shell's half of a picked GIF, with its injected ports (the crate does no I/O): the
/// first of `request`'s files that `loader` downloads whole from the media host, within its
/// limit, kept by `files` as the GIF's file, then [`Message::Picked`] with it; or
/// [`Message::GifFailed`] (`downloadGifAsVideoOrImageFile`, then `processFileUpload`).
pub async fn download(
    loader: Arc<dyn ImageLoader>,
    files: Arc<dyn LocalFiles>,
    request: GifDownload,
) -> Message {
    let GifDownload { urls, name, max } = request;
    for url in urls {
        if let Ok(bytes) = loader.download(url, max).await
            && !bytes.is_empty()
            && bytes.len() as u64 <= max
        {
            return match files.keep_downloaded(bytes, name, GIF_TYPE.to_owned()) {
                Some(file) => Message::Picked(Some(file)),
                None => Message::GifFailed,
            };
        }
    }
    Message::GifFailed
}

/// The previews of "Choose a GIF"'s tiles in view, which load; and those that play.
#[must_use]
pub fn gif_wanted(app: &App, state: &State) -> (Vec<url::Url>, Vec<url::Url>) {
    match &state.gif {
        Some(picker) if model(app).is_some() => overview::gif_picker_wanted(app, picker),
        _ => (Vec::new(), Vec::new()),
    }
}

/// `base` (the screen with "Camera preview" over it) with the gallery over it while it is
/// open, "Choose a GIF" over that while it is open, a GIF's error over that, and the store's
/// error or confirm over all. Thumbnails and the GIF previews come from `media`.
pub fn layer<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let base = match model(app) {
        Some(mut gallery) => {
            gallery.dropping = state.dragging;
            gallery.notice = None;
            let screen = over(base, &gallery, state, Some(&media.frames), wrap.clone());
            let screen = match &state.gif {
                Some(picker) => {
                    let card = overview::gif_picker_modal(
                        app,
                        picker,
                        media,
                        Message::Gif,
                        Message::CloseGif,
                    )
                    .map(wrap.clone());
                    modal::over(screen, card, wrap(Message::CloseGif))
                }
                None => stack![screen].into(),
            };
            if state.gif_failed {
                gif_failed_over(screen, wrap.clone())
            } else {
                stack![screen].into()
            }
        }
        None => stack![base].into(),
    };
    match notice(app) {
        Some(notice) => notice_over(base, &notice, wrap),
        None => stack![base].into(),
    }
}

/// How many columns the grid has in a window `width` wide (`.premiumGrid`).
#[must_use]
pub fn columns(width: f32) -> usize {
    if width >= THREE_COLUMNS_FROM {
        3
    } else if width >= TWO_COLUMNS_FROM {
        2
    } else {
        1
    }
}

/// `base` with the gallery of `model` over it; thumbnails read from `frames`. The model's
/// notice is drawn over it ([`notice_over`]).
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &GalleryModel,
    state: &State,
    frames: Option<&FrameBus>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let gallery = model.clone();
    let bus = frames.cloned();
    let on = wrap.clone();
    // The grid's columns follow the window's width, as the original's media queries do.
    let layer = responsive(move |window| {
        let close = on(Message::Close);
        // `Modal.Root size="medium"`; its content scrolls under the header.
        let card = modal::card_scrolling(
            t(CHOOSE_BACKGROUND),
            Some(close.clone()),
            content(&gallery, columns(window.width), bus.as_ref(), on.clone()),
            Vec::new(),
            WIDTH,
            modal::MEDIUM_MIN_HEIGHT,
        );
        modal::over(space().width(Fill).height(Fill).into(), card, close)
    });
    let mut screen: Element<'a, M> = stack![covered(base), layer].into();
    if let Some((id, anchor)) = &state.menu {
        let remove = wrap(Message::Remove(id.clone()));
        let close = wrap(Message::CloseMenu);
        let on_submenu = close.clone();
        screen = context_menu::view(
            screen,
            Menu {
                items: vec![Item::Action {
                    label: t(REMOVE_BACKGROUND).to_owned(),
                    on_press: remove,
                    danger: true,
                    hint: None,
                    disabled: false,
                    icon: None,
                }],
                anchor: *anchor,
                open_submenu: None,
                on_submenu: Box::new(move |_| on_submenu.clone()),
                on_close: close,
            },
        );
    }
    match &model.notice {
        Some(notice) => notice_over(screen, notice, wrap),
        None => screen,
    }
}

/// `base` with the store's notice over it: "Something went wrong" and the message
/// (`showGenericErrorModal`), or "Replace background?" (`ConfirmModal`).
pub fn notice_over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    notice: &GalleryNotice,
    wrap: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    match notice {
        GalleryNotice::Error(message) => voice_refusal::over(
            base,
            &ErrorModal {
                title: t(SOMETHING_WENT_WRONG).to_owned(),
                description: message.clone(),
            },
            wrap(Message::DismissNotice),
        ),
        GalleryNotice::ConfirmReplace => {
            let cancel = wrap(Message::CancelReplace);
            let card = modal::card(
                t(REPLACE_TITLE),
                Some(cancel.clone()),
                modal::description(t(REPLACE_BODY).to_owned()),
                vec![
                    buttons::secondary(t(CANCEL))
                        .on_press(cancel.clone())
                        .into(),
                    buttons::primary(t(REPLACE))
                        .width(Length::Shrink)
                        .on_press(wrap(Message::ConfirmReplace))
                        .into(),
                ],
                modal::SMALL,
            );
            modal::over(base, card, cancel)
        }
        GalleryNotice::Toast(_) => base,
    }
}

/// `base` with the error of a GIF that could not be had (`handlePickGifClick`'s
/// `showGenericErrorModal`): "Something went wrong", "Failed to upload background image. Try
/// again.".
pub fn gif_failed_over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    wrap: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    voice_refusal::over(
        base,
        &ErrorModal {
            title: t(SOMETHING_WENT_WRONG).to_owned(),
            description: t(ADD_FAILED).to_owned(),
        },
        wrap(Message::DismissGifFailed),
    )
}

/// `.selectionSection`: the tiles, the counter, the size and the upsell; the drop target over
/// them while files are dragged.
fn content<'a, M: Clone + 'a>(
    model: &GalleryModel,
    columns: usize,
    frames: Option<&FrameBus>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let tiles: Element<'a, M> = match &model.layout {
        Layout::One { custom } => {
            let (width, height) = tile_size(1);
            let top = match custom {
                Some(id) => single_custom(id, model, frames, width, height, wrap.clone()),
                None => upload_placeholder(
                    width,
                    height,
                    model.gif_provider.as_deref(),
                    wrap(Message::Upload),
                    wrap(Message::ChooseGif),
                ),
            };
            let built_ins = grid(model, 2, frames, &wrap);
            column![top, built_ins].spacing(TILE_GAP).into()
        }
        Layout::Grid => grid(model, columns, frames, &wrap),
    };
    let mut section = Column::new()
        .spacing(SECTION_GAP)
        .push(tiles)
        .push(centred(
            text(counter(model.count, model.max))
                .size(STATS_SIZE)
                .style(muted),
        ))
        .push(centred(text(max_size()).size(INFO_SIZE).style(muted)));
    if let Some(product) = &model.upsell {
        section = section.push(upsell(product, wrap(Message::GetPremium)));
    }
    if model.dropping {
        stack![section, drop_target()].into()
    } else {
        section.into()
    }
}

/// The width and height of a tile in a grid of `columns`.
fn tile_size(columns: usize) -> (f32, f32) {
    let count = u16::try_from(columns.max(1)).unwrap_or(1);
    let gaps = f32::from(count - 1) * TILE_GAP;
    let width = ((CONTENT_WIDTH - gaps) / f32::from(count)).floor();
    (width, width * 9.0 / 16.0)
}

/// The model's tiles in rows of `columns`.
fn grid<'a, M: Clone + 'a>(
    model: &GalleryModel,
    columns: usize,
    frames: Option<&FrameBus>,
    wrap: &(impl Fn(Message) -> M + Clone + 'a),
) -> Element<'a, M> {
    let columns = columns.max(1);
    let (width, height) = tile_size(columns);
    let mut rows = Column::new().spacing(TILE_GAP);
    for chunk in model.tiles.chunks(columns) {
        let mut line = Row::new().spacing(TILE_GAP);
        for tile in chunk {
            line = line.push(tile_view(tile, model, frames, width, height, wrap.clone()));
        }
        for _ in chunk.len()..columns {
            line = line.push(space().width(width).height(height));
        }
        rows = rows.push(line);
    }
    rows.into()
}

/// One tile of the grid.
fn tile_view<'a, M: Clone + 'a>(
    tile: &Tile,
    model: &GalleryModel,
    frames: Option<&FrameBus>,
    width: f32,
    height: f32,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    match tile {
        Tile::None => built_in(
            if model.selected == CameraBackground::None {
                IconName::EyeSlash
            } else {
                IconName::EyeSlashRegular
            },
            t(NO_BACKGROUND),
            model.selected == CameraBackground::None,
            width,
            height,
            wrap(Message::Select(CameraBackground::None)),
        ),
        Tile::Blur => built_in(
            if model.selected == CameraBackground::Blur {
                IconName::Sparkle
            } else {
                IconName::SparkleRegular
            },
            t(BLUR),
            model.selected == CameraBackground::Blur,
            width,
            height,
            wrap(Message::Select(CameraBackground::Blur)),
        ),
        Tile::Upload { replace } => built_in(
            IconName::PlusRegular,
            if *replace { t(REPLACE) } else { t(UPLOAD) },
            false,
            width,
            height,
            wrap(Message::Upload),
        ),
        // `handleBackgroundSelect`: the provider's tile opens "Choose a GIF".
        Tile::Gif => built_in(
            IconName::GifRegular,
            model
                .gif_provider
                .clone()
                .unwrap_or_else(|| overview::GIF_PROVIDER_FALLBACK.to_owned()),
            false,
            width,
            height,
            wrap(Message::ChooseGif),
        ),
        Tile::Custom { id, .. } => {
            let selected = model.selected == CameraBackground::Image(id.clone());
            let face = custom_face(id, frames, width, height, wrap.clone());
            let loaded = has_frame(id, frames);
            // `.deleteButton`: on hover, not while it failed to load.
            let top: Element<'a, M> = if loaded {
                stack![
                    hover_veil(width, height, true),
                    container(action_button(
                        IconName::TrashBold,
                        t(REMOVE_BACKGROUND),
                        wrap(Message::Remove(id.clone())),
                    ))
                    .width(width)
                    .height(height)
                    .align_right(width)
                    .padding(ACTION_INSET),
                ]
                .into()
            } else {
                space().width(width).height(height).into()
            };
            let tile = framed(hover(face, top), selected, width, height);
            let menu_id = id.clone();
            let on_menu = wrap.clone();
            menu_press(
                mouse_area(tile)
                    .on_press(wrap(Message::Select(CameraBackground::Image(id.clone())))),
                move |at| on_menu(Message::OpenMenu(menu_id.clone(), at)),
            )
        }
    }
}

/// Whether the bus has the thumbnail of `id`.
fn has_frame(id: &BackgroundId, frames: Option<&FrameBus>) -> bool {
    frames.is_some_and(|frames| {
        frames
            .generation(&VideoKey::CameraBackground { id: id.0.clone() })
            .is_some()
    })
}

/// The picture of a custom tile: its thumbnail covering the tile, or "Failed to load" and
/// "Try again" while the bus has none.
fn custom_face<'a, M: Clone + 'a>(
    id: &BackgroundId,
    frames: Option<&FrameBus>,
    width: f32,
    height: f32,
    wrap: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    match frames.filter(|_| has_frame(id, frames)) {
        Some(frames) => container(video(
            frames,
            VideoKey::CameraBackground { id: id.0.clone() },
            Fit::Cover,
        ))
        .width(width)
        .height(height)
        .clip(true)
        .into(),
        None => failed(width, height, wrap(Message::Retry)),
    }
}

/// `.errorContainer`: the warning, "Failed to load" and "Try again".
fn failed<'a, M: Clone + 'a>(width: f32, height: f32, retry: M) -> Element<'a, M> {
    let again = button(
        text(t(TRY_AGAIN))
            .size(ERROR_TEXT_SIZE)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
    )
    .padding(Padding {
        top: 4.0,
        right: 8.0,
        bottom: 4.0,
        left: 8.0,
    })
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        button::Style {
            background: Some(
                match status {
                    button::Status::Hovered | button::Status::Pressed => {
                        colors.background_modifier_hover
                    }
                    _ => colors.background_modifier_accent,
                }
                .into(),
            ),
            border: border::rounded(4.0),
            ..button::Style::default()
        }
    })
    .on_press(retry);
    container(
        column![
            svg(icons::svg(IconName::WarningCircle))
                .width(ERROR_ICON)
                .height(ERROR_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().status_danger),
                }),
            centre_lines(text(t(FAILED_TO_LOAD)).size(ERROR_TEXT_SIZE).style(muted)),
            again,
        ]
        .spacing(ERROR_GAP)
        .align_x(Center),
    )
    .width(width)
    .height(height)
    .padding(ERROR_PADDING)
    .center(Fill)
    .style(secondary_background)
    .into()
}

/// The custom background of the limit of one, with "Replace background" and "Remove
/// background" on hover (`.customBackgroundWrapper:hover .actionButtons`).
fn single_custom<'a, M: Clone + 'a>(
    id: &BackgroundId,
    model: &GalleryModel,
    frames: Option<&FrameBus>,
    width: f32,
    height: f32,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let selected = model.selected == CameraBackground::Image(id.clone());
    let face = custom_face(id, frames, width, height, wrap.clone());
    // "Replace background", "Replace with a GIF" (where the instance has GIFs), "Remove
    // background".
    let mut actions = Row::new().spacing(ACTION_GAP).push(action_button(
        IconName::ArrowsClockwiseBold,
        t(REPLACE_BACKGROUND),
        wrap(Message::Upload),
    ));
    if model.gif_provider.is_some() {
        actions = actions.push(action_button(
            IconName::GifBold,
            t(REPLACE_WITH_A_GIF),
            wrap(Message::ChooseGif),
        ));
    }
    let actions = actions.push(action_button(
        IconName::TrashBold,
        t(REMOVE_BACKGROUND),
        wrap(Message::Remove(id.clone())),
    ));
    let top = stack![
        hover_veil(width, height, has_frame(id, frames)),
        container(actions)
            .width(width)
            .height(height)
            .align_right(width)
            .padding(ACTION_INSET),
    ];
    mouse_area(framed(hover(face, top), selected, width, height))
        .on_press(wrap(Message::Select(CameraBackground::Image(id.clone()))))
        .into()
}

/// `.uploadPlaceholder`: the dashed tile with the plus and "Upload custom background", and
/// under it, where the instance has GIFs, the link "or pick a GIF from {provider}"
/// (`.gifLinkButton`), which sends `gif` and not `upload`.
fn upload_placeholder<'a, M: Clone + 'a>(
    width: f32,
    height: f32,
    provider: Option<&str>,
    upload: M,
    gif: M,
) -> Element<'a, M> {
    let title = centre_lines(
        text(t(UPLOAD_CUSTOM_BACKGROUND))
            .size(NAME_SIZE)
            .font(FONT_SANS_MEDIUM)
            .style(primary_text),
    );
    let words: Element<'a, M> = match provider {
        Some(provider) => column![title, space().height(GIF_LINK_GAP), gif_link(provider, gif)]
            .align_x(Center)
            .into(),
        None => title.into(),
    };
    let inside = column![
        svg(icons::svg(IconName::PlusRegular))
            .width(UPLOAD_ICON)
            .height(UPLOAD_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
        words,
    ]
    .spacing(UPLOAD_GAP)
    .align_x(Center);
    let tile = stack![
        container(space().width(width).height(height)).style(|theme: &Theme| {
            container::Style {
                background: Some(theme.colors().background_secondary.into()),
                border: border::rounded(TILE_RADIUS),
                ..container::Style::default()
            }
        }),
        dashed(width, height, |theme: &Theme| {
            // An SVG's tint takes no alpha: the translucent accent as it shows on the tile.
            let colors = theme.colors();
            flatten(
                colors.background_modifier_accent,
                colors.background_secondary,
            )
        }),
        hover(
            space().width(width).height(height),
            hover_veil(width, height, false)
        ),
        // Over the veil, so the link takes its own press.
        container(inside).width(width).height(height).center(Fill),
    ];
    mouse_area(tile).on_press(upload).into()
}

/// `.gifLinkButton`: "or pick a GIF from {provider}", 0.75 rem in `--brand-primary` (its
/// hover underline is not drawn: iced's text has none; the pointer shows it is a link).
fn gif_link<'a, M: Clone + 'a>(provider: &str, press: M) -> Element<'a, M> {
    mouse_area(
        button(
            text(or_pick_a_gif(provider))
                .size(GIF_LINK_SIZE)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().brand_primary),
                }),
        )
        .padding(0)
        .style(|_: &Theme, _| button::Style::default())
        .on_press(press),
    )
    .interaction(mouse::Interaction::Pointer)
    .into()
}

/// A built-in tile: its icon over its name, on `--background-secondary`.
fn built_in<'a, M: Clone + 'a>(
    icon: IconName,
    name: impl Into<String>,
    selected: bool,
    width: f32,
    height: f32,
    press: M,
) -> Element<'a, M> {
    let inner = column![
        svg(icons::svg(icon))
            .width(TILE_ICON)
            .height(TILE_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
        text(name.into())
            .size(NAME_SIZE)
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(primary_text),
    ]
    .spacing(TILE_INNER_GAP)
    .align_x(Center);
    let face = container(inner)
        .width(width)
        .height(height)
        .center(Fill)
        .style(secondary_background);
    let tile = framed(
        hover(face, hover_veil(width, height, false)),
        selected,
        width,
        height,
    );
    mouse_area(tile).on_press(press).into()
}

/// `face` in the tile's border, the check badge on it when `selected`.
fn framed<'a, M: 'a>(
    face: impl Into<Element<'a, M>>,
    selected: bool,
    width: f32,
    height: f32,
) -> Element<'a, M> {
    let border_layer =
        container(space().width(width).height(height)).style(move |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                border: border::rounded(TILE_RADIUS)
                    .width(TILE_BORDER)
                    .color(if selected {
                        colors.brand_primary_foreground
                    } else {
                        colors.background_modifier_accent
                    }),
                ..container::Style::default()
            }
        });
    let mut tile = stack![
        container(face)
            .width(width)
            .height(height)
            .clip(true)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_secondary.into()),
                border: border::rounded(TILE_RADIUS),
                ..container::Style::default()
            }),
        border_layer,
    ];
    if selected {
        tile = tile.push(
            container(badge())
                .width(width)
                .height(height)
                .padding(BADGE_INSET),
        );
    }
    tile.width(width).height(height).into()
}

/// `.selectedBadge`: the check on a `--brand-primary` disc.
fn badge<'a, M: 'a>() -> Element<'a, M> {
    container(
        svg(icons::svg(IconName::Check))
            .width(BADGE_ICON)
            .height(BADGE_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().brand_primary_fill),
            }),
    )
    .padding(BADGE_PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().brand_primary.into()),
        border: border::rounded(BADGE_ICON / 2.0 + BADGE_PADDING),
        ..container::Style::default()
    })
    .into()
}

/// What a hovered tile shows over itself: `.backgroundItem:hover { opacity: 0.75 }` as a
/// quarter of the modal's background over it, and over a picture (`dark`) the
/// `.imageOverlay` darkening, `rgba(0, 0, 0, 0.2)`.
fn hover_veil<'a, M: 'a>(width: f32, height: f32, dark: bool) -> Element<'a, M> {
    container(space().width(width).height(height))
        .style(move |theme: &Theme| {
            let fade = theme.colors().background_secondary.scale_alpha(0.25);
            container::Style {
                background: Some(if dark { palette::scrim(0.2) } else { fade }.into()),
                border: border::rounded(TILE_RADIUS),
                ..container::Style::default()
            }
        })
        .into()
}

/// `.actionButton`, `.deleteButton`: a 2 rem round button on `rgba(0, 0, 0, 0.6)`
/// (`0.8` hovered) with a white bold 16 px icon, its tooltip `label`.
fn action_button<'a, M: Clone + 'a>(
    icon: IconName,
    label: &'static str,
    press: M,
) -> Element<'a, M> {
    let face = button(
        container(
            svg(icons::svg(icon))
                .width(ACTION_ICON)
                .height(ACTION_ICON)
                .style(|_: &Theme, _| svg::Style {
                    color: Some(Color::WHITE),
                }),
        )
        .center(Fill),
    )
    .width(ACTION_SIZE)
    .height(ACTION_SIZE)
    .padding(0)
    .style(|_: &Theme, status| button::Style {
        background: Some(
            palette::scrim(match status {
                button::Status::Hovered | button::Status::Pressed => 0.8,
                _ => 0.6,
            })
            .into(),
        ),
        border: border::rounded(ACTION_SIZE / 2.0),
        ..button::Style::default()
    })
    .on_press(press);
    tooltip_for(face, label, Position::Top).into()
}

/// `.premiumUpsell`: the atom and "Unlock more backgrounds with Plutonium", the text, and
/// the small secondary "Get Plutonium".
fn upsell<'a, M: Clone + 'a>(product: &str, get: M) -> Element<'a, M> {
    let header = row![
        svg(icons::svg(IconName::Atom))
            .width(UPSELL_ICON)
            .height(UPSELL_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(unlock_more(product))
            .size(NAME_SIZE)
            .font(FONT_SANS_MEDIUM)
            .style(primary_text),
    ]
    .spacing(UPSELL_HEADER_GAP)
    .align_y(Center);
    let get = button(
        container(
            text(get_premium(product))
                .size(13)
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None),
        )
        .center_y(Fill),
    )
    .height(SMALL_BUTTON_HEIGHT)
    .padding(Padding {
        top: 0.0,
        right: 10.0,
        bottom: 0.0,
        left: 10.0,
    })
    .style(palette::button::secondary)
    .on_press(get);
    container(
        column![
            header,
            space().height(UPSELL_TITLE_GAP),
            text(t(UPSELL_DESCRIPTION)).size(NAME_SIZE).style(muted),
            space().height(UPSELL_DESC_GAP),
            get,
        ]
        .width(Fill),
    )
    .padding(UPSELL_PADDING)
    .width(Fill)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary.into()),
            border: border::rounded(TILE_RADIUS)
                .width(1.0)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    })
    .into()
}

/// `.dragOverlay`: the dashed `--brand-primary-foreground` frame on a tenth of
/// `--brand-primary`, the bold plus and "Drop to upload background", over the section.
fn drop_target<'a, M: 'a>() -> Element<'a, M> {
    let inside = column![
        svg(icons::svg(IconName::Plus))
            .width(DRAG_ICON)
            .height(DRAG_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().brand_primary_foreground),
            }),
        text(t(DROP_TO_UPLOAD))
            .size(DRAG_TEXT_SIZE)
            .font(FONT_SANS_MEDIUM)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().brand_primary_foreground),
            }),
    ]
    .spacing(DRAG_GAP)
    .align_x(Center);
    stack![
        container(space().width(Fill).height(Fill)).style(|theme: &Theme| container::Style {
            background: Some(theme.colors().brand_primary.scale_alpha(0.1).into()),
            border: border::rounded(TILE_RADIUS),
            ..container::Style::default()
        }),
        responsive(|size| {
            dashed(size.width, size.height, |theme: &Theme| {
                theme.colors().brand_primary_foreground
            })
        }),
        container(inside).center(Fill),
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

/// A 2 px dashed, rounded frame of `width` × `height` in `color` (iced's borders have no
/// dashes).
fn dashed<'a, M: 'a>(width: f32, height: f32, color: fn(&Theme) -> Color) -> Element<'a, M> {
    let inset = TILE_BORDER / 2.0;
    let (w, h) = (
        (width - TILE_BORDER).max(0.0),
        (height - TILE_BORDER).max(0.0),
    );
    let document = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {width} {height}\">\
         <rect x=\"{inset}\" y=\"{inset}\" width=\"{w}\" height=\"{h}\" rx=\"{TILE_RADIUS}\" \
         fill=\"none\" stroke=\"currentColor\" stroke-width=\"{TILE_BORDER}\" \
         stroke-dasharray=\"{DASH} {DASH_GAP}\"/></svg>"
    );
    svg(svg::Handle::from_memory(document.into_bytes()))
        .width(width)
        .height(height)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(color(theme)),
        })
        .into()
}

/// `color` as it shows over the opaque `under`.
fn flatten(color: Color, under: Color) -> Color {
    palette::mix(under, Color { a: 1.0, ..color }, color.a * 100.0)
}

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

fn primary_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary),
    }
}

fn secondary_background(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(theme.colors().background_secondary.into()),
        ..container::Style::default()
    }
}

/// `content` that sends `on_press(at)` when right-pressed, `at` the pointer in window
/// coordinates: from the last pointer move the window reported, which a scrollable does not
/// translate (the cursor it hands down is in its content's coordinates).
fn menu_press<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    on_press: impl Fn(Point) -> M + 'a,
) -> Element<'a, M> {
    IcedElement::new(MenuPress {
        content: content.into(),
        on_press: Box::new(on_press),
    })
}

struct MenuPress<'a, M> {
    content: Element<'a, M>,
    on_press: Box<dyn Fn(Point) -> M + 'a>,
}

/// Where the window last saw the pointer.
#[derive(Default)]
struct Pointer(Option<Point>);

impl<M> Widget<M, Theme, iced::Renderer> for MenuPress<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Pointer>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Pointer::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: layout::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: layout::Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event {
            tree.state.downcast_mut::<Pointer>().0 = Some(*position);
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if shell.is_event_captured() {
            return;
        }
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && let Some(position) = cursor.position_over(layout.bounds())
        {
            let at = tree.state.downcast_ref::<Pointer>().0.unwrap_or(position);
            shell.publish((self.on_press)(at));
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: layout::Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: layout::Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: layout::Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

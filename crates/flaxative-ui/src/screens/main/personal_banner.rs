//! The "Your banner" card of the cosmetics picker (personal name banners client plan, Task 8;
//! spec §8.1, §8.6): the user's own member-list banner, above the "Name banner" tiles, in
//! both hosts ("Edit community profile" and Settings → Profile → "Name style").
//!
//! ```text
//! Your banner                                              1 / 1
//! [ 320×64 still, animates on hover ]   [Replace…] [Delete]
//! (o) Wear it here                       ← the sheet; "Use in all my communities" on Profile
//! Forked doesn't show members' own banners. Members here see the banner below instead.
//! ```
//!
//! What it says is the store's `selectors::cosmetics::personal_card` ([`PersonalCard`]); it
//! shows only while the account's server has personal name banners (the last live `READY`
//! listed them), and while the connection is not live its buttons are off.
//!
//! - **Upload** ("Upload banner…" on the empty card) and **"Replace…"** take the Banners
//!   tab's flow (`banner_upload`): the open dialog, the read, the preview cut to 5:1 from the
//!   middle, then "Upload" ("Replace", under its confirm text) hands the file to the store.
//!   The form closes once a snapshot that counted the press shows the store's answer
//!   (`Cosmetics::personal_writes`), or stays open, with the refusal, to be sent again.
//! - **"Delete"** asks first, with its fine print; the confirm takes the buttons' place.
//! - **"Wear it here"** (the sheet) is a draft of the picker (`cosmetics_picker::State::personal`),
//!   sent with "Save" as `personal_nameplate_id`. **"Use in all my communities"** (the Profile
//!   card) sends it through "everywhere" at once.
//! - In a community that does not show members' own banners the explanation is a line of
//!   text right after the switch ([`hidden_text`]); the switch stays usable.
//! - The picture plays on hover only, never under reduced motion or while playback is not
//!   allowed ([`wanted`], [`picture`]).
//!
//! The card names no banner id, hash or URL in any text or `Debug` (lesson b).

use flaxative_core::App;
use flaxative_core::UserAction;
use flaxative_core::chat::port::FileRef;
use flaxative_core::cosmetics::CosmeticsError;
use flaxative_core::selectors::cosmetics::{
    HiddenHere, PersonalCard, PersonalListState, WearToggle, personal_card,
};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{Patch, SetCosmetics};
use iced::widget::image::Handle;
use iced::widget::text::LineHeight;
use iced::widget::{Column, button, column, container, mouse_area, row, text, toggler};
use iced::{Center, Fill, Length, Pixels, border};
use url::Url;

use super::banner_upload::{self, Host, Requests, UploadForm};
use super::cosmetics_picker::{self, Sent};
use super::media::{self, Hovered};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::palette;
use crate::widgets::button as buttons;
use crate::widgets::key_press::{self, key_press};

/// The card's title, and its tile's accessible names (spec §8.6, word for word).
pub const YOUR_BANNER: &str = msg!("Your banner");
pub const YOUR_BANNER_ANIMATED: &str = msg!("Your banner, animated");
/// The buttons and the switch (spec §8, word for word).
pub const UPLOAD_BANNER: &str = msg!("Upload banner…");
pub const REPLACE: &str = msg!("Replace…");
pub const DELETE: &str = msg!("Delete");
pub const WEAR_IT_HERE: &str = msg!("Wear it here");
pub const USE_IN_ALL_MY_COMMUNITIES: &str = msg!("Use in all my communities");
/// The confirms (spec §8.1, word for word).
pub const REPLACE_CONFIRM: &str =
    msg!("Your new banner replaces this one in every community where you wear it.");
pub const DELETE_CONFIRM: &str =
    msg!("Delete your banner? It comes off in every community where you wear it.");
pub const DELETE_FINE_PRINT: &str = msg!("People who already loaded it may still have a copy.");
/// The limit is 0 (or below the banner's slot), the banner kept from before (spec §8.1).
pub const LIMIT_ZERO: &str = msg!(
    "Your instance doesn't allow personal banners on your account right now. It isn't shown anywhere."
);
/// The community blocks it, or does not show it for another reason (spec §8.1).
pub const BLOCKED: &str = msg!("This community blocks your banner.");
/// The form's buttons; "Upload" and "Cancel" are the Banners tab's. New strings: "Replace"
/// and "Replacing…" (the confirm's button), the list's loading and failure.
pub const UPLOAD: &str = crate::screens::entity_settings::guild::banners::UPLOAD;
pub const UPLOADING: &str = crate::screens::entity_settings::guild::banners::UPLOADING;
pub const REPLACE_BUTTON: &str = msg!("Replace");
pub const REPLACING: &str = msg!("Replacing…");
pub const CANCEL: &str = crate::screens::entity_settings::guild::banners::CANCEL;
pub const LOAD_FAILED: &str = msg!("Your banner could not be loaded.");
/// In the blank frame while the list loads.
pub const LOADING: &str = msg!("Loading…");
pub const TRY_AGAIN: &str = crate::screens::entity_settings::guild::banners::TRY_AGAIN;
/// A banner that is no longer available (the Banners tab's words).
pub const UNKNOWN: &str = crate::screens::entity_settings::guild::banners::UNKNOWN_ERROR;
/// The mark beside the title of an animated banner (the Banners tab's).
pub const ANIMATED: &str = crate::screens::entity_settings::guild::banners::ANIMATED;

const TITLE_SIZE: f32 = 14.0;
const TITLE_LINE: f32 = 20.0;
const LINE_SIZE: f32 = 13.0;
const GAP: f32 = 8.0;
const RADIUS: f32 = 8.0;
const FORM_PADDING: f32 = 12.0;
/// The buttons' corner, for the focus ring's.
const BUTTON_RADIUS: f32 = 8.0;

/// "{Community} doesn't show members' own banners. Members here see the banner below
/// instead." (spec §8.1, word for word).
#[must_use]
pub fn hidden_text(community: &str) -> String {
    tf!(
        "{community} doesn't show members' own banners. Members here see the banner below instead.",
        community = community
    )
}

/// What the card says of the sheet's community when it does not show the user's banner: the
/// community's switch, or the server not displaying it there (a block).
#[must_use]
pub fn hidden_here_text(hidden: &HiddenHere) -> String {
    match hidden {
        HiddenHere::Hidden { community } => hidden_text(community),
        HiddenHere::NotShown { .. } => t(BLOCKED).to_owned(),
    }
}

/// "1 / 1": banners held, against the limit.
#[must_use]
pub fn count_text((held, max): (u8, u8)) -> String {
    format!("{held} / {max}")
}

/// The tile's accessible name: "Your banner", or "Your banner, animated" (spec §8.6).
///
/// iced 0.14 has no accessibility tree, so no widget carries it: on screen the title row
/// right above the picture ("Your banner", with "Animated" beside it for an animated
/// banner) names the tile. It is kept as data for when names can be attached, as the theme
/// swatches keep theirs (`settings::themes::Swatch::label`).
#[must_use]
pub fn accessible_name(card: &PersonalCard) -> &'static str {
    if card.banner.as_ref().is_some_and(|banner| banner.animated) {
        t(YOUR_BANNER_ANIMATED)
    } else {
        t(YOUR_BANNER)
    }
}

/// A refused upload, replace or delete as the card says it.
#[must_use]
pub fn error_text(error: &CosmeticsError, now: fluxer_proto::Timestamp) -> String {
    match error {
        CosmeticsError::Blocked => t(BLOCKED).to_owned(),
        CosmeticsError::Unknown => t(UNKNOWN).to_owned(),
        CosmeticsError::RateLimited { .. } => {
            cosmetics_picker::rate_limited_text(error.retry_in(now))
        }
        CosmeticsError::MaxPersonal => {
            t(flaxative_core::cosmetics::personal::PERSONAL_MAX).to_owned()
        }
        CosmeticsError::Busy { .. } => {
            t(flaxative_core::cosmetics::personal::PERSONAL_BUSY).to_owned()
        }
        CosmeticsError::Other(message) if !message.trim().is_empty() => message.clone(),
        CosmeticsError::Other(_) => t(flaxative_core::channel_create::UNEXPECTED_ERROR).to_owned(),
    }
}

/// What the card keeps between frames.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The open dialog and the read of the picked file.
    requests: Requests,
    /// The upload (or replace) form, from the pick until the store took it.
    pub upload: Option<UploadForm>,
    /// The form replaces the banner in this slot ("Replace…"); else it uploads.
    pub replacing: Option<u8>,
    /// "Delete" asks to confirm.
    pub deleting: bool,
    /// The host the store was asked for the card's list (and, in a community, its choices
    /// there) since the card began to show: `Some(guild)`.
    asked: Option<Option<Snowflake>>,
}

impl State {
    /// Whether the open dialog was asked for since the last call.
    pub fn take_pick_request(&mut self) -> bool {
        self.requests.take_pick_request()
    }

    /// The picked file to read for its preview, once.
    pub fn take_read_request(&mut self) -> Option<banner_upload::ReadRequest> {
        self.requests.take_read_request()
    }

    /// Whether the upload (or replace) form's request is on its way: nothing may drop the
    /// form until its answer (the request is not cancelled).
    #[must_use]
    pub fn sending(&self) -> bool {
        self.upload.as_ref().is_some_and(UploadForm::sending)
    }

    /// Escape (in either host): cancels the open confirm, or, while its upload is on its
    /// way, keeps the form (the request is not taken back). `false` when no confirm was
    /// open: Escape is the host's.
    pub fn escape(&mut self) -> bool {
        if self.confirm().is_none() {
            return false;
        }
        if !self.sending() {
            self.deleting = false;
            self.upload = None;
            self.replacing = None;
            self.requests.forget_read();
        }
        true
    }

    /// What has the keyboard's attention: a confirm, once it is open, takes the card's
    /// buttons' place (iced 0.14 gives buttons no keyboard focus; the confirm's buttons are
    /// then the card's only ones, and Escape cancels it).
    #[must_use]
    pub fn confirm(&self) -> Option<Confirm> {
        if self.deleting {
            Some(Confirm::Delete)
        } else if self.upload.is_some() {
            Some(if self.replacing.is_some() {
                Confirm::Replace
            } else {
                Confirm::Upload
            })
        } else {
            None
        }
    }
}

/// A step of the card that asks before it sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    Upload,
    Replace,
    Delete,
}

/// What the user did on the card.
#[derive(Clone, PartialEq)]
pub enum Message {
    /// "Upload banner…".
    Upload,
    /// "Replace…".
    Replace,
    /// The file the open dialog answered with (`None`: cancelled).
    Picked(Option<FileRef>),
    /// The picked file was read and its preview decoded off the UI thread (the file boxed:
    /// the message stays small).
    Read {
        file: Box<FileRef>,
        preview: Option<Handle>,
    },
    /// "Upload" / "Replace" of the form.
    Submit,
    /// "Cancel" of the form.
    CancelUpload,
    /// "Delete", then the confirm's "Delete" or "Cancel".
    Delete,
    ConfirmDelete,
    CancelDelete,
    /// "Wear it here" (the sheet's draft).
    Wear(bool),
    /// "Use in all my communities" (the Profile card).
    Everywhere,
    /// The pointer entered (`true`) or left the picture: the shell tells the media state
    /// ([`Hovered::PersonalBanner`]).
    Hover(bool),
    /// "Try again" after the list could not be loaded.
    Retry,
}

impl std::fmt::Debug for Message {
    /// No file name, no picture: the picked file's id only.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Upload => f.write_str("Upload"),
            Self::Replace => f.write_str("Replace"),
            Self::Picked(file) => f
                .debug_tuple("Picked")
                .field(&file.as_ref().map(|file| file.id))
                .finish(),
            Self::Read { file, preview } => f
                .debug_struct("Read")
                .field("file", &file.id)
                .field("preview", &preview.is_some())
                .finish(),
            Self::Submit => f.write_str("Submit"),
            Self::CancelUpload => f.write_str("CancelUpload"),
            Self::Delete => f.write_str("Delete"),
            Self::ConfirmDelete => f.write_str("ConfirmDelete"),
            Self::CancelDelete => f.write_str("CancelDelete"),
            Self::Wear(on) => f.debug_tuple("Wear").field(on).finish(),
            Self::Everywhere => f.write_str("Everywhere"),
            Self::Hover(on) => f.debug_tuple("Hover").field(on).finish(),
            Self::Retry => f.write_str("Retry"),
        }
    }
}

/// Keeps the card in step with the store for the picker of `guild` (`None`: the Profile
/// card), and says what the store has to be told: the list (and the user's choices in the
/// community) once each time the card begins to show. Without the card every draft of it
/// goes, the picker's "Wear it here" too (a `READY` without the feature drops them).
pub fn sync(
    state: &mut State,
    picker: &mut cosmetics_picker::State,
    app: &App,
    guild: Option<Snowflake>,
) -> Vec<UserAction> {
    let Some(card) = personal_card(app, guild) else {
        if *state != State::default() {
            *state = State::default();
        }
        picker.personal = None;
        return Vec::new();
    };
    let mut actions = Vec::new();
    if state.asked != Some(guild) {
        state.asked = Some(guild);
        actions.push(UserAction::LoadPersonalNameplates);
        if let Some(guild) = guild {
            actions.push(UserAction::LoadMyGuildCosmetics { guild });
        }
    }
    let writes = app.cosmetics.personal_writes();
    if let Some(form) = &mut state.upload
        && form.submitted().is_some_and(|seen| seen != writes)
        && !card.busy
    {
        if card.error.is_some() {
            form.reopen();
        } else {
            state.upload = None;
            state.replacing = None;
        }
    }
    if card.banner.is_none() {
        state.deleting = false;
        if state.replacing.is_some() && state.upload.as_ref().is_none_or(|f| !f.sending()) {
            state.replacing = None;
            state.upload = None;
        }
        picker.personal = None;
    }
    if card.limit_zero_with_banner {
        picker.personal = None;
    }
    actions
}

/// Forgets the card's hover once no picker shows: its exit never comes when the picker
/// closes under the pointer.
pub fn sync_hover(media: &mut media::State, open: bool) {
    if !open && media.hovered == Some(Hovered::PersonalBanner) {
        media.unhover(Hovered::PersonalBanner);
    }
}

/// The slot of the user's banner.
fn slot(card: &PersonalCard) -> Option<u8> {
    card.banner.as_ref().map(|banner| banner.slot)
}

/// Applies `message` to the card of the picker of `guild` and says what the store has to be
/// told.
pub fn update(
    state: &mut State,
    picker: &mut cosmetics_picker::State,
    message: Message,
    app: &App,
    guild: Option<Snowflake>,
) -> Vec<UserAction> {
    let Some(card) = personal_card(app, guild) else {
        return Vec::new();
    };
    match message {
        Message::Upload => {
            if card.can_upload {
                state.requests.ask();
                state.replacing = None;
                state.deleting = false;
            }
            Vec::new()
        }
        Message::Replace => {
            if card.can_replace {
                state.requests.ask();
                state.replacing = slot(&card);
                state.deleting = false;
            }
            Vec::new()
        }
        Message::Picked(None) => {
            if state.upload.is_none() {
                state.replacing = None;
            }
            Vec::new()
        }
        Message::Picked(Some(file)) => {
            let allowed = if state.replacing.is_some() {
                card.can_replace
            } else {
                card.can_upload
            };
            if allowed {
                state.upload = Some(UploadForm::picked(
                    file,
                    card.upload_max_bytes,
                    &mut state.requests,
                ));
            }
            Vec::new()
        }
        Message::Read { file, preview } => {
            if let Some(form) = &mut state.upload {
                form.read(&file, preview);
            }
            Vec::new()
        }
        Message::Submit => {
            let Some(form) = state.upload.as_mut().filter(|form| form.can_submit()) else {
                return Vec::new();
            };
            let action = match state.replacing {
                Some(slot) if card.can_replace => UserAction::ReplacePersonalNameplate {
                    slot,
                    file: form.file.clone(),
                },
                None if card.can_upload => UserAction::UploadPersonalNameplate {
                    file: form.file.clone(),
                },
                _ => return Vec::new(),
            };
            form.submit(app.cosmetics.personal_writes());
            vec![action]
        }
        // The request already sent cannot be taken back: the form stays until its answer.
        Message::CancelUpload if state.sending() => Vec::new(),
        Message::CancelUpload => {
            state.upload = None;
            state.replacing = None;
            state.requests.forget_read();
            Vec::new()
        }
        Message::Delete => {
            if card.can_delete {
                state.deleting = true;
                state.upload = None;
                state.replacing = None;
                state.requests.forget_read();
            }
            Vec::new()
        }
        Message::ConfirmDelete => {
            let was = std::mem::take(&mut state.deleting);
            match slot(&card) {
                Some(slot) if was && card.can_delete => {
                    vec![UserAction::DeletePersonalNameplate { slot }]
                }
                _ => Vec::new(),
            }
        }
        Message::CancelDelete => {
            state.deleting = false;
            Vec::new()
        }
        Message::Wear(on) => {
            if guild.is_some() && wear_enabled(&card) {
                picker.personal = Some(on);
                picker.sent = None;
                picker.forget_first_choice();
                // One of a flag, the own banner, or neither (flag banners): wearing the
                // banner takes the flag off.
                // Turning it off again before a save gives the flag back.
                if on && super::cosmetics_picker::shown_flag(app, picker, guild).is_some() {
                    picker.flag_before_wear = Some(picker.flag);
                    picker.flag = Some(None);
                } else if !on && let Some(before) = picker.flag_before_wear.take() {
                    picker.flag = before;
                }
                // A built-in banner likewise (preset banners spec §7.2).
                if on && super::cosmetics_picker::shown_preset(app, picker, guild).is_some() {
                    picker.preset_before_wear = Some(picker.preset);
                    picker.preset = Some(None);
                } else if !on && let Some(before) = picker.preset_before_wear.take() {
                    picker.preset = before;
                }
            }
            Vec::new()
        }
        Message::Everywhere => {
            let id = card.banner.as_ref().map(|banner| banner.id);
            match id {
                Some(id)
                    if guild.is_none() && wear_enabled(&card) && !app.cosmetics.picker_saving() =>
                {
                    picker.sent = Some(Sent::EverywherePersonal);
                    vec![UserAction::CosmeticsEverywhere(SetCosmetics {
                        nameplate_id: Patch::Keep,
                        name_font_id: Patch::Keep,
                        personal_nameplate_id: Patch::Set(id),
                        flag: fluxer_proto::models::Patch::Keep,
                        preset: fluxer_proto::models::Patch::Keep,
                    })]
                }
                _ => Vec::new(),
            }
        }
        Message::Hover(_) => Vec::new(),
        Message::Retry if card.list == PersonalListState::Failed => {
            vec![UserAction::LoadPersonalNameplates]
        }
        Message::Retry => Vec::new(),
    }
}

/// Whether the switch (or "Use in all my communities") can be used: a banner the limit
/// allows, on a live connection with the list loaded.
fn wear_enabled(card: &PersonalCard) -> bool {
    card.live
        && card.banner.is_some()
        && !card.limit_zero_with_banner
        && card.list == PersonalListState::Loaded
}

/// Whether the switch shows on: the draft, else what the user chose here.
#[must_use]
pub fn wear_on(card: &PersonalCard, picker: &cosmetics_picker::State) -> bool {
    match card.wear {
        WearToggle::Here { on } => picker.personal.unwrap_or(on),
        WearToggle::Everywhere => false,
    }
}

/// Whether the picture animates at all: the Banners tab's rule (no reduced motion, playback
/// allowed).
fn animation_allowed(app: &App) -> bool {
    crate::screens::entity_settings::guild::banners::animation_allowed(app)
}

/// The card's pictures the shell asks for, for the picker of `guild`: its still at the
/// picker's scale, and its animation only while the picture is hovered and may animate.
#[must_use]
pub fn wanted(
    app: &App,
    media: &media::State,
    guild: Option<Snowflake>,
) -> (Option<Url>, Option<Url>) {
    let Some(pictures) = personal_card(app, guild).and_then(|card| card.pictures) else {
        return (None, None);
    };
    let scale = media::banner_scale(app, media);
    let animated = pictures
        .animated_at(scale)
        .filter(|_| media.is_hovered(Hovered::PersonalBanner) && animation_allowed(app))
        .cloned();
    (Some(pictures.still_at(scale).clone()), animated)
}

/// What the card's picture draws: the animation from the hover's first frame while hovered
/// (and it may animate), else the still, once loaded.
#[must_use]
pub fn picture(app: &App, media: &media::State, card: &PersonalCard) -> Option<Handle> {
    let pictures = card.pictures.as_ref()?;
    let scale = media::banner_scale(app, media);
    media.hovered_banner(
        pictures.still_at(scale),
        pictures.animated_at(scale),
        Hovered::PersonalBanner,
        animation_allowed(app),
    )
}

fn secondary(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_secondary),
    }
}

fn line<'a>(content: String, style: fn(&Theme) -> text::Style) -> Element<'a, Message> {
    text(content)
        .size(LINE_SIZE)
        .line_height(LineHeight::Relative(1.4))
        .style(style)
        .into()
}

fn danger(theme: &Theme) -> text::Style {
    palette::text::danger(theme)
}

/// The keyboard focus names of the card's buttons and switch (#1567): [`focus_id`] makes
/// their ids.
pub const FOCUS_UPLOAD: &str = "personal-banner-upload";
pub const FOCUS_REPLACE: &str = "personal-banner-replace";
pub const FOCUS_DELETE: &str = "personal-banner-delete";
pub const FOCUS_RETRY: &str = "personal-banner-retry";
pub const FOCUS_WEAR: &str = "personal-banner-wear";
pub const FOCUS_EVERYWHERE: &str = "personal-banner-everywhere";
pub const FOCUS_CANCEL_UPLOAD: &str = "personal-banner-cancel-upload";
pub const FOCUS_SUBMIT: &str = "personal-banner-submit";
pub const FOCUS_CANCEL_DELETE: &str = "personal-banner-cancel-delete";
pub const FOCUS_CONFIRM_DELETE: &str = "personal-banner-confirm-delete";

/// The keyboard focus id of the card's control `name` (one of the `FOCUS_` names).
#[must_use]
pub fn focus_id(name: &str) -> iced::widget::Id {
    key_press::id(name)
}

/// `control` (a button or the switch) the keyboard reaches too (#1567): Tab and Shift+Tab
/// stop on it while `keys` (nothing is open over the card) and it is enabled (`on`), and
/// Enter or Space then publishes `on`, as a click does. A control that is off is left as it
/// is: not focusable, and a click on it does nothing.
fn reach<'a>(
    control: impl Into<Element<'a, Message>>,
    on: Option<Message>,
    name: &str,
    keys: bool,
) -> Element<'a, Message> {
    match on {
        Some(message) => key_press(control, message, focus_id(name), BUTTON_RADIUS, keys),
        None => control.into(),
    }
}

/// A button of the card: enabled only with `on`, reached by the keyboard as `name`.
fn card_button<'a>(
    label: &str,
    on: Option<Message>,
    name: &str,
    keys: bool,
) -> Element<'a, Message> {
    let button = buttons::secondary(label)
        .width(Length::Shrink)
        .padding([0, 12])
        .on_press_maybe(on.clone());
    reach(button, on, name, keys)
}

/// The empty card's tile: "Upload banner…", the picture's size.
fn upload_tile<'a>(enabled: bool, keys: bool) -> Element<'a, Message> {
    let tile = button(
        container(
            text(t(UPLOAD_BANNER))
                .size(TITLE_SIZE)
                .font(FONT_SANS_MEDIUM)
                .style(palette::text::default),
        )
        .center(Fill),
    )
    .width(banner_upload::PREVIEW_WIDTH)
    .height(banner_upload::PREVIEW_HEIGHT)
    .padding(0)
    .on_press_maybe(enabled.then_some(Message::Upload))
    .style(upload_tile_style);
    reach(tile, enabled.then_some(Message::Upload), FOCUS_UPLOAD, keys)
}

/// The "Upload banner…" tile's look: muted while it cannot be used (offline, the form open,
/// a write on its way), as the card's other buttons dim.
fn upload_tile_style(theme: &Theme, status: button::Status) -> button::Style {
    let colors = theme.colors();
    button::Style {
        background: Some(
            match status {
                button::Status::Hovered | button::Status::Pressed => {
                    colors.background_modifier_hover
                }
                button::Status::Active | button::Status::Disabled => colors.background_tertiary,
            }
            .into(),
        ),
        text_color: match status {
            button::Status::Disabled => colors.text_tertiary,
            _ => colors.text_primary,
        },
        border: border::rounded(RADIUS)
            .width(1.0)
            .color(colors.background_header_secondary),
        ..button::Style::default()
    }
}

/// The card for the picker of `guild`; its buttons take keys while `keys` (nothing is
/// open over it, #1567).
pub fn view<'a>(
    app: &App,
    card: &PersonalCard,
    state: &State,
    picker: &cosmetics_picker::State,
    media: &media::State,
    guild: Option<Snowflake>,
    keys: bool,
) -> Element<'a, Message> {
    let loaded = card.list == PersonalListState::Loaded;
    let mut title = row![
        text(t(YOUR_BANNER))
            .size(TITLE_SIZE)
            .line_height(Pixels(TITLE_LINE))
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            })
    ]
    .spacing(GAP)
    .align_y(Center);
    if card.banner.as_ref().is_some_and(|banner| banner.animated) {
        title = title.push(
            text(t(ANIMATED))
                .size(LINE_SIZE)
                .font(FONT_SANS_MEDIUM)
                .style(secondary),
        );
    }
    let mut header = row![container(title).width(Fill)].align_y(Center);
    if loaded {
        header = header.push(
            text(count_text(card.count))
                .size(LINE_SIZE)
                .line_height(Pixels(TITLE_LINE))
                .font(FONT_SANS_MEDIUM)
                .style(secondary),
        );
    }
    let mut column = Column::new().spacing(GAP).width(Fill).push(header);

    // The picture (or the upload tile) and its buttons; a confirm in the buttons' place.
    let tile: Element<'a, Message> = if card.banner.is_some() {
        mouse_area(banner_upload::frame(picture(app, media, card)))
            .on_enter(Message::Hover(true))
            .on_exit(Message::Hover(false))
            .into()
    } else if loaded {
        upload_tile(card.can_upload && state.upload.is_none(), keys)
    } else if card.list == PersonalListState::Loading {
        // The list is on its way: the frame says so.
        iced::widget::stack![
            banner_upload::frame(None),
            container(line(t(LOADING).to_owned(), secondary)).center(Fill),
        ]
        .width(banner_upload::PREVIEW_WIDTH)
        .height(banner_upload::PREVIEW_HEIGHT)
        .into()
    } else {
        banner_upload::frame(None)
    };
    let buttons: Option<Element<'a, Message>> = match state.confirm() {
        Some(_) => None,
        None if card.banner.is_some() => {
            let mut buttons = row![].spacing(GAP);
            if !card.limit_zero_with_banner {
                buttons = buttons.push(card_button(
                    t(REPLACE),
                    card.can_replace.then_some(Message::Replace),
                    FOCUS_REPLACE,
                    keys,
                ));
            }
            buttons = buttons.push(card_button(
                t(DELETE),
                card.can_delete.then_some(Message::Delete),
                FOCUS_DELETE,
                keys,
            ));
            Some(buttons.into())
        }
        None => None,
    };
    let mut top = row![tile].spacing(16).align_y(Center);
    if let Some(buttons) = buttons {
        top = top.push(buttons);
    }
    column = column.push(top);

    if card.list == PersonalListState::Failed {
        column = column.push(
            row![
                line(t(LOAD_FAILED).to_owned(), danger),
                card_button(t(TRY_AGAIN), Some(Message::Retry), FOCUS_RETRY, keys),
            ]
            .spacing(GAP)
            .align_y(Center),
        );
    }

    // The switch (the sheet) or "Use in all my communities" (Profile), then the explanation.
    if card.banner.is_some() && !card.limit_zero_with_banner {
        match card.wear {
            WearToggle::Here { .. } => {
                let enabled = wear_enabled(card);
                let on = wear_on(card, picker);
                let mut switch = toggler(on).size(20).style(palette::toggler::default);
                if enabled {
                    switch = switch.on_toggle(Message::Wear);
                }
                column = column.push(
                    row![
                        reach(
                            switch,
                            enabled.then_some(Message::Wear(!on)),
                            FOCUS_WEAR,
                            keys,
                        ),
                        text(t(WEAR_IT_HERE))
                            .size(crate::widgets::form::BODY_SIZE)
                            .line_height(Pixels(crate::widgets::form::BODY_LINE_HEIGHT))
                            .font(FONT_SANS_MEDIUM)
                            .style(palette::text::default),
                    ]
                    .spacing(GAP)
                    .align_y(Center),
                );
            }
            WearToggle::Everywhere => {
                column = column.push(card_button(
                    t(USE_IN_ALL_MY_COMMUNITIES),
                    // Off while a picker write is on its way, as the picker's buttons: a
                    // double click sends one request.
                    (wear_enabled(card) && guild.is_none() && !app.cosmetics.picker_saving())
                        .then_some(Message::Everywhere),
                    FOCUS_EVERYWHERE,
                    keys,
                ));
                // Its outcome right under it (the picker's footer says the footer's).
                if picker.sent == Some(Sent::EverywherePersonal)
                    && let Some(status) = cosmetics_picker::status(app, picker)
                {
                    let style = if app.cosmetics.picker.error.is_some() {
                        danger
                    } else {
                        secondary
                    };
                    column = column.push(line(status, style));
                }
            }
        }
    }
    if let Some(hidden) = &card.hidden_here {
        column = column.push(line(hidden_here_text(hidden), secondary));
    }
    if card.limit_zero_with_banner {
        column = column.push(line(t(LIMIT_ZERO).to_owned(), secondary));
    }
    if let Some(error) = &card.error {
        column = column.push(line(error_text(error, app.notif_settings.now()), danger));
    }

    if let Some(form) = &state.upload {
        column = column.push(upload_form(form, state.replacing.is_some(), card, keys));
    }
    if state.deleting {
        column = column.push(delete_confirm(card, keys));
    }
    column.into()
}

/// The upload (or replace) form: the replace's confirm text across the top, then the preview
/// with its line and, beside it, "Cancel" and "Upload" ("Replace").
fn upload_form<'a>(
    form: &UploadForm,
    replacing: bool,
    card: &PersonalCard,
    keys: bool,
) -> Element<'a, Message> {
    let sending = form.sending();
    let label = t(match (replacing, sending) {
        (true, true) => REPLACING,
        (true, false) => REPLACE_BUTTON,
        (false, true) => UPLOADING,
        (false, false) => UPLOAD,
    });
    let can = if replacing {
        card.can_replace
    } else {
        card.can_upload
    };
    let cancel = (!sending).then_some(Message::CancelUpload);
    let submit = (form.can_submit() && can).then_some(Message::Submit);
    let buttons = row![
        reach(
            buttons::secondary(t(CANCEL)).on_press_maybe(cancel.clone()),
            cancel,
            FOCUS_CANCEL_UPLOAD,
            keys,
        ),
        reach(
            buttons::primary(label).on_press_maybe(submit.clone()),
            submit,
            FOCUS_SUBMIT,
            keys,
        ),
    ]
    .spacing(GAP);
    // While it goes: how much of the picked file was sent (#1546).
    let buttons: Element<'a, Message> = match card.progress.filter(|_| sending) {
        Some((sent, size)) => column![buttons, line(progress_text(sent, size), secondary)]
            .spacing(GAP)
            .into(),
        None => buttons.into(),
    };
    let form_row = row![banner_upload::preview(form, Host::Personal), buttons].spacing(16);
    // The replace's confirm goes above the preview, across the card: beside the 320 px
    // preview it wrapped to about five lines in the narrow sheet (#1522 item 2).
    let mut content = Column::new().spacing(GAP).width(Fill);
    if replacing {
        content = content.push(line(t(REPLACE_CONFIRM).to_owned(), palette::text::default));
    }
    boxed(content.push(form_row).into())
}

/// "1.2MB of 3.4MB": how much of the picked file an upload has sent (#1546), in the interface
/// language.
#[must_use]
pub fn progress_text(sent: u64, size: u64) -> String {
    use crate::widgets::message_content::file_card::format_size;
    tf!(
        "{sent} of {total}",
        sent = format_size(sent.min(size)),
        total = format_size(size)
    )
}

/// "Delete your banner? …" with its fine print, "Cancel" and "Delete".
fn delete_confirm<'a>(card: &PersonalCard, keys: bool) -> Element<'a, Message> {
    let confirm = card.can_delete.then_some(Message::ConfirmDelete);
    boxed(
        column![
            line(t(DELETE_CONFIRM).to_owned(), palette::text::default),
            line(t(DELETE_FINE_PRINT).to_owned(), secondary),
            row![
                reach(
                    buttons::secondary(t(CANCEL)).on_press(Message::CancelDelete),
                    Some(Message::CancelDelete),
                    FOCUS_CANCEL_DELETE,
                    keys,
                ),
                reach(
                    buttons::secondary(t(DELETE))
                        .style(palette::button::danger)
                        .on_press_maybe(confirm.clone()),
                    confirm,
                    FOCUS_CONFIRM_DELETE,
                    keys,
                ),
            ]
            .spacing(GAP),
        ]
        .spacing(GAP)
        .into(),
    )
}

fn boxed(content: Element<'_, Message>) -> Element<'_, Message> {
    container(content)
        .padding(FORM_PADDING)
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_tertiary.into()),
            border: border::rounded(RADIUS),
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The "Upload banner…" tile looks off when it is off (review nit): the muted text colour
    /// (`palette::text::muted`).
    #[test]
    fn upload_tile_dims_when_disabled() {
        let theme = Theme::DARK;
        let colors = theme.colors();
        assert_eq!(
            upload_tile_style(&theme, button::Status::Disabled).text_color,
            colors.text_tertiary
        );
        assert_eq!(
            upload_tile_style(&theme, button::Status::Active).text_color,
            colors.text_primary
        );
    }
}

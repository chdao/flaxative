//! The community Banners tab (Member cosmetics plan Task 31; spec §5.8): the community's own
//! name banners, which its members (and members of other communities they are in) can wear
//! behind their member-list row.
//!
//! ```text
//! Members can wear this community's banners …               3 / 20
//! [Upload banner]
//!   ┌ the picked file, cut to 5:1 from the middle ┐  Banner name [          ]
//!   └─────────────────────────────────────────────┘  [Cancel] [Upload]
//!   ┌──────────── 320 × 64 ────────────┐  ┌──────────────────────────────────┐
//!   └──────────────────────────────────┘  └──────────────────────────────────┘
//!   Harbour lights                         Fireflies            Animated
//!   Uploaded by Ada L. · Worn by 3         Uploaded by Ada L. · Worn by 0
//!   [Rename] [Delete]                      [Rename] [Delete]
//! ```
//!
//! The tab exists only while the account's server has member cosmetics and the user has
//! `CREATE_EXPRESSIONS` or `MANAGE_EXPRESSIONS` (the store's `settings_tabs`); [`model`] is
//! `None` otherwise. What it shows is the store's `selectors::cosmetics::banners_tab`: the
//! community's banners as last heard (fetched when the tab opens, then kept by
//! `GUILD_NAMEPLATES_UPDATE`), the count against the limit and whether the user may upload.
//!
//! - **The grid:** each banner's still picture at 320 × 64 (the 1x picture at a scale factor of
//!   1, the 2x one above it), its name, who uploaded it and how many wear it. An animated
//!   banner plays only while its picture is hovered, from its first frame, and never under
//!   reduced motion or while playback is not allowed (the member list's rule, spec §5.9).
//! - **Uploading** is the shared flow of `screens::main::banner_upload` (personal name
//!   banners client plan, Task 7), which the "Your banner" card uses too: "Upload banner" asks
//!   the shell for the system's open dialog ([`State::take_pick_request`]; it names the file
//!   with the injected `LocalFiles`), the shell reads the picked file
//!   ([`State::take_read_request`]) for the preview: the picture cut to 5:1 from the middle
//!   ([`centre_crop`], spec Q10), as the server stores it. "Upload" hands the file to the store (`UserAction::UploadNameplate`), which
//!   checks the name, the type and the size before anything is sent, and whose runtime sends
//!   it as a `data:` URI (`image_data_uri`). The form closes once the store took it.
//! - **Rename and delete** follow the store's permissions (`permissions::can_edit`): the
//!   creator with `CREATE_EXPRESSIONS`, anyone with `MANAGE_EXPRESSIONS`. "Delete" asks first:
//!   everyone wearing the banner loses it.
//! - A refused upload, rename or delete shows its reason under the buttons
//!   (`Cosmetics::banners_error`). A list that could not be fetched says so, with "Try
//!   again" (`Cosmetics::tab_list_failed`).
//! - The upload form and a rename close, or can be sent again, only once a snapshot that
//!   counted their submit shows the store's answer (`Cosmetics::banner_uploads`,
//!   `Cosmetics::banner_renames`): snapshots come over a watch channel, so an older one can
//!   arrive after the press. A picture's hover ends with the tab ([`sync_hover`]).

use flaxative_core::admin::guild::GuildTab;
use flaxative_core::admin::{AdminAction, SettingsTabRef};
use flaxative_core::chat::port::FileRef;
use flaxative_core::cosmetics::{CosmeticsError, GuildNameplates, permissions};
use flaxative_core::selectors::cosmetics::{BannerRow, BannersTab, banners_tab};
use flaxative_core::{App, MediaImage, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{CatalogueLimits, NAMEPLATE_NAME_MAX};
use iced::widget::image::Handle;
use iced::widget::text::LineHeight;
use iced::widget::{Column, Row, column, container, mouse_area, row, text};
use iced::{Center, Fill, Pixels, border};
use url::Url;

use crate::Element;
use crate::screens::main::banner_upload::{self, Host, Requests};
use crate::screens::main::media::{self, Hovered};
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::palette;
use crate::widgets::button as buttons;
use crate::widgets::text_input::{error_text, field, input};

/// The tab's name (the spec's string; the shell's header shows it) and the page's description.
pub const TITLE: &str = msg!("Banners");
pub const DESCRIPTION: &str = msg!(
    "Members can wear this community's banners behind their name in the member list, here and in the other communities they are in. Banners are cut to 5:1 from the middle."
);
/// The empty grid.
pub const NO_BANNERS: &str = msg!("This community has no banners yet.");
/// The upload's button, form and states.
pub const UPLOAD_BANNER: &str = msg!("Upload banner");
pub const NAME_LABEL: &str = msg!("Banner name");
pub const NAME_PLACEHOLDER: &str = msg!("Name your banner");
pub const UPLOAD: &str = msg!("Upload");
pub const UPLOADING: &str = msg!("Uploading…");
pub const CANCEL: &str = msg!("Cancel");
/// A banner's buttons; "Save" is the spec's string.
pub const RENAME: &str = msg!("Rename");
pub const SAVE: &str = msg!("Save");
pub const DELETE: &str = msg!("Delete");
pub const DELETE_CONFIRM: &str = msg!("Delete this banner? Everyone wearing it loses it.");
/// The mark of an animated banner.
pub const ANIMATED: &str = msg!("Animated");
/// What a refused upload, rename or delete says, beside the server's own message.
pub const BLOCKED_ERROR: &str = msg!("This community blocks that banner.");
pub const UNKNOWN_ERROR: &str = msg!("That banner is no longer available.");
/// A 429 that named no wait; one that did says how long ([`cosmetics_picker::rate_limited_text`](crate::screens::main::cosmetics_picker::rate_limited_text)).
pub const RATE_LIMITED_ERROR: &str = crate::screens::main::cosmetics_picker::RATE_LIMITED_SAVE;
/// The list could not be fetched, and its button.
pub const LOAD_ERROR: &str = msg!("This community's banners could not be loaded.");
pub const TRY_AGAIN: &str = msg!("Try again");

/// The open dialog's filter of "Upload banner", the stored size the preview is drawn at, and
/// the upload flow: the shared module's (personal name banners client plan, Task 7).
pub use crate::screens::main::banner_upload::{
    CROP_HEIGHT, CROP_NOTE, CROP_WIDTH, IMAGE_FILTER, NO_PREVIEW, READING, ReadRequest, UploadForm,
    centre_crop, crop_preview, decode_preview, refusal,
};

/// A picture's size in the grid (and the preview's): the 1x picture's (320 × 64, spec §7).
pub const TILE_WIDTH: f32 = 320.0;
pub const TILE_HEIGHT: f32 = 64.0;

const SECTION_GAP: f32 = 16.0;
const DESCRIPTION_SIZE: f32 = 14.0;
const DESCRIPTION_LINE: f32 = 20.0;
const GRID_GAP: f32 = 24.0;
const TILE_GAP: f32 = 6.0;
const NAME_SIZE: f32 = 15.0;
const META_SIZE: f32 = 13.0;
const BUTTONS_GAP: f32 = 8.0;
const RADIUS: f32 = 8.0;
const FORM_PADDING: f32 = 16.0;

/// "3 / 20": the banners the community has, against its limit.
#[must_use]
pub fn count_text(count: u32, limit: u32) -> String {
    format!("{count} / {limit}")
}

/// "Worn by 1" … : how many memberships wear a banner.
#[must_use]
pub fn worn_by_text(count: u32) -> String {
    tf!(msg!("Worn by {count}"), count = count)
}

/// "Uploaded by Ada L.".
#[must_use]
pub fn creator_text(name: &str) -> String {
    tf!(msg!("Uploaded by {name}"), name = name)
}

/// A refused upload, rename or delete as the page shows it.
#[must_use]
pub fn error_text_for(error: &CosmeticsError, now: fluxer_proto::Timestamp) -> String {
    match error {
        CosmeticsError::Blocked => t(BLOCKED_ERROR).to_owned(),
        CosmeticsError::Unknown => t(UNKNOWN_ERROR).to_owned(),
        CosmeticsError::RateLimited { .. } => {
            crate::screens::main::cosmetics_picker::rate_limited_text(error.retry_in(now))
        }
        CosmeticsError::Other(message) if !message.trim().is_empty() => message.clone(),
        CosmeticsError::Other(_) => t(flaxative_core::channel_create::UNEXPECTED_ERROR).to_owned(),
        // Only the personal banner requests answer these (personal name banners).
        CosmeticsError::MaxPersonal => {
            t(flaxative_core::cosmetics::personal::PERSONAL_MAX).to_owned()
        }
        CosmeticsError::Busy { .. } => {
            t(flaxative_core::cosmetics::personal::PERSONAL_BUSY).to_owned()
        }
    }
}

/// A banner being renamed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Renaming {
    pub id: Snowflake,
    pub name: String,
    /// "Save" was pressed: the store's `Cosmetics::banner_renames` then, as
    /// [`UploadForm`]'s.
    submitted: Option<u64>,
}

/// What the tab keeps between frames.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The open dialog and the read of the picked file (the shared flow).
    requests: Requests,
    pub upload: Option<UploadForm>,
    pub renaming: Option<Renaming>,
    /// The banner whose "Delete" asks to confirm.
    pub deleting: Option<Snowflake>,
}

impl State {
    /// Whether the open dialog was asked for since the last call (the shell shows it with the
    /// injected `Dialogs` and names the file with `LocalFiles`).
    pub fn take_pick_request(&mut self) -> bool {
        self.requests.take_pick_request()
    }

    /// The picked file to read for its preview, once.
    pub fn take_read_request(&mut self) -> Option<ReadRequest> {
        self.requests.take_read_request()
    }
}

/// Forgets what belonged to settings that are closed or to another tab, a banner that is
/// gone, and a form the store took (its write answered without a refusal).
///
/// Snapshots come over a watch channel: one published before the store took a submit can be
/// read after it. Only a snapshot whose count of uploads (renames) is past the one noted at
/// the submit decides whether the form closes or can be sent again (review of PR #1487).
pub fn sync(state: &mut State, app: &App) {
    let open = app
        .admin
        .guild_settings
        .as_ref()
        .filter(|open| open.tab == flaxative_core::admin::guild::GuildTab::Banners);
    let Some(open) = open else {
        *state = State::default();
        return;
    };
    let guild = open.guild_id;
    let busy = app.cosmetics.banners_busy(guild);
    let refused = app.cosmetics.banners_error(guild).is_some();
    let uploads = app.cosmetics.banner_uploads();
    if let Some(form) = &mut state.upload
        && form.submitted().is_some_and(|seen| uploads != seen)
        && !busy
    {
        if refused {
            form.reopen();
        } else {
            state.upload = None;
        }
    }
    let renames = app.cosmetics.banner_renames();
    if let Some(renaming) = &mut state.renaming
        && renaming.submitted.is_some_and(|seen| renames != seen)
        && !busy
    {
        if refused {
            renaming.submitted = None;
        } else {
            state.renaming = None;
        }
    }
    let listed = |id: Snowflake| {
        app.cosmetics
            .guild_lists
            .get(&guild)
            .and_then(GuildNameplates::nameplates)
            .is_some_and(|list| list.iter().any(|plate| plate.id == id))
    };
    if state.renaming.as_ref().is_some_and(|r| !listed(r.id)) {
        state.renaming = None;
    }
    if state.deleting.is_some_and(|id| !listed(id)) {
        state.deleting = None;
    }
}

/// Forgets a banner picture's hover once the Banners tab is not shown: its exit never comes
/// when the tab or the settings close under the pointer, and a hover kept would play that
/// banner, mid-animation, when the tab opens again (review of PR #1487).
pub fn sync_hover(media: &mut media::State, app: &App) {
    if open_page(app).is_none()
        && let Some(target @ Hovered::Nameplate(_)) = media.hovered
    {
        media.unhover(target);
    }
}

/// What the user did on the tab.
#[derive(Clone, Debug)]
pub enum Message {
    /// "Upload banner".
    Upload,
    /// The file the open dialog answered with, as `LocalFiles` names it (`None`: cancelled).
    Picked(Option<FileRef>),
    /// The picked file was read and its preview decoded off the UI thread
    /// ([`decode_preview`]; `None`: it could not be).
    Read {
        file: FileRef,
        preview: Option<Handle>,
    },
    /// The upload form's name.
    Name(String),
    /// "Upload".
    Submit,
    /// "Cancel" of the upload form.
    CancelUpload,
    /// "Rename" on a banner, its name typed, "Save", "Cancel".
    Rename(Snowflake),
    RenameInput(String),
    SaveRename,
    CancelRename,
    /// "Delete" on a banner, then the confirm's "Delete" or "Cancel".
    Delete(Snowflake),
    ConfirmDelete,
    CancelDelete,
    /// The pointer entered (`true`) or left a banner's picture: the shell tells the media
    /// state ([`Hovered::Nameplate`]); nothing for the store.
    Hover(Snowflake, bool),
    /// "Try again" after the list could not be fetched.
    Retry,
}

/// The tab as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BannersPage {
    pub guild_id: Snowflake,
    /// The store's model of the tab.
    pub tab: BannersTab,
    /// Whether the user may rename and delete each row's banner, by row.
    pub editable: Vec<bool>,
    /// The list has not arrived yet.
    pub loading: bool,
    /// The list could not be fetched ("Try again" asks again).
    pub failed: bool,
    /// A write of the tab is on its way.
    pub busy: bool,
    /// Why the last upload, rename or delete was refused.
    pub error: Option<String>,
}

/// The Banners tab of `guild`: `None` while the account's server has no member cosmetics, or
/// when the user may not open it (`CREATE_EXPRESSIONS` or `MANAGE_EXPRESSIONS`).
#[must_use]
pub fn model(app: &App, guild: Snowflake) -> Option<BannersPage> {
    if !permissions::can_open_banners_tab(app, guild) {
        return None;
    }
    let list = app
        .cosmetics
        .guild_lists
        .get(&guild)
        .and_then(GuildNameplates::nameplates);
    let tab = banners_tab(app, guild);
    let editable = tab
        .rows
        .iter()
        .map(|row| {
            list.and_then(|list| list.iter().find(|plate| plate.id == row.id))
                .is_some_and(|plate| permissions::can_edit(app, guild, plate))
        })
        .collect();
    let failed = app.cosmetics.tab_list_failed(guild);
    Some(BannersPage {
        guild_id: guild,
        tab,
        editable,
        loading: list.is_none() && !failed,
        failed,
        busy: app.cosmetics.banners_busy(guild),
        error: app
            .cosmetics
            .banners_error(guild)
            .map(|error| error_text_for(error, app.notif_settings.now())),
    })
}

/// The open community settings' Banners tab.
fn open_page(app: &App) -> Option<BannersPage> {
    let open = app.admin.guild_settings.as_ref()?;
    if open.tab != flaxative_core::admin::guild::GuildTab::Banners {
        return None;
    }
    model(app, open.guild_id)
}

/// The most bytes read of a picked file: the upload limit as the catalogue says.
fn upload_limit(app: &App) -> u64 {
    app.cosmetics
        .catalogue
        .loaded()
        .map_or(CatalogueLimits::DEFAULT_UPLOAD_MAX_BYTES, |catalogue| {
            catalogue.limits.upload_max_bytes
        })
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let Some(page) = open_page(app) else {
        return Vec::new();
    };
    let guild = page.guild_id;
    match message {
        Message::Upload => {
            if page.tab.can_upload {
                state.requests.ask();
            }
            Vec::new()
        }
        Message::Picked(None) => Vec::new(),
        Message::Picked(Some(file)) => {
            if !page.tab.can_upload {
                return Vec::new();
            }
            state.upload = Some(UploadForm::picked(
                file,
                upload_limit(app),
                &mut state.requests,
            ));
            Vec::new()
        }
        Message::Read { file, preview } => {
            if let Some(form) = &mut state.upload {
                form.read(&file, preview);
            }
            Vec::new()
        }
        Message::Name(name) => {
            if let Some(form) = &mut state.upload {
                form.name = name.chars().take(NAMEPLATE_NAME_MAX).collect();
            }
            Vec::new()
        }
        Message::Submit => match &mut state.upload {
            Some(form) if form.can_submit() && page.tab.can_upload => {
                form.submit(app.cosmetics.banner_uploads());
                vec![UserAction::UploadNameplate {
                    guild,
                    name: form.name.trim().to_owned(),
                    file: form.file.clone(),
                }]
            }
            _ => Vec::new(),
        },
        // The form's refusal goes with it (UI review finding 5).
        Message::CancelUpload => {
            state.upload = None;
            state.requests.forget_read();
            vec![UserAction::DismissCosmeticsErrors { guild }]
        }
        Message::Rename(id) => {
            if let Some(row) = editable_row(&page, id) {
                state.deleting = None;
                state.renaming = Some(Renaming {
                    id,
                    name: row.name.clone(),
                    submitted: None,
                });
            }
            Vec::new()
        }
        Message::RenameInput(name) => {
            if let Some(renaming) = &mut state.renaming {
                renaming.name = name.chars().take(NAMEPLATE_NAME_MAX).collect();
            }
            Vec::new()
        }
        Message::SaveRename => match &mut state.renaming {
            Some(renaming)
                if renaming.submitted.is_none() && editable_row(&page, renaming.id).is_some() =>
            {
                renaming.submitted = Some(app.cosmetics.banner_renames());
                vec![UserAction::RenameNameplate {
                    guild,
                    id: renaming.id,
                    name: renaming.name.trim().to_owned(),
                }]
            }
            _ => Vec::new(),
        },
        Message::CancelRename => {
            state.renaming = None;
            vec![UserAction::DismissCosmeticsErrors { guild }]
        }
        Message::Delete(id) => {
            if editable_row(&page, id).is_some() {
                state.renaming = None;
                state.deleting = Some(id);
            }
            Vec::new()
        }
        Message::ConfirmDelete => match state.deleting.take() {
            Some(id) if editable_row(&page, id).is_some() => {
                vec![UserAction::DeleteNameplate { guild, id }]
            }
            _ => Vec::new(),
        },
        Message::CancelDelete => {
            state.deleting = None;
            Vec::new()
        }
        Message::Hover(..) => Vec::new(),
        // Selecting the open tab again changes no tab; the store then asks for the list.
        Message::Retry if page.failed => vec![UserAction::Admin(AdminAction::SelectTab(
            SettingsTabRef::Guild(GuildTab::Banners),
        ))],
        Message::Retry => Vec::new(),
    }
}

/// Row `id` of the page, when the user may rename and delete it.
fn editable_row(page: &BannersPage, id: Snowflake) -> Option<&BannerRow> {
    page.tab
        .rows
        .iter()
        .zip(&page.editable)
        .find(|(row, editable)| row.id == id && **editable)
        .map(|(row, _)| row)
}

/// Whether banners animate at all: not under reduced motion, and only while playback is
/// allowed (spec §5.9; `gif_auto_play` does not matter, they never play by themselves).
#[must_use]
pub fn animation_allowed(app: &App) -> bool {
    !media::reduced_motion(app) && media::playback_allowed(app)
}

/// A row's pictures at the scale banners are decoded at.
fn picture_urls(row: &BannerRow, scale: f32) -> Option<MediaImage> {
    let banner = row.banner.as_ref()?;
    Some(MediaImage {
        still: banner.still_at(scale).clone(),
        animated: banner.animated_at(scale).cloned(),
    })
}

/// The banner pictures the open Banners tab shows, for the shell to ask for through the
/// restricted loader: every row's still picture, and the animation of the hovered row while
/// banners may animate. Empty while the tab is not open.
#[must_use]
pub fn wanted(app: &App, media: &media::State) -> (Vec<Url>, Option<Url>) {
    let Some(page) = open_page(app) else {
        return (Vec::new(), None);
    };
    let scale = media::banner_scale(app, media);
    let mut still = Vec::new();
    let mut animated = None;
    for row in &page.tab.rows {
        let Some(urls) = picture_urls(row, scale) else {
            continue;
        };
        if !still.contains(&urls.still) {
            still.push(urls.still);
        }
        if media.is_hovered(Hovered::Nameplate(row.id)) && animation_allowed(app) {
            animated = urls.animated;
        }
    }
    (still, animated)
}

/// What a banner's picture draws: the animation from its first frame while hovered (and
/// banners may animate), from when it arrived if it loaded after the hover began; else the
/// still picture, once loaded.
#[must_use]
pub fn picture(app: &App, media: &media::State, row: &BannerRow) -> Option<Handle> {
    let urls = picture_urls(row, media::banner_scale(app, media))?;
    media.hovered_banner(
        &urls.still,
        urls.animated.as_ref(),
        Hovered::Nameplate(row.id),
        animation_allowed(app),
    )
}

/// The tab.
pub fn view<'a>(
    app: &'a App,
    page: &BannersPage,
    state: &'a State,
    media: &'a media::State,
) -> Element<'a, Message> {
    // The shell's header names the tab; the page starts with what it is for and the count.
    let header = row![
        container(description(t(DESCRIPTION))).width(Fill),
        text(count_text(page.tab.count, page.tab.limit))
            .size(DESCRIPTION_SIZE)
            .line_height(LineHeight::Absolute(Pixels(DESCRIPTION_LINE)))
            .font(FONT_SANS_MEDIUM)
            .style(secondary),
    ]
    .spacing(GRID_GAP)
    .align_y(iced::Top);
    let mut page_column = Column::new().spacing(SECTION_GAP).push(header);
    if page.tab.can_upload && state.upload.is_none() {
        page_column = page_column.push(
            buttons::primary(t(UPLOAD_BANNER))
                .width(iced::Length::Shrink)
                .padding([0, 12])
                .on_press_maybe((!page.busy).then_some(Message::Upload)),
        );
    }
    if let Some(form) = &state.upload {
        page_column = page_column.push(upload_form(form));
    }
    if let Some(error) = &page.error {
        page_column = page_column.push(error_text(error.clone()));
    }
    if page.failed {
        page_column = page_column.push(
            column![
                error_text(t(LOAD_ERROR).to_owned()),
                buttons::secondary(t(TRY_AGAIN))
                    .width(iced::Length::Shrink)
                    .padding([0, 12])
                    .on_press(Message::Retry),
            ]
            .spacing(BUTTONS_GAP),
        );
    } else if page.tab.rows.is_empty() {
        if !page.loading {
            page_column = page_column.push(description(t(NO_BANNERS)));
        }
    } else {
        let tiles = page
            .tab
            .rows
            .iter()
            .zip(&page.editable)
            .map(|(row, editable)| tile(app, row, *editable, state, media, page.busy));
        page_column = page_column.push(
            Row::with_children(tiles)
                .spacing(GRID_GAP)
                .wrap()
                .vertical_spacing(GRID_GAP),
        );
    }
    page_column.width(Fill).into()
}

fn secondary(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_secondary),
    }
}

fn description<'a>(content: &str) -> Element<'a, Message> {
    text(content.to_owned())
        .size(DESCRIPTION_SIZE)
        .line_height(LineHeight::Absolute(Pixels(DESCRIPTION_LINE)))
        .style(secondary)
        .into()
}

/// A picture slot of the grid's size: the picture covering it, or the empty surface (the
/// shared flow's: the grid's pictures are the preview's size).
fn frame<'a>(picture: Option<Handle>) -> Element<'a, Message> {
    banner_upload::frame(picture)
}

/// The upload form: the preview cut to 5:1, the name, "Cancel" and "Upload".
fn upload_form(form: &UploadForm) -> Element<'_, Message> {
    let preview = banner_upload::preview(form, Host::BannersTab);
    // From the press until a snapshot shows the store's answer.
    let sending = form.sending();
    let name = field(
        t(NAME_LABEL),
        input(t(NAME_PLACEHOLDER), &form.name)
            .on_input(Message::Name)
            .on_submit(Message::Submit),
        None,
    );
    let actions = row![
        buttons::secondary(t(CANCEL)).on_press(Message::CancelUpload),
        buttons::primary(t(if sending { UPLOADING } else { UPLOAD }))
            .on_press_maybe((!sending && form.refused.is_none()).then_some(Message::Submit)),
    ]
    .spacing(BUTTONS_GAP);
    container(
        row![
            preview,
            column![name, actions].spacing(SECTION_GAP).width(Fill)
        ]
        .spacing(GRID_GAP),
    )
    .padding(FORM_PADDING)
    .width(Fill)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary.into()),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    })
    .into()
}

/// One banner of the grid: its picture (animated while hovered), its name, who uploaded it,
/// how many wear it, and "Rename" and "Delete" for a user who may.
fn tile<'a>(
    app: &'a App,
    row: &BannerRow,
    editable: bool,
    state: &'a State,
    media: &'a media::State,
    busy: bool,
) -> Element<'a, Message> {
    let id = row.id;
    let picture = mouse_area(frame(picture(app, media, row)))
        .on_enter(Message::Hover(id, true))
        .on_exit(Message::Hover(id, false));
    let animated = row
        .banner
        .as_ref()
        .is_some_and(|banner| banner.animated.is_some());
    let name_line = iced::widget::Row::new()
        .spacing(BUTTONS_GAP)
        .align_y(Center)
        .push(
            text(row.name.clone())
                .size(NAME_SIZE)
                .line_height(LineHeight::Relative(1.4))
                .font(FONT_SANS_SEMIBOLD)
                .style(palette::text::default)
                .width(Fill),
        )
        .push(animated.then(|| {
            text(t(ANIMATED))
                .size(META_SIZE)
                .font(FONT_SANS_MEDIUM)
                .style(secondary)
        }));
    let meta: Vec<String> = row
        .creator_name
        .as_deref()
        .map(creator_text)
        .into_iter()
        .chain(row.worn_by.map(worn_by_text))
        .collect();
    let mut column = Column::new()
        .spacing(TILE_GAP)
        .width(TILE_WIDTH)
        .push(picture)
        .push(name_line);
    if !meta.is_empty() {
        column = column.push(
            text(meta.join(" · "))
                .size(META_SIZE)
                .line_height(LineHeight::Relative(1.4))
                .style(secondary),
        );
    }
    if !editable {
        return column.into();
    }
    let renaming = state.renaming.as_ref().filter(|renaming| renaming.id == id);
    let controls: Element<'a, Message> = if let Some(renaming) = renaming {
        let sending = renaming.submitted.is_some();
        column![
            input(t(NAME_PLACEHOLDER), &renaming.name)
                .on_input(Message::RenameInput)
                .on_submit(Message::SaveRename),
            row![
                buttons::secondary(t(CANCEL)).on_press(Message::CancelRename),
                buttons::primary(t(SAVE)).on_press_maybe((!sending).then_some(Message::SaveRename)),
            ]
            .spacing(BUTTONS_GAP),
        ]
        .spacing(TILE_GAP)
        .into()
    } else if state.deleting == Some(id) {
        column![
            text(t(DELETE_CONFIRM))
                .size(META_SIZE)
                .line_height(LineHeight::Relative(1.4))
                .style(palette::text::default),
            row![
                buttons::secondary(t(CANCEL)).on_press(Message::CancelDelete),
                buttons::secondary(t(DELETE))
                    .style(palette::button::danger)
                    .on_press_maybe((!busy).then_some(Message::ConfirmDelete)),
            ]
            .spacing(BUTTONS_GAP),
        ]
        .spacing(TILE_GAP)
        .into()
    } else {
        row![
            buttons::secondary(t(RENAME)).on_press_maybe((!busy).then_some(Message::Rename(id))),
            buttons::secondary(t(DELETE)).on_press_maybe((!busy).then_some(Message::Delete(id))),
        ]
        .spacing(BUTTONS_GAP)
        .into()
    };
    column.push(controls).into()
}

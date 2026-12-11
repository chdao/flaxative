//! The community Soundboard tab (#1573;
//! `fork:fluxer_app/src/features/guild/components/modals/guild_tabs/GuildSoundboardTab.{tsx,module.css}`
//! with `UploadSlotInfo` and `UploadDropZone`): the community's sounds, uploading one,
//! previewing, editing and deleting them.
//!
//! ```text
//! [Q Search sounds                                              ]
//! +------------------------------------------------------------+
//! | Sound slots                                [^ Upload sound] |
//! | 5 / 200                                                     |
//! | Sounds can be up to 30 seconds long and must be 20MB or ... |
//! +------------------------------------------------------------+
//! +- - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -+
//! |                           (^)                                |
//! |        Drag and drop an audio file here (one at a time)      |
//! +- - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -+
//! | (📯) airhorn                                     [>] [/] [x] |
//! |      1.2s · 80% volume · Uploaded by Charlie                 |
//! ```
//!
//! The tab exists with `CREATE_EXPRESSIONS` or `MANAGE_EXPRESSIONS` on an instance with the
//! soundboard (the store's `settings_tabs`). What it lists is the store's
//! `selectors::guild_soundboard_tab`: the community's sounds (fetched again each time the
//! tab opens, [`sync`]: `UserAction::LoadGuildSounds`), those the search matches best first,
//! the slot counter and what the user may do. The slot counter, "Upload sound" and the drop
//! zone show with `CREATE_EXPRESSIONS`; a sound's edit and delete buttons with
//! `MANAGE_EXPRESSIONS`, or `CREATE_EXPRESSIONS` for one's own sound.
//!
//! The dialogs are the soundboard popout's own (`screens::main::soundboard`): the upload
//! dialog with its trimmer, the edit dialog and the delete confirmation, kept in
//! [`State::dialogs`] and drawn over the screen by [`over`]; the shell runs their file
//! reads, open dialogs, outlines and trims as it does the popout's, and answers here
//! ([`Message::Dialog`]). "Upload sound" asks for the system's open dialog
//! ([`State::take_pick_request`]) and opens the upload dialog once a file is picked
//! ([`Message::Picked`]; nothing when cancelled); the first file of a drop on the window
//! while the tab shows opens it with that file. Unlike the
//! original, whose trimmer comes first and its "Add sound" modal after it, the dialog asks
//! for the name, volume and emoji first and trims on "Upload", as the popout's does.
//!
//! With every slot taken, "Upload sound" and a drop say "No sound slots available" instead;
//! a deletion the server refuses says "Couldn't delete this sound" (both alerts, as the
//! original's `GenericErrorModal`), on the tab only: a refusal not said by the time the tab
//! is left is not said later. Leaving the tab, or the account ([`State::leave_account`]),
//! closes the dialogs; the ids they hand out keep counting, so a late answer never reaches
//! a later dialog.

use std::path::PathBuf;

use flaxative_core::admin::guild::GuildTab;
use flaxative_core::selectors::{SoundboardTabModel, SoundboardTabRow, guild_soundboard_tab};
use flaxative_core::voice::{MAX_SOUND_BYTES, SoundsStatus};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{Direction, msg, t, tf};
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{
    Column, button, column, container, mouse_area, responsive, row, space, stack, svg, text,
};
use iced::{Center, Color, Fill, Padding, Pixels, border};
use url::Url;

use crate::Element;
use crate::screens::entity_settings::invite_list;
use crate::screens::main::media;
use crate::screens::main::message_actions::confirm;
use crate::screens::main::soundboard::{self as popout, EmojiImage, trimmer};
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::text_input::synced;
use crate::widgets::tooltip::tooltip_for;

pub const SEARCH_SOUNDS: &str = msg!("Search sounds");
pub const SOUND_SLOTS: &str = msg!("Sound slots");
pub const UPLOAD_SOUND: &str = msg!("Upload sound");
pub const DROP_SOUND: &str = msg!("Drag and drop an audio file here (one at a time)");
pub const NO_SOUND_SLOTS: &str = msg!("No sound slots available");
pub const NO_SOUND_SLOTS_BODY: &str =
    msg!("You've reached the maximum number of sounds. Delete some existing sounds to make room.");
pub const NO_SOUNDS: &str = msg!("No sounds yet");
pub const NO_SOUNDS_BODY: &str =
    msg!("Upload short clips that members can play for everyone in voice channels.");
pub const NO_SOUNDS_FOUND: &str = msg!("No sounds found");
pub const NO_SOUNDS_FOUND_BODY: &str = msg!("No sounds found matching your search.");
pub const FAILED_TO_LOAD: &str = msg!("Failed to load sounds");
pub const FAILED_TO_LOAD_BODY: &str = msg!("There was an error loading the sounds. Try again.");
pub const TRY_AGAIN: &str = msg!("Try again");
pub const COULD_NOT_DELETE: &str = msg!("Couldn't delete this sound");
pub const TRY_AGAIN_IN_A_MOMENT: &str = flaxative_core::admin::bans::TRY_AGAIN_IN_A_MOMENT;

/// "Sounds can be up to {maxSeconds} seconds long and must be {maxSize} or smaller. …".
#[must_use]
pub fn requirements() -> String {
    tf!(
        msg!(
            "Sounds can be up to {maxSeconds} seconds long and must be {maxSize} or smaller. MP3, OGG, M4A, and WAV files work. You can trim longer files before uploading."
        ),
        maxSeconds = trimmer::SOUNDBOARD.max.as_secs(),
        maxSize = trimmer::size_limit(MAX_SOUND_BYTES)
    )
}

/// "n / limit".
#[must_use]
pub fn slots_text(count: usize, limit: usize) -> String {
    format!("{count} / {limit}")
}

/// `SOUND_DETAILS_DESCRIPTOR` and `UPLOADED_BY_DESCRIPTOR`: "1.2s · 80% volume", then
/// " · Uploaded by {name}" when the uploader is known. The length in seconds with at most
/// one decimal (`unitDisplay: 'narrow'`), the volume rounded to a whole percent.
#[must_use]
pub fn details(duration_ms: u64, volume: f64, uploader: Option<&str>) -> String {
    #[allow(clippy::cast_precision_loss)]
    let seconds = (duration_ms as f64 / 100.0).round() / 10.0;
    let seconds = if seconds.fract() == 0.0 {
        format!("{seconds:.0}s")
    } else {
        format!("{seconds:.1}s")
    };
    let percent = (volume.clamp(0.0, 1.0) * 100.0).round();
    let mut line = tf!(
        msg!("{duration} · {volume} volume"),
        duration = seconds,
        volume = format!("{percent:.0}%")
    );
    if let Some(name) = uploader {
        line.push_str(" · ");
        line.push_str(&tf!(msg!("Uploaded by {name}"), name = name));
    }
    line
}

/// The tooltips of a row's buttons.
#[must_use]
pub fn preview_label(name: &str) -> String {
    tf!(msg!("Preview {name}"), name = name)
}

#[must_use]
pub fn edit_label(name: &str) -> String {
    tf!(msg!("Edit {name}"), name = name)
}

#[must_use]
pub fn delete_label(name: &str) -> String {
    tf!(msg!("Delete {name}"), name = name)
}

/// `.container { gap: 1rem }`.
const GAP: f32 = 16.0;
/// `.list { gap: var(--spacing-1) }`; `.row { gap: var(--spacing-3); padding:
/// var(--spacing-2) var(--spacing-3) }`.
const LIST_GAP: f32 = 4.0;
const ROW_GAP: f32 = 12.0;
const ROW_PADDING: [f32; 2] = [8.0, 12.0];
/// `.rowEmoji { 2.25rem }` around a 24 px emoji.
const EMOJI_BOX: f32 = 36.0;
const EMOJI_SIZE: f32 = 24.0;
/// `.rowName { font-size: 0.9375rem }`, `.rowMeta { font-size: 0.8125rem }`.
const NAME_SIZE: f32 = 15.0;
const META_SIZE: f32 = 13.0;
/// `.iconButton { 2rem }` with a 16 px icon; `.rowActions { gap: var(--spacing-1) }`.
const ICON_BUTTON: f32 = 32.0;
const ICON: f32 = 16.0;
const ACTIONS_GAP: f32 = 4.0;
/// The search field's glass.
const SEARCH_ICON: f32 = 16.0;
/// `UploadSlotInfo`: `.container { gap: 0.5rem; border-radius: 0.375rem; padding: 1rem }`,
/// `.title { 0.875rem / 1.25rem }`, `.stats { margin-top: 0.25rem; 0.75rem / 1rem }`.
const SLOTS_GAP: f32 = 8.0;
const SLOTS_RADIUS: f32 = 6.0;
const SLOTS_PADDING: f32 = 16.0;
const SLOTS_TITLE: f32 = 14.0;
const SLOTS_SMALL: f32 = 12.0;
/// `UploadDropZone`: `.dropZone { border: 0.125rem dashed; padding: 2rem }`, `.icon { 3rem;
/// margin-bottom: 0.5rem }`, `.description { 0.875rem / 1.25rem }`.
const DROP_BORDER: f32 = 2.0;
const DROP_PADDING: f32 = 32.0;
const DROP_ICON: f32 = 48.0;
const DROP_HEIGHT: f32 = DROP_PADDING * 2.0 + DROP_ICON + 8.0 + 20.0;
const DASH: f32 = 6.0;
const DASH_GAP: f32 = 4.0;

/// What the tab keeps between frames.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// What is typed into the search.
    pub query: String,
    /// The upload dialog (with its trimmer), the edit dialog and the delete confirmation:
    /// the popout's, for this tab's community.
    pub dialogs: popout::State,
    /// A file is dragged over the window: the drop zone is lit.
    pub dragging: bool,
    /// "No sound slots available" is up.
    pub no_slots: bool,
    /// The community whose sounds were asked for since the tab opened.
    loaded: Option<Snowflake>,
    /// The store's `delete_failures` already said, or there when the tab was last opened or
    /// left: a refusal shows only on the tab, while it shows (#1573 review).
    seen_delete_failures: u32,
    /// "Upload sound" asked for the system's open dialog, for this community, until the
    /// shell takes it ([`State::take_pick_request`]).
    pick_request: Option<Snowflake>,
    /// A file of the drop under way was taken: the drop's other files are not (the
    /// original takes the first one).
    drop_taken: bool,
}

impl State {
    /// The open dialog "Upload sound" asked for, once: the shell shows it and answers with
    /// [`Message::Picked`] for that community.
    pub fn take_pick_request(&mut self) -> Option<Snowflake> {
        self.pick_request.take()
    }

    /// The window shows another account (#1379): the dialogs close with the reads they wait
    /// for, the trimmer's preview stops (what the leaving account's store is to hear), and
    /// the tab is fetched again when it next shows.
    pub fn leave_account(&mut self) -> Vec<UserAction> {
        let stop = self.dialogs.leave_account();
        self.loaded = None;
        self.no_slots = false;
        self.pick_request = None;
        self.dragging = false;
        stop
    }

    /// Back to a fresh tab: the search, the alerts, the dialogs (the trimmer's preview
    /// stops: what the store is to hear) go. The ids the dialogs hand out keep counting, so
    /// a late answer for an earlier opening never reaches a later one.
    fn reset(&mut self, loaded: Option<Snowflake>, app: &App) -> Vec<UserAction> {
        let stop = self.leave_account();
        self.query.clear();
        self.drop_taken = false;
        self.loaded = loaded;
        self.seen_delete_failures = app.voice.soundboard.delete_failures;
        stop
    }
}

/// What the user did on the tab, or what the shell answered its dialogs.
#[derive(Clone, Debug)]
pub enum Message {
    Search(String),
    /// "Upload sound".
    Upload,
    /// A file was dropped on the window while the tab shows.
    Dropped(PathBuf),
    /// The drop's files have all arrived (the shell sends it after the first).
    DropEnded,
    /// The open dialog of "Upload sound" closed: the file picked for `guild_id`, if any.
    Picked {
        guild_id: Snowflake,
        path: Option<PathBuf>,
    },
    Preview(Snowflake),
    Edit(Snowflake),
    Delete(Snowflake),
    /// Something in a dialog, or the shell's answer to it.
    Dialog(popout::Message),
    /// "Try again" under a list that could not be loaded.
    Retry,
    /// "Close" of an alert.
    DismissAlert,
}

/// The community whose Soundboard tab is open.
#[must_use]
pub fn open_guild(app: &App) -> Option<Snowflake> {
    app.admin
        .guild_settings
        .as_ref()
        .filter(|open| open.tab == GuildTab::Soundboard)
        .map(|open| open.guild_id)
}

/// The tab of `guild_id`, as the store models it for the search typed.
#[must_use]
pub fn model(app: &App, guild_id: Snowflake, state: &State) -> Option<SoundboardTabModel> {
    guild_soundboard_tab(app, guild_id, &state.query)
}

/// Follows the store: the list is fetched again once each time the tab opens on a
/// community; leaving the tab forgets the search and closes its dialogs (what plays in the
/// trimmer stops). What the store is to hear.
pub fn sync(state: &mut State, app: &App) -> Vec<UserAction> {
    let Some(guild_id) = open_guild(app) else {
        // Off the tab, what is refused is not said later.
        state.seen_delete_failures = app.voice.soundboard.delete_failures;
        if state.loaded.is_none()
            && !state.dialogs.has_dialog()
            && state.query.is_empty()
            && !state.no_slots
        {
            return Vec::new();
        }
        return state.reset(None, app);
    };
    state.dialogs.sync(app);
    if state.loaded == Some(guild_id) {
        return Vec::new();
    }
    let mut actions = state.reset(Some(guild_id), app);
    actions.push(UserAction::LoadGuildSounds(guild_id));
    actions
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let Some(guild_id) = open_guild(app) else {
        return Vec::new();
    };
    match message {
        Message::Search(query) => state.query = query,
        Message::Upload => {
            if let Some(model) = model(app, guild_id, state).filter(|model| model.can_upload) {
                if model.slots_full() {
                    state.no_slots = true;
                } else if !state.dialogs.has_dialog() {
                    // The dialog opens once a file is picked (the original opens nothing
                    // when the picker is cancelled).
                    state.pick_request = Some(guild_id);
                }
            }
        }
        Message::Picked {
            guild_id: picked_for,
            path: Some(path),
        } if picked_for == guild_id && !state.dialogs.has_dialog() => {
            return open_with(state, guild_id, path, app);
        }
        Message::Picked { .. } => {}
        Message::DropEnded => state.drop_taken = false,
        Message::Dropped(path) => {
            state.dragging = false;
            // The first file of a drop only.
            if std::mem::replace(&mut state.drop_taken, true) {
                return Vec::new();
            }
            if state.dialogs.upload.is_some() {
                return dialog(
                    state,
                    popout::Message::Upload(popout::upload::Message::Dropped(path)),
                    app,
                );
            }
            if state.dialogs.has_dialog() {
                return Vec::new();
            }
            return open_with(state, guild_id, path, app);
        }
        Message::Preview(sound_id) => {
            if let Some(sound) = app.voice.soundboard.sound(Some(guild_id), sound_id) {
                return vec![UserAction::PreviewSound {
                    guild_id: Some(guild_id),
                    sound_id,
                    volume: Some(sound.volume),
                }];
            }
        }
        Message::Edit(sound_id) => state.dialogs.open_edit(app, guild_id, sound_id),
        Message::Delete(sound_id) => state.dialogs.ask_delete(app, guild_id, sound_id),
        Message::Dialog(message) => return dialog(state, message, app),
        Message::Retry => return vec![UserAction::LoadGuildSounds(guild_id)],
        Message::DismissAlert => {
            state.no_slots = false;
            state.seen_delete_failures = app.voice.soundboard.delete_failures;
        }
    }
    Vec::new()
}

/// Opens the upload dialog of `guild_id` with the file at `path`, or says every slot is
/// taken.
fn open_with(state: &mut State, guild_id: Snowflake, path: PathBuf, app: &App) -> Vec<UserAction> {
    let Some(model) = model(app, guild_id, state).filter(|model| model.can_upload) else {
        return Vec::new();
    };
    if model.slots_full() {
        state.no_slots = true;
        return Vec::new();
    }
    state.dialogs.open_upload(guild_id);
    dialog(
        state,
        popout::Message::Upload(popout::upload::Message::Dropped(path)),
        app,
    )
}

/// A message of the dialogs. "Close" never closes the popout (it is not open here).
fn dialog(state: &mut State, message: popout::Message, app: &App) -> Vec<UserAction> {
    if matches!(message, popout::Message::Close) {
        return Vec::new();
    }
    popout::update(&mut state.dialogs, message, app)
}

/// What Escape closes first on the tab: an alert, then the innermost dialog; `None` when
/// none is open.
pub fn escape(state: &mut State, app: &App) -> Option<Vec<UserAction>> {
    if alert(state, app).is_some() {
        let _ = update(state, Message::DismissAlert, app);
        return Some(Vec::new());
    }
    state.dialogs.has_dialog().then(|| state.dialogs.escape())
}

/// The alert up: "No sound slots available", or "Couldn't delete this sound" for a
/// deletion the server refused since the last was said.
#[must_use]
pub fn alert(state: &State, app: &App) -> Option<confirm::ConfirmModel> {
    // Only on the tab, while it shows.
    open_guild(app)?;
    let (title, body) = if state.no_slots {
        (t(NO_SOUND_SLOTS), t(NO_SOUND_SLOTS_BODY))
    } else if app.voice.soundboard.delete_failures != state.seen_delete_failures {
        (t(COULD_NOT_DELETE), t(TRY_AGAIN_IN_A_MOMENT))
    } else {
        return None;
    };
    Some(confirm::ConfirmModel {
        kind: confirm::Kind::Error,
        message: None,
        title: title.to_owned(),
        body: body.to_owned(),
        primary: t(confirm::CLOSE).to_owned(),
        danger: false,
        shift_tip: false,
        preview: false,
        alert: true,
        waiting: false,
    })
}

/// The emoji of `row` as drawn: its image at 24 px and, under the emoji picker grid's
/// rule, its animation.
fn row_emoji(app: &App, row: &SoundboardTabRow) -> Option<EmojiImage> {
    let emoji = popout::picker::sound_emoji(app, &row.sound)?;
    Some(EmojiImage {
        url: popout::edit::emoji_url(app, &emoji, EMOJI_SIZE),
        animated: media::animate_emoji(app)
            .then(|| popout::animation_url(&emoji, app, popout::picker::ANIMATION_RUNG))
            .flatten(),
        emoji,
    })
}

/// The images the tab shows: its rows' emoji and an open dialog's.
#[must_use]
pub fn wanted(app: &App, state: &State) -> Vec<Url> {
    let Some(guild_id) = open_guild(app) else {
        return Vec::new();
    };
    let mut urls: Vec<Url> = model(app, guild_id, state)
        .map(|model| {
            model
                .rows
                .iter()
                .filter_map(|row| row_emoji(app, row)?.url)
                .collect()
        })
        .unwrap_or_default();
    urls.extend(popout::dialog_wanted(app, &state.dialogs));
    urls
}

/// The animations the tab plays: its rows' animated emoji and an open dialog's emoji
/// field's (#1575).
#[must_use]
pub fn wanted_animated(app: &App, state: &State) -> Vec<Url> {
    let Some(guild_id) = open_guild(app) else {
        return Vec::new();
    };
    let mut urls: Vec<Url> = model(app, guild_id, state)
        .map(|model| {
            model
                .rows
                .iter()
                .filter_map(|row| row_emoji(app, row)?.animated)
                .collect()
        })
        .unwrap_or_default();
    urls.extend(popout::dialog_wanted_animated(app, &state.dialogs));
    urls
}

/// The page.
pub fn view<'a>(
    app: &'a App,
    model: &SoundboardTabModel,
    state: &'a State,
    media: &'a media::State,
) -> Element<'a, Message> {
    let mut page = Column::new()
        .spacing(GAP)
        .width(Fill)
        .push(search(&state.query));
    if model.can_upload {
        page = page.push(slot_info(model)).push(drop_zone(state.dragging));
    }
    let searching = !state.query.trim().is_empty();
    match model.status {
        Some(SoundsStatus::Loading) | None if model.count == 0 => {
            page = page.push(
                container(invite_list::spinner())
                    .width(Fill)
                    .center_x(Fill)
                    .padding([32.0, 0.0]),
            );
        }
        Some(SoundsStatus::Failed) => {
            page = page.push(invite_list::slate(
                IconName::WarningCircle,
                &flaxative_core::admin::bans::Notice {
                    title: Some(t(FAILED_TO_LOAD)),
                    description: t(FAILED_TO_LOAD_BODY),
                },
                Some((t(TRY_AGAIN), Message::Retry)),
            ));
        }
        Some(SoundsStatus::Loaded) if model.count == 0 => {
            page = page.push(invite_list::slate(
                IconName::MusicNotes,
                &flaxative_core::admin::bans::Notice {
                    title: Some(t(NO_SOUNDS)),
                    description: t(NO_SOUNDS_BODY),
                },
                None,
            ));
        }
        _ if searching && model.rows.is_empty() => {
            page = page.push(invite_list::slate(
                IconName::MagnifyingGlass,
                &flaxative_core::admin::bans::Notice {
                    title: Some(t(NO_SOUNDS_FOUND)),
                    description: t(NO_SOUNDS_FOUND_BODY),
                },
                None,
            ));
        }
        _ => {}
    }
    if !model.rows.is_empty() {
        let list = model.rows.iter().fold(
            Column::new().spacing(LIST_GAP).width(Fill),
            |list, sound| list.push(sound_row(app, sound, media)),
        );
        page = page.push(list);
    }
    page.into()
}

/// The search field with its glass (`Input leftIcon`).
fn search<'a>(query: &str) -> Element<'a, Message> {
    let field = synced(t(SEARCH_SOUNDS), query)
        .on_input(Message::Search)
        .padding(Padding {
            top: 10.0,
            right: 16.0,
            bottom: 10.0,
            left: 16.0 + SEARCH_ICON + 8.0,
        })
        .style(palette::text_input::default);
    stack![
        field,
        container(
            svg(icons::svg(IconName::MagnifyingGlass))
                .width(SEARCH_ICON)
                .height(SEARCH_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_secondary),
                }),
        )
        .padding(Padding {
            left: 12.0,
            ..Padding::ZERO
        })
        .height(Fill)
        .center_y(Fill),
    ]
    .into()
}

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

/// `UploadSlotInfo`: "Sound slots", the counter, "Upload sound" and the limits.
fn slot_info<'a>(model: &SoundboardTabModel) -> Element<'a, Message> {
    let upload = button(
        row![
            svg(icons::svg(IconName::UploadSimpleBold))
                .width(ICON)
                .height(ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_on_brand_primary),
                }),
            text(t(UPLOAD_SOUND))
                .size(14)
                .line_height(Pixels(20.0))
                .font(FONT_SANS_SEMIBOLD),
        ]
        .spacing(8)
        .height(Fill)
        .align_y(Center),
    )
    .height(crate::widgets::button::HEIGHT)
    .padding([0.0, 16.0])
    .on_press(Message::Upload)
    .style(palette::button::primary);
    let header = row![
        column![
            text(t(SOUND_SLOTS))
                .size(SLOTS_TITLE)
                .line_height(Pixels(20.0))
                .font(FONT_SANS_SEMIBOLD)
                .style(palette::text::default),
            text(slots_text(model.count, model.limit))
                .size(SLOTS_SMALL)
                .line_height(Pixels(16.0))
                .style(muted),
        ]
        .spacing(4)
        .width(Fill),
        container(upload).align_y(Center),
    ]
    .align_y(Center);
    container(
        column![
            header,
            text(requirements())
                .size(SLOTS_SMALL)
                .line_height(Pixels(16.0))
                .style(muted),
        ]
        .spacing(SLOTS_GAP),
    )
    .width(Fill)
    .padding(SLOTS_PADDING)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary.into()),
            border: border::rounded(SLOTS_RADIUS)
                .width(1.0)
                .color(colors.background_header_secondary),
            ..container::Style::default()
        }
    })
    .into()
}

/// A dashed, rounded rectangle of `width` × `height` in `currentColor` (iced's borders have
/// no dashes).
fn dashed_svg(width: f32, height: f32) -> String {
    let inset = DROP_BORDER / 2.0;
    let (w, h) = (
        (width - DROP_BORDER).max(0.0),
        (height - DROP_BORDER).max(0.0),
    );
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {width} {height}\">\
         <rect x=\"{inset}\" y=\"{inset}\" width=\"{w}\" height=\"{h}\" rx=\"{SLOTS_RADIUS}\" \
         fill=\"none\" stroke=\"currentColor\" stroke-width=\"{DROP_BORDER}\" \
         stroke-dasharray=\"{DASH} {DASH_GAP}\"/></svg>"
    )
}

/// `label` centred by its own alignment in a left-to-right language, exactly as before; in a
/// right-to-left one by the column around it, since `align_x(Center)` on a one-line
/// right-to-left text draws nothing in iced 0.14 (i18n plan Task 9).
fn centred_text<'a>(label: iced::widget::Text<'a, Theme>) -> Element<'a, Message> {
    match flaxative_i18n::direction() {
        Direction::Ltr => label.align_x(Center).into(),
        Direction::Rtl => label.into(),
    }
}

/// `UploadDropZone`: the dashed box that says a file can be dropped, lit while one is
/// dragged over the window.
fn drop_zone<'a>(dragging: bool) -> Element<'a, Message> {
    let content = column![
        svg(icons::svg(IconName::UploadSimpleBold))
            .width(DROP_ICON)
            .height(DROP_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
        centred_text(
            text(t(DROP_SOUND))
                .size(14)
                .line_height(Pixels(20.0))
                .style(muted)
        ),
    ]
    .spacing(8)
    .align_x(Center);
    let frame = responsive(move |size| {
        let handle = svg::Handle::from_memory(dashed_svg(size.width, DROP_HEIGHT).into_bytes());
        svg(handle)
            .width(Fill)
            .height(DROP_HEIGHT)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(if dragging {
                    theme.colors().text_primary
                } else {
                    theme.colors().background_header_secondary
                }),
            })
            .into()
    })
    .height(DROP_HEIGHT);
    stack![
        container(space().width(Fill).height(DROP_HEIGHT)).style(move |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(
                    if dragging {
                        colors.background_header_secondary
                    } else {
                        colors.background_tertiary
                    }
                    .into(),
                ),
                border: border::rounded(SLOTS_RADIUS),
                ..container::Style::default()
            }
        }),
        frame,
        container(content)
            .width(Fill)
            .height(DROP_HEIGHT)
            .center(Fill)
            .padding(DROP_PADDING),
    ]
    .width(Fill)
    .height(DROP_HEIGHT)
    .into()
}

/// `.iconButton` / `.iconButtonDanger`: a 32 px square with a 16 px icon, the hover's
/// background and colour, a tooltip.
fn icon_button<'a>(
    icon: IconName,
    tip: String,
    danger: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let glyph =
        svg(icons::svg(icon))
            .width(ICON)
            .height(ICON)
            .style(move |theme: &Theme, status| {
                let colors = theme.colors();
                svg::Style {
                    color: Some(match (status, danger) {
                        (svg::Status::Hovered, true) => colors.status_danger,
                        (svg::Status::Hovered, false) => colors.text_primary,
                        _ => colors.text_secondary,
                    }),
                }
            });
    let control = button(container(glyph).center(ICON_BUTTON))
        .width(ICON_BUTTON)
        .height(ICON_BUTTON)
        .padding(0)
        .on_press(on_press)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then(|| {
                    if danger {
                        Color {
                            a: 0.12,
                            ..colors.status_danger
                        }
                    } else {
                        colors.background_modifier_hover
                    }
                    .into()
                }),
                border: border::rounded(theme.tokens().radii.md),
                ..button::Style::default()
            }
        });
    tooltip_for(control, &tip, iced::widget::tooltip::Position::Top).into()
}

/// `SoundRow`: the emoji, the name, the details line and the buttons.
fn sound_row<'a>(
    app: &'a App,
    row_model: &SoundboardTabRow,
    media: &'a media::State,
) -> Element<'a, Message> {
    let sound = &row_model.sound;
    let emoji: Element<'a, Message> = match row_emoji(app, row_model) {
        Some(image) => popout::emoji_view(&image, EMOJI_SIZE, &media.images, media.elapsed),
        None => space().width(EMOJI_SIZE).height(EMOJI_SIZE).into(),
    };
    let emoji = container(emoji)
        .center(EMOJI_BOX)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_hover.into()),
            border: border::rounded(theme.tokens().radii.md),
            ..container::Style::default()
        });
    let info = column![
        text(sound.name.clone())
            .size(NAME_SIZE)
            .line_height(LineHeight::Relative(1.3))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(palette::text::default),
        text(details(
            sound.duration_ms,
            sound.volume,
            row_model.uploader.as_deref()
        ))
        .size(META_SIZE)
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_tertiary),
        }),
    ]
    .width(Fill)
    .clip(true);
    let mut actions = row![icon_button(
        IconName::Play,
        preview_label(&sound.name),
        false,
        Message::Preview(sound.sound_id),
    )]
    .spacing(ACTIONS_GAP)
    .align_y(Center);
    if row_model.can_modify {
        actions = actions
            .push(icon_button(
                IconName::PencilSimpleBold,
                edit_label(&sound.name),
                false,
                Message::Edit(sound.sound_id),
            ))
            .push(icon_button(
                IconName::TrashBold,
                delete_label(&sound.name),
                true,
                Message::Delete(sound.sound_id),
            ));
    }
    container(row![emoji, info, actions].spacing(ROW_GAP).align_y(Center))
        .width(Fill)
        .padding(ROW_PADDING)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary.into()),
                border: border::rounded(theme.tokens().radii.md)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

/// `base` with the tab's dialog over it (centred, on a dim backdrop; a click beside it does
/// nothing, as the original's modals), then its alert. Each layer a stack, open or not
/// (#552).
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let on_dialog = wrap.clone();
    let layered: Element<'a, M> =
        match popout::dialog(app, &state.dialogs, &media.images, media.elapsed) {
            Some(dialog) => stack![crate::widgets::covered::covered(base)]
                .push(mouse_area(
                    container(space().width(Fill).height(Fill)).style(|_: &Theme| {
                        container::Style {
                            background: Some(palette::scrim(0.5).into()),
                            ..container::Style::default()
                        }
                    }),
                ))
                .push(
                    container(dialog.map(move |message| on_dialog(Message::Dialog(message))))
                        .center(Fill),
                )
                .into(),
            None => stack![base].into(),
        };
    match alert(state, app) {
        Some(model) => confirm::over(layered, &model, None, move |_| wrap(Message::DismissAlert)),
        None => crate::widgets::covered::alone(layered),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_are_the_originals() {
        assert_eq!(details(1200, 0.8, None), "1.2s · 80% volume");
        assert_eq!(
            details(3000, 1.0, Some("Ada")),
            "3s · 100% volume · Uploaded by Ada"
        );
        assert_eq!(details(29_960, 0.333, None), "30s · 33% volume");
    }

    #[test]
    fn requirements_name_the_limits() {
        assert_eq!(
            requirements(),
            "Sounds can be up to 30 seconds long and must be 20MB or smaller. MP3, OGG, M4A, and WAV files work. You can trim longer files before uploading."
        );
    }

    #[test]
    fn the_drop_zone_frame_is_dashed() {
        let svg = dashed_svg(400.0, DROP_HEIGHT);
        assert!(svg.contains("stroke-dasharray"));
        assert!(svg.contains("viewBox=\"0 0 400"));
    }
}

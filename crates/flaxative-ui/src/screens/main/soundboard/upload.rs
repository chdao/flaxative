//! The dialog that uploads a sound to the guild of the call: the file, its name, volume
//! and emoji (the fields of `fork:fluxer_app/src/features/expressions/components/modals/GuildSoundboardSoundModal.tsx`).
//!
//! The original picks the file with the browser's file dialog. Here "Browse…" opens the
//! system's open dialog ([`Outcome::Pick`]: the shell runs the injected `files::Dialogs` and
//! answers with [`PickRequest::answer`]); the path can also be typed, or the file dropped onto
//! the window while the dialog is open. The UI does not read files: [`update`] asks for the file
//! ([`Outcome::Read`]), the shell has the injected `files::SoundFileReader` read it and
//! answers with [`FileRequest::answer`]. The file then goes through the [`trimmer`] with
//! [`trimmer::SOUNDBOARD`], as the original opens it before every upload
//! (`GuildSoundboardTab.tsx`), and only its selection is handed to the store
//! (`UserAction::UploadSound`), which checks the name, the size, the format and the room left
//! in the guild before anything is sent. The emoji field is the edit dialog's
//! ([`edit::EmojiField`]): the guild's custom emoji and Unicode ones.

use std::path::PathBuf;

use flaxative_core::voice::{
    MAX_GUILD_SOUNDS, MAX_SOUND_BYTES, SOUND_NAME_MAX_CHARS, SOUND_NAME_MIN_CHARS, SoundBytes,
    UploadError, UploadState,
};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tc, tf};
use fluxer_proto::Snowflake;
use iced::widget::{Space, column, container, row, slider, text};
use iced::{Center, Fill, Pixels, border};

use super::{edit, trimmer};
use crate::Element;
use crate::images::Images;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::palette;
use crate::widgets::text_input::{error_text, field, input};

pub const TITLE: &str = msg!("Upload a sound");
pub const FILE_LABEL: &str = msg!("Sound file");
pub const FILE_PLACEHOLDER: &str = msg!("Path to an MP3, OGG, M4A or WAV file, or drop one here");
pub const BROWSE: &str = msg!("Browse…");
pub const NAME_LABEL: &str = msg!("Sound name");
pub const VOLUME_LABEL: &str = msg!(ctx: "soundboard-sound", "Volume");
pub const CANCEL: &str = msg!("Cancel");
pub const UPLOAD: &str = msg!("Upload");
pub const UPLOADING: &str = msg!("Uploading...");
pub const UPLOADED: &str = msg!("Sound uploaded.");
pub const NO_FILE: &str = msg!("Choose a sound file.");

/// `.modal { width: 27.5rem }`-sized card.
const WIDTH: f32 = 440.0;
const PADDING: f32 = 16.0;
const GAP: f32 = 12.0;
const TITLE_SIZE: f32 = 18.0;
const TEXT_SIZE: f32 = 14.0;

/// What is typed into the dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    /// The guild the sound goes to: that of the call.
    pub guild_id: Snowflake,
    pub path: String,
    pub name: String,
    /// 0 to 100 %.
    pub volume: u8,
    /// The related emoji, and its grid.
    pub emoji: edit::EmojiField,
    /// The trimmer of the file that was read, until its selection is used or it is cancelled.
    pub trimmer: Option<trimmer::State>,
    /// The file is being read.
    pub reading: bool,
    /// The sound was handed to the store: its upload state is this dialog's.
    pub submitted: bool,
    /// Why the file could not be read.
    pub read_error: Option<String>,
    /// Which opening of the dialog this is: a file read for an earlier one is not this one's.
    id: u64,
}

impl Form {
    /// An empty dialog for `guild_id`, at full volume.
    #[must_use]
    pub fn new(guild_id: Snowflake) -> Self {
        Self {
            guild_id,
            path: String::new(),
            name: String::new(),
            volume: 100,
            emoji: edit::EmojiField::default(),
            trimmer: None,
            reading: false,
            submitted: false,
            read_error: None,
            id: 0,
        }
    }

    /// An empty dialog for `guild_id`, the `id`-th opened.
    pub(super) fn opened(guild_id: Snowflake, id: u64) -> Self {
        Self {
            id,
            ..Self::new(guild_id)
        }
    }
}

/// A file the dialog waits for: the shell reads `path` and answers with [`Self::answer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRequest {
    /// The dialog that asked.
    form: u64,
    pub path: PathBuf,
}

impl FileRequest {
    /// The message that hands the read file, or why it could not be read, to the dialog
    /// that asked for it. Any other dialog ignores it.
    #[must_use]
    pub fn answer(&self, result: Result<SoundBytes, String>) -> Message {
        Message::FileRead {
            form: self.form,
            result,
        }
    }
}

/// The system's open dialog the upload dialog waits for: the shell shows it and answers
/// with [`Self::answer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickRequest {
    /// The dialog that asked.
    form: u64,
}

impl PickRequest {
    /// The message that hands the picked file (`None`: the dialog was cancelled) to the
    /// upload dialog that asked for it. Any other dialog ignores it.
    #[must_use]
    pub fn answer(self, path: Option<PathBuf>) -> Message {
        Message::Picked {
            form: self.form,
            path,
        }
    }
}

/// What the user did in the dialog, or what the shell answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Path(String),
    /// A file was dropped onto the window.
    Dropped(PathBuf),
    /// "Browse…": show the system's open dialog.
    Browse,
    /// The open dialog asked for with [`Outcome::Pick`] closed (built by
    /// [`PickRequest::answer`]; `form` is the dialog that asked).
    Picked {
        form: u64,
        path: Option<PathBuf>,
    },
    Name(String),
    Volume(u8),
    Emoji(edit::EmojiMessage),
    /// Something happened in the trimmer of the file that was read.
    Trimmer(trimmer::Message),
    Submit,
    Cancel,
    /// The shell read the file asked for with [`Outcome::Read`], or says why it could not
    /// (built by [`FileRequest::answer`]; `form` is the dialog that asked).
    FileRead {
        form: u64,
        result: Result<SoundBytes, String>,
    },
}

/// What the dialog wants after a message.
#[derive(Debug)]
pub enum Outcome {
    None,
    /// Close the dialog.
    Close,
    /// Read this file and answer with [`FileRequest::answer`].
    Read(FileRequest),
    /// Show the open dialog and answer with [`PickRequest::answer`].
    Pick(PickRequest),
    /// Outline the file for the trimmer and answer with `trimmer::OutlineRequest::answer`.
    Outline(trimmer::OutlineRequest),
    /// Trim the file and answer with `trimmer::TrimRequest::answer`.
    Trim(trimmer::TrimRequest),
    /// Tell the store, in order.
    Actions(Vec<UserAction>),
}

/// Applies `message` to `form`.
pub fn update(form: &mut Form, message: Message) -> Outcome {
    match message {
        Message::Path(path) => {
            form.path = path;
            form.read_error = None;
            form.submitted = false;
        }
        Message::Dropped(path) => use_file(form, &path),
        Message::Browse => {
            if !form.reading {
                return Outcome::Pick(PickRequest { form: form.id });
            }
        }
        Message::Picked {
            form: id,
            path: Some(path),
        } if id == form.id => use_file(form, &path),
        // Cancelled, or picked for an earlier opening of the dialog.
        Message::Picked { .. } => {}
        Message::Name(name) => {
            form.name = name;
            form.submitted = false;
        }
        Message::Volume(volume) => form.volume = volume.min(100),
        Message::Emoji(message) => form.emoji.update(message),
        Message::Trimmer(message) => return trimmer_update(form, message),
        Message::Cancel => return Outcome::Close,
        Message::Submit => {
            let path = form.path.trim();
            if path.is_empty() {
                form.read_error = Some(t(NO_FILE).to_owned());
                return Outcome::None;
            }
            if form.reading {
                return Outcome::None;
            }
            form.reading = true;
            form.read_error = None;
            form.submitted = false;
            return Outcome::Read(FileRequest {
                form: form.id,
                path: PathBuf::from(path),
            });
        }
        // A file asked for by an earlier opening of the dialog, or nothing is waited for.
        Message::FileRead { form: id, .. } if id != form.id || !form.reading => {}
        Message::FileRead {
            result: Err(error), ..
        } => {
            form.reading = false;
            form.read_error = Some(error);
        }
        Message::FileRead {
            result: Ok(bytes), ..
        } => {
            form.reading = false;
            let path = std::path::Path::new(form.path.trim());
            let file_name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (trimmer, request) = trimmer::State::new(
                trimmer::SOUNDBOARD,
                file_name,
                bytes,
                content_type(path).map(str::to_owned),
            );
            form.trimmer = Some(trimmer);
            return Outcome::Outline(request);
        }
    }
    Outcome::None
}

/// The type of a sound file from its extension, for the decoder; `None` lets it look at
/// the bytes.
fn content_type(path: &std::path::Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "mp3" => "audio/mpeg",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "m4a" | "mp4" | "aac" => "audio/mp4",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        _ => return None,
    })
}

/// Applies a trimmer message: its selection, once used, is uploaded.
fn trimmer_update(form: &mut Form, message: trimmer::Message) -> Outcome {
    let Some(trim) = &mut form.trimmer else {
        return Outcome::None;
    };
    let playing = trim.is_playing();
    let stop = playing.then_some(UserAction::StopPreview);
    match trimmer::update(trim, message) {
        trimmer::Outcome::None => Outcome::None,
        trimmer::Outcome::Outline(request) => Outcome::Outline(request),
        trimmer::Outcome::Trim(request) => Outcome::Trim(request),
        trimmer::Outcome::Action(action) => Outcome::Actions(vec![action]),
        trimmer::Outcome::Cancel => {
            form.trimmer = None;
            Outcome::Actions(stop.into_iter().collect())
        }
        trimmer::Outcome::Done(bytes) => {
            form.trimmer = None;
            form.submitted = true;
            Outcome::Actions(
                stop.into_iter()
                    .chain([UserAction::UploadSound {
                        guild_id: form.guild_id,
                        name: form.name.trim().to_owned(),
                        bytes,
                        volume: f64::from(form.volume) / 100.0,
                        emoji: form.emoji.value.clone(),
                    }])
                    .collect(),
            )
        }
    }
}

/// Takes the file at `path`, dropped or picked: its name becomes the sound's name unless one
/// was typed.
fn use_file(form: &mut Form, path: &std::path::Path) {
    if form.name.trim().is_empty()
        && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
    {
        form.name = stem.chars().take(SOUND_NAME_MAX_CHARS).collect();
    }
    form.path = path.to_string_lossy().into_owned();
    form.read_error = None;
    form.submitted = false;
}

/// What the dialog shows besides what is typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadModel {
    /// The emoji field.
    pub emoji: edit::EmojiFieldModel,
    /// Why the last attempt failed.
    pub error: Option<String>,
    /// "Uploading..." or "Sound uploaded.".
    pub status: Option<&'static str>,
    /// The Upload button can be pressed.
    pub can_submit: bool,
}

/// The dialog's state from `form` and the store's upload.
#[must_use]
pub fn model(form: &Form, app: &App) -> UploadModel {
    let upload = &app.voice.soundboard.upload;
    let busy =
        form.reading || form.trimmer.is_some() || matches!(upload, UploadState::Uploading { .. });
    let (error, status) = match (&form.read_error, form.submitted, upload) {
        (Some(error), _, _) => (Some(error.clone()), None),
        (None, true, UploadState::Failed(error)) => (Some(upload_error(error)), None),
        (None, true, UploadState::Uploading { .. }) => (None, Some(t(UPLOADING))),
        (None, true, UploadState::Idle) => (None, Some(t(UPLOADED))),
        (None, false, _) => (None, None),
    };
    UploadModel {
        emoji: edit::field_model(app, &form.emoji, form.guild_id),
        error,
        status,
        can_submit: !busy,
    }
}

/// The original's words for why a sound was not uploaded.
#[must_use]
pub fn upload_error(error: &UploadError) -> String {
    match error {
        UploadError::NameLength => tf!(
            msg!("Sound name must be between {min} and {max} characters."),
            min = SOUND_NAME_MIN_CHARS,
            max = SOUND_NAME_MAX_CHARS
        ),
        UploadError::TooLarge => tf!(
            msg!("Sound file must be {size} MB or smaller."),
            size = MAX_SOUND_BYTES / (1024 * 1024)
        ),
        UploadError::UnsupportedFormat => {
            t(msg!("Sound must be an MP3, OGG, M4A or WAV file.")).to_owned()
        }
        UploadError::TooManySounds => tf!(
            msg!("This community already has {count, plural, one {# sound} other {# sounds}}."),
            count = MAX_GUILD_SOUNDS
        ),
        UploadError::Rejected(reason) => reason.clone(),
    }
}

/// The dialog card; `elapsed` is the window's animation clock.
pub fn view<'a>(
    form: &Form,
    model: &UploadModel,
    images: &Images,
    elapsed: std::time::Duration,
) -> Element<'a, Message> {
    let file = row![
        container(field(
            t(FILE_LABEL),
            input(t(FILE_PLACEHOLDER), &form.path).on_input(Message::Path),
            None,
        ))
        .width(Fill),
        crate::widgets::button::secondary(t(BROWSE))
            .on_press_maybe((!form.reading).then_some(Message::Browse)),
    ]
    .spacing(8)
    .align_y(iced::Bottom);
    let name = field(
        t(NAME_LABEL),
        input("", &form.name).on_input(Message::Name),
        None,
    );
    let volume = column![
        row![
            text(tc("soundboard-sound", VOLUME_LABEL))
                .size(TEXT_SIZE)
                .width(Fill),
            text(format!("{} %", form.volume))
                .size(TEXT_SIZE)
                .style(palette::text::muted),
        ],
        slider(0..=100u8, form.volume, Message::Volume),
    ]
    .spacing(6);
    let emoji = edit::field_view(&model.emoji, images, elapsed, true, Message::Emoji);
    let status: Option<Element<'a, Message>> = match (&model.error, model.status) {
        (Some(error), _) => Some(error_text(error.clone())),
        (None, Some(status)) => Some(
            text(status)
                .size(TEXT_SIZE)
                .style(palette::text::muted)
                .into(),
        ),
        (None, None) => None,
    };
    let buttons = row![
        Space::new().width(Fill),
        crate::widgets::button::secondary(t(CANCEL)).on_press(Message::Cancel),
        crate::widgets::button::primary(t(UPLOAD))
            .on_press_maybe(model.can_submit.then_some(Message::Submit)),
    ]
    .spacing(8)
    .align_y(Center);

    container(
        column![
            text(t(TITLE))
                .size(TITLE_SIZE)
                .line_height(Pixels(24.0))
                .font(FONT_SANS_SEMIBOLD),
            file,
            name,
            volume,
            emoji,
        ]
        .push(status)
        .push(buttons)
        .spacing(GAP),
    )
    .width(WIDTH)
    .padding(PADDING)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_tertiary.into()),
            text_color: Some(colors.text_primary),
            border: border::rounded(8.0)
                .width(1.0)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    })
    .into()
}

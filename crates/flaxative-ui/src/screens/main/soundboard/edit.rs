//! The dialog that edits a sound (`fork:fluxer_app/src/features/expressions/components/modals/GuildSoundboardSoundModal.tsx`,
//! mode `edit`): its name, related emoji and volume, with "Preview" at the slider's volume.
//!
//! ```text
//! +----------------------------------------------+
//! | Edit sound                                   |
//! | Sound name                                   |
//! | [ airhorn                                  ] |
//! | Related emoji                                |
//! | (📯) [Choose emoji] [Remove emoji]           |
//! | Volume                          [> Preview]  |
//! | ----------------o----------------     40 %   |
//! |                            [Cancel] [Save]   |
//! +----------------------------------------------+
//! ```
//!
//! "Choose emoji" opens a grid under the field ([`EmojiField`]): the guild's custom emoji and
//! the Unicode ones, from the store's `emoji_picker`; typing searches them, and an emoji typed
//! as it is is offered first. The upload dialog uses the same field.
//!
//! Saving sends `UserAction::EditSound` (the store sends only what changed) and keeps the
//! dialog open until the store's sound says what was saved ([`Form::sync`]); a refusal shows
//! the original's error. Nothing changed: the dialog closes without a word to the store.

use std::time::Duration;

use flaxative_core::selectors::{PickerFilter, emoji_picker};
use flaxative_core::voice::{EditState, SOUND_NAME_MAX_CHARS, SOUND_NAME_MIN_CHARS, SoundEmoji};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tc, tf};
use fluxer_proto::{Snowflake, SoundboardSound};
use iced::widget::{Column, Row, Space, button, column, container, row, scrollable, slider, text};
use iced::{Center, Fill, Pixels, border};
use url::Url;

use super::{EmojiImage, endpoints};
use crate::Element;
use crate::images::Images;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::palette;
use crate::widgets::emoji::EmojiRef;
use crate::widgets::text_input::{error_text, field, input};

pub const TITLE: &str = msg!("Edit sound");
pub const NAME_LABEL: &str = msg!("Sound name");
pub const NAME_PLACEHOLDER: &str = msg!("Air horn");
pub const NAME_REQUIRED: &str = msg!("Name is required");
pub const EMOJI_LABEL: &str = msg!("Related emoji");
pub const CHOOSE_EMOJI: &str = msg!("Choose emoji");
pub const REMOVE_EMOJI: &str = msg!("Remove emoji");
pub const SEARCH_EMOJI: &str = msg!("Search emoji");
pub const VOLUME_LABEL: &str = msg!(ctx: "soundboard-sound", "Volume");
pub const PREVIEW: &str = msg!("Preview");
pub const CANCEL: &str = msg!("Cancel");
pub const SAVE: &str = msg!("Save");
pub const COULD_NOT_SAVE: &str = msg!("Couldn't save this sound");
pub const COULD_NOT_SAVE_BODY: &str =
    msg!("Something went wrong while saving this sound. Try again in a moment.");

/// The emoji drawn in a field (`<SoundboardEmoji size={24}>`) and in the grid.
pub const CHOICE_SIZE: f32 = 24.0;
/// How many emoji the grid shows at most.
pub const MAX_CHOICES: usize = 80;
/// Emoji per row of the grid.
const GRID_COLUMNS: usize = 10;
const CELL: f32 = 36.0;
const GRID_HEIGHT: f32 = 4.0 * CELL + 3.0 * 2.0;
/// `.modal { width: 27.5rem }`-sized card.
const WIDTH: f32 = 440.0;
const PADDING: f32 = 16.0;
const GAP: f32 = 12.0;
const TITLE_SIZE: f32 = 18.0;
const TEXT_SIZE: f32 = 14.0;
/// Volumes closer than this are the same (the server keeps a few digits).
const VOLUME_EPSILON: f64 = 0.005;

/// The original's error for a name, if it has one: required, then
/// [`SOUND_NAME_MIN_CHARS`] to [`SOUND_NAME_MAX_CHARS`] characters (trimmed, as sent).
#[must_use]
pub fn name_error(name: &str) -> Option<String> {
    let length = name.trim().chars().count();
    if length == 0 {
        Some(t(NAME_REQUIRED).to_owned())
    } else if length < SOUND_NAME_MIN_CHARS {
        Some(tf!(
            msg!("Name must be at least {min} characters"),
            min = SOUND_NAME_MIN_CHARS
        ))
    } else if length > SOUND_NAME_MAX_CHARS {
        Some(tf!(
            msg!("Name must be {max} characters or fewer"),
            max = SOUND_NAME_MAX_CHARS
        ))
    } else {
        None
    }
}

/// The emoji field of the edit and upload dialogs: the chosen emoji and the grid.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmojiField {
    pub value: Option<SoundEmoji>,
    /// The grid is shown.
    pub open: bool,
    /// What is typed into the grid's search.
    pub query: String,
}

/// What the user did in an emoji field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmojiMessage {
    /// "Choose emoji": show or hide the grid.
    Toggle,
    Query(String),
    /// An emoji of the grid: it is the field's now, and the grid closes.
    Pick(SoundEmoji),
    /// "Remove emoji".
    Remove,
}

impl EmojiField {
    #[must_use]
    pub fn new(value: Option<SoundEmoji>) -> Self {
        Self {
            value,
            open: false,
            query: String::new(),
        }
    }

    pub fn update(&mut self, message: EmojiMessage) {
        match message {
            EmojiMessage::Toggle => self.open = !self.open,
            EmojiMessage::Query(query) => self.query = query,
            EmojiMessage::Pick(emoji) => {
                self.value = Some(emoji);
                self.open = false;
                self.query.clear();
            }
            EmojiMessage::Remove => self.value = None,
        }
    }
}

/// An emoji the grid offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiChoice {
    /// What the sound is given when it is picked.
    pub emoji: SoundEmoji,
    /// How it is drawn.
    pub display: EmojiRef,
    /// Its image at [`CHOICE_SIZE`].
    pub url: Option<Url>,
    /// The animation that plays in the grid (#1575): an animated custom emoji's, at the
    /// emoji picker's rung, while "Play animated emojis" is on (`EmojiPicker.tsx`'s
    /// `useShouldAnimate({kind: 'emoji'})`).
    pub animated: Option<Url>,
    /// Its first name, for the tooltip.
    pub name: String,
}

/// How `emoji` is drawn: a custom emoji with the name and animation of the guild emoji it is
/// (when this client knows it).
#[must_use]
pub fn display(app: &App, emoji: &SoundEmoji) -> EmojiRef {
    match emoji {
        SoundEmoji::Unicode(surrogates) => EmojiRef::Unicode(surrogates.clone()),
        SoundEmoji::Custom(id) => {
            let known = app
                .chat
                .expressions
                .guild_emojis
                .values()
                .flatten()
                .find(|emoji| emoji.id == *id);
            EmojiRef::Custom {
                id: *id,
                name: known.map(|emoji| emoji.name.clone()).unwrap_or_default(),
                animated: known.is_some_and(|emoji| emoji.animated),
            }
        }
    }
}

/// The image of `emoji` drawn at `size`, when the instance's endpoints are known.
pub(crate) fn emoji_url(app: &App, emoji: &EmojiRef, size: f32) -> Option<Url> {
    crate::widgets::emoji::url(emoji, endpoints(app)?, size, false)
}

/// The emoji a sound of `guild_id` can be given, as the grid shows them for `query`: with
/// nothing typed, the guild's custom emoji (newest first) then the Unicode ones by category;
/// otherwise an emoji typed as it is, then the store's search results (Unicode, or custom
/// emoji of the guild). At most [`MAX_CHOICES`].
#[must_use]
pub fn choices(app: &App, guild_id: Snowflake, query: &str) -> Vec<EmojiChoice> {
    // Any channel of the guild: its own emoji are usable there.
    let channel_id = app
        .channels
        .by_id
        .values()
        .find(|channel| channel.guild_id == Some(guild_id))
        .map(|channel| channel.id);
    let picker = emoji_picker(app, query, &PickerFilter { channel_id });
    let own = app.chat.expressions.guild_emojis.get(&guild_id);
    let mut out: Vec<EmojiChoice> = Vec::new();
    let typed = query.trim();
    let animates = crate::screens::main::media::animate_emoji(app);
    if let Some(emoji) = flaxative_emoji::dataset().by_surrogate(typed) {
        let display = EmojiRef::Unicode(typed.to_owned());
        out.push(EmojiChoice {
            emoji: SoundEmoji::Unicode(typed.to_owned()),
            url: emoji_url(app, &display, CHOICE_SIZE),
            animated: None,
            display,
            name: emoji.name().to_owned(),
        });
    }
    let sections = picker.sections.iter().filter(|section| {
        use flaxative_core::selectors::SectionIcon;
        match section.icon {
            SectionIcon::Search | SectionIcon::Category(_) => true,
            SectionIcon::Guild(guild) => guild == guild_id,
            SectionIcon::Favorites | SectionIcon::FrequentlyUsed => false,
        }
    });
    for cell in sections.flat_map(|section| &section.items) {
        if out.len() >= MAX_CHOICES {
            break;
        }
        let display = crate::widgets::message_content::reactions::to_widget_emoji(&cell.emoji);
        let emoji = match &display {
            EmojiRef::Unicode(surrogates) => SoundEmoji::Unicode(surrogates.clone()),
            EmojiRef::Custom { id, .. } => {
                if !own.is_some_and(|emojis| emojis.iter().any(|emoji| emoji.id == *id)) {
                    continue;
                }
                SoundEmoji::Custom(*id)
            }
        };
        if out.iter().any(|choice| choice.emoji == emoji) {
            continue;
        }
        out.push(EmojiChoice {
            emoji,
            url: emoji_url(app, &display, CHOICE_SIZE),
            animated: animates
                .then(|| super::animation_url(&display, app, super::picker::ANIMATION_RUNG))
                .flatten(),
            display,
            name: cell.names.first().cloned().unwrap_or_default(),
        });
    }
    out.truncate(MAX_CHOICES);
    out
}

/// The images an emoji field shows: its emoji and, while open, the grid's.
pub(super) fn field_wanted(app: &App, field: &EmojiField, guild_id: Snowflake) -> Vec<Url> {
    let mut urls: Vec<Url> = field
        .value
        .iter()
        .filter_map(|emoji| emoji_url(app, &display(app, emoji), CHOICE_SIZE))
        .collect();
    if field.open {
        urls.extend(
            choices(app, guild_id, &field.query)
                .into_iter()
                .filter_map(|choice| choice.url),
        );
    }
    urls
}

/// The animations an emoji field plays (#1575): its emoji's and, while open, the grid's.
pub(crate) fn field_wanted_animated(
    app: &App,
    field: &EmojiField,
    guild_id: Snowflake,
) -> Vec<Url> {
    let model = field_model(app, field, guild_id);
    model
        .value
        .into_iter()
        .filter_map(|image| image.animated)
        .chain(
            model
                .choices
                .into_iter()
                .flatten()
                .filter_map(|choice| choice.animated),
        )
        .collect()
}

/// The emoji field as drawn: its emoji, "Choose emoji", "Remove emoji" when it has one, and
/// the grid while it is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiFieldModel {
    pub value: Option<EmojiImage>,
    pub open: bool,
    pub query: String,
    /// The grid, while open.
    pub choices: Option<Vec<EmojiChoice>>,
}

/// The field for `field` of a sound of `guild_id`.
#[must_use]
pub fn field_model(app: &App, field: &EmojiField, guild_id: Snowflake) -> EmojiFieldModel {
    EmojiFieldModel {
        value: field.value.as_ref().map(|emoji| {
            let display = display(app, emoji);
            EmojiImage {
                url: emoji_url(app, &display, CHOICE_SIZE),
                animated: crate::screens::main::media::animate_emoji(app)
                    .then(|| super::animation_url(&display, app, super::picker::ANIMATION_RUNG))
                    .flatten(),
                emoji: display,
            }
        }),
        open: field.open,
        query: field.query.clone(),
        choices: field.open.then(|| choices(app, guild_id, &field.query)),
    }
}

/// The emoji field, its messages wrapped by `wrap`; `elapsed` is the window's animation
/// clock, for the animated emoji.
pub fn field_view<'a, M: Clone + 'a>(
    model: &EmojiFieldModel,
    images: &Images,
    elapsed: Duration,
    enabled: bool,
    wrap: impl Fn(EmojiMessage) -> M + Copy + 'a,
) -> Element<'a, M> {
    let small = |label: &str, message: Option<M>| {
        crate::widgets::button::secondary(label)
            .width(iced::Shrink)
            .height(32)
            .padding([6, 12])
            .on_press_maybe(message.filter(|_| enabled))
    };
    let mut line = Row::new().spacing(8).align_y(Center);
    line = line.push(
        container(match &model.value {
            Some(image) => super::emoji_view(image, CHOICE_SIZE, images, elapsed),
            None => Space::new().width(CHOICE_SIZE).height(CHOICE_SIZE).into(),
        })
        .width(CHOICE_SIZE + 8.0)
        .height(CHOICE_SIZE + 8.0)
        .center(CHOICE_SIZE + 8.0)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            border: border::rounded(theme.tokens().radii.md),
            ..container::Style::default()
        }),
    );
    line = line.push(small(t(CHOOSE_EMOJI), Some(wrap(EmojiMessage::Toggle))));
    if model.value.is_some() {
        line = line.push(small(t(REMOVE_EMOJI), Some(wrap(EmojiMessage::Remove))));
    }
    let mut body = Column::new().spacing(6).push(
        text(t(EMOJI_LABEL))
            .size(TEXT_SIZE)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_MEDIUM),
    );
    body = body.push(line);
    if let Some(choices) = &model.choices {
        let mut grid = Column::new().spacing(2);
        for chunk in choices.chunks(GRID_COLUMNS) {
            let mut cells = Row::new().spacing(2);
            for choice in chunk {
                cells = cells.push(crate::widgets::tooltip::tooltip_for(
                    button(
                        container(super::emoji_view(
                            &EmojiImage {
                                emoji: choice.display.clone(),
                                url: choice.url.clone(),
                                animated: choice.animated.clone(),
                            },
                            CHOICE_SIZE,
                            images,
                            elapsed,
                        ))
                        .center(Fill),
                    )
                    .width(CELL)
                    .height(CELL)
                    .padding(0)
                    .on_press(wrap(EmojiMessage::Pick(choice.emoji.clone())))
                    .style(palette::button::ghost),
                    &format!(":{}:", choice.name),
                    iced::widget::tooltip::Position::Top,
                ));
            }
            grid = grid.push(cells);
        }
        body = body.push(
            container(
                column![
                    input(t(SEARCH_EMOJI), &model.query)
                        .on_input(move |query| wrap(EmojiMessage::Query(query)))
                        .padding([6, 10]),
                    scrollable(grid).height(GRID_HEIGHT),
                ]
                .spacing(6),
            )
            .padding(6)
            .style(|theme: &Theme| {
                let colors = theme.colors();
                container::Style {
                    background: Some(colors.background_secondary.into()),
                    border: border::rounded(theme.tokens().radii.md)
                        .width(1.0)
                        .color(colors.background_modifier_accent),
                    ..container::Style::default()
                }
            }),
        );
    }
    body.into()
}

/// What is typed into the edit dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub guild_id: Snowflake,
    pub sound_id: Snowflake,
    pub name: String,
    /// 0 to 100 %.
    pub volume: u8,
    pub emoji: EmojiField,
    /// The name's error, shown since the last attempt to save.
    name_error: Option<String>,
    /// The changes were handed to the store.
    sent: bool,
    /// The store's edit had failed for this sound before the changes were sent: that
    /// failure is not this attempt's.
    stale: bool,
}

/// The emoji a stored sound has.
fn stored_emoji(sound: &SoundboardSound) -> Option<SoundEmoji> {
    match (sound.emoji_id, &sound.emoji_name) {
        (Some(id), _) => Some(SoundEmoji::Custom(id)),
        (None, Some(name)) if !name.is_empty() => Some(SoundEmoji::Unicode(name.clone())),
        (None, _) => None,
    }
}

impl Form {
    /// The dialog for a sound of `guild_id`, filled with what the store has, or `None` when
    /// the store does not have it.
    #[must_use]
    pub fn open(app: &App, guild_id: Snowflake, sound_id: Snowflake) -> Option<Self> {
        let sound = app.voice.soundboard.sound(Some(guild_id), sound_id)?;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let volume = (sound.volume.clamp(0.0, 1.0) * 100.0).round() as u8;
        Some(Self {
            guild_id,
            sound_id,
            name: sound.name.clone(),
            volume,
            emoji: EmojiField::new(stored_emoji(sound)),
            name_error: None,
            sent: false,
            stale: false,
        })
    }

    fn volume(&self) -> f64 {
        f64::from(self.volume) / 100.0
    }

    /// Whether the store's sound is what this dialog says.
    fn matches(&self, sound: &SoundboardSound) -> bool {
        sound.name == self.name.trim()
            && (sound.volume - self.volume()).abs() <= VOLUME_EPSILON
            && stored_emoji(sound) == self.emoji.value
    }

    fn failed_here(&self, app: &App) -> bool {
        matches!(&app.voice.soundboard.edit, EditState::Failed { sound_id, .. } if *sound_id == self.sound_id)
    }

    /// Follows the store after a save: `true` once its sound is what was saved (close the
    /// dialog).
    pub fn sync(&mut self, app: &App) -> bool {
        if !self.sent {
            return false;
        }
        if self.stale && !self.failed_here(app) {
            self.stale = false;
        }
        let saving = matches!(&app.voice.soundboard.edit, EditState::Saving { sound_id } if *sound_id == self.sound_id);
        !saving
            && app
                .voice
                .soundboard
                .sound(Some(self.guild_id), self.sound_id)
                .is_some_and(|sound| self.matches(sound))
    }
}

/// What the user did in the edit dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Name(String),
    Volume(u8),
    Emoji(EmojiMessage),
    /// Play the sound for oneself at the slider's volume.
    Preview,
    Save,
    Cancel,
}

/// What the dialog wants after a message.
#[derive(Debug)]
pub enum Outcome {
    None,
    Close,
    Action(UserAction),
}

/// Applies `message` to `form`.
pub fn update(form: &mut Form, message: Message, app: &App) -> Outcome {
    match message {
        Message::Name(name) => {
            form.name = name;
            form.name_error = None;
        }
        Message::Volume(volume) => form.volume = volume.min(100),
        Message::Emoji(message) => form.emoji.update(message),
        Message::Preview => {
            return Outcome::Action(UserAction::PreviewSound {
                guild_id: Some(form.guild_id),
                sound_id: form.sound_id,
                volume: Some(form.volume()),
            });
        }
        Message::Cancel => return Outcome::Close,
        Message::Save => {
            if let Some(error) = name_error(&form.name) {
                form.name_error = Some(error);
                return Outcome::None;
            }
            let Some(sound) = app
                .voice
                .soundboard
                .sound(Some(form.guild_id), form.sound_id)
            else {
                return Outcome::Close;
            };
            if form.matches(sound) {
                return Outcome::Close;
            }
            form.stale = form.failed_here(app);
            form.sent = true;
            return Outcome::Action(UserAction::EditSound {
                guild_id: form.guild_id,
                sound_id: form.sound_id,
                name: form.name.trim().to_owned(),
                volume: form.volume(),
                emoji: form.emoji.value.clone(),
            });
        }
    }
    Outcome::None
}

/// What the dialog shows besides what is typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditModel {
    pub name_error: Option<String>,
    /// The changes are on their way.
    pub saving: bool,
    /// The store could not save them: the original's title and sentence.
    pub failure: Option<(&'static str, &'static str)>,
    /// Save can be pressed (`!form.watch('name')?.trim() || isSubmitting`).
    pub can_save: bool,
    pub emoji: EmojiFieldModel,
    /// The grid, while open (also in `emoji`).
    pub choices: Option<Vec<EmojiChoice>>,
}

/// The dialog's state from `form` and the store.
#[must_use]
pub fn model(form: &Form, app: &App) -> EditModel {
    let failure = (form.sent && !form.stale)
        .then(|| match &app.voice.soundboard.edit {
            EditState::Failed { sound_id, .. } if *sound_id == form.sound_id => {
                Some((t(COULD_NOT_SAVE), t(COULD_NOT_SAVE_BODY)))
            }
            _ => None,
        })
        .flatten();
    let saving = form.sent && failure.is_none() && !form.stale;
    let emoji = field_model(app, &form.emoji, form.guild_id);
    EditModel {
        name_error: form.name_error.clone(),
        saving,
        failure,
        can_save: !form.name.trim().is_empty() && !saving,
        choices: emoji.choices.clone(),
        emoji,
    }
}

/// The images the dialog shows.
pub(super) fn wanted(app: &App, form: &Form) -> Vec<Url> {
    field_wanted(app, &form.emoji, form.guild_id)
}

/// The animations the dialog plays (#1575).
pub(super) fn wanted_animated(app: &App, form: &Form) -> Vec<Url> {
    field_wanted_animated(app, &form.emoji, form.guild_id)
}

/// The dialog card.
/// `elapsed` is the window's animation clock.
pub fn view<'a>(
    form: &Form,
    model: &EditModel,
    images: &Images,
    elapsed: Duration,
) -> Element<'a, Message> {
    let enabled = !model.saving;
    let name = field(
        t(NAME_LABEL),
        input(t(NAME_PLACEHOLDER), &form.name).on_input_maybe(enabled.then_some(Message::Name)),
        model.name_error.clone(),
    );
    let emoji = field_view(&model.emoji, images, elapsed, enabled, Message::Emoji);
    let volume = column![
        row![
            text(tc("soundboard-sound", VOLUME_LABEL))
                .size(TEXT_SIZE)
                .font(FONT_SANS_MEDIUM)
                .width(Fill),
            crate::widgets::button::secondary(t(PREVIEW))
                .width(iced::Shrink)
                .height(32)
                .padding([6, 12])
                .on_press(Message::Preview),
        ]
        .align_y(Center),
        row![
            slider(0..=100u8, form.volume, Message::Volume).width(Fill),
            text(format!("{}%", form.volume))
                .size(TEXT_SIZE)
                .width(48)
                .align_x(iced::Right)
                .style(palette::text::muted),
        ]
        .spacing(8)
        .align_y(Center),
    ]
    .spacing(6);
    let mut body = Column::new()
        .spacing(GAP)
        .push(
            text(t(TITLE))
                .size(TITLE_SIZE)
                .line_height(Pixels(24.0))
                .font(FONT_SANS_SEMIBOLD),
        )
        .push(name)
        .push(emoji)
        .push(volume);
    if let Some((title, sentence)) = model.failure {
        body = body.push(
            column![
                text(title).size(TEXT_SIZE).font(FONT_SANS_SEMIBOLD),
                error_text(sentence.to_owned()),
            ]
            .spacing(2),
        );
    }
    body = body.push(
        row![
            Space::new().width(Fill),
            crate::widgets::button::secondary(t(CANCEL)).on_press(Message::Cancel),
            crate::widgets::button::primary(t(SAVE))
                .on_press_maybe(model.can_save.then_some(Message::Save)),
        ]
        .spacing(8)
        .align_y(Center),
    );
    super::card(body.into(), WIDTH, PADDING)
}

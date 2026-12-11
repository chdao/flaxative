//! "Add to saved media" (`fork:fluxer_app/src/features/expressions/components/modals/AddFavoriteMemeModal.tsx`,
//! `meme_form/MemeFormFields.tsx`, `TagListField.tsx`; Daily use 37a, #376): the star of an
//! attachment that is not saved yet opens it, filled in from the item
//! (`flaxative_core::chat::attachment_actions::saved_media_draft`): its name ("Name", required,
//! at most 100 characters, placeholder "My awesome media"), "Alt text" (at most 500,
//! "Describe the media") and "Tags ({n}/10)" (each at most 30 characters, no repeats, "Add a
//! tag" and "Add", × removes one). "Save" (off while the name is blank) sends
//! `UserAction::FavoriteAttachment`; "Cancel", the X, Escape and the backdrop close it. The
//! star of a saved item removes it at once ([`favorite`]).
//!
//! The form is view state, in `Local::saved_media`.

use flaxative_core::chat::attachment_actions::{is_favorited, saved_media_draft};
use flaxative_core::{App, MediaItem, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use iced::widget::text::LineHeight;
use iced::widget::text_editor::{self, Content};
use iced::widget::{Row, column, container, row, text, text_editor as editor};
use iced::{Center, Fill, Pixels, border};

use crate::Element;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::{Theme, palette};
use crate::widgets::{button, modal, text_input};

/// `ADD_TO_SAVED_MEDIA_DESCRIPTOR`.
pub const TITLE: &str = flaxative_core::chat::attachment_actions::ADD_TO_SAVED_MEDIA;
/// `NAME_DESCRIPTOR`, `MY_AWESOME_MEDIA_DESCRIPTOR`.
pub const NAME: &str = msg!("Name");
pub const NAME_PLACEHOLDER: &str = msg!("My awesome media");
/// `NAME_IS_REQUIRED_DESCRIPTOR`, `NAME_MUST_BE_100_CHARACTERS_OR_LESS_DESCRIPTOR`.
pub const NAME_REQUIRED: &str = msg!("Name is required");
pub const NAME_TOO_LONG: &str = msg!("Name must be 100 characters or fewer");
/// `ALT_TEXT_DESCRIPTOR`, `DESCRIBE_THE_MEDIA_DESCRIPTOR`.
pub const ALT_TEXT: &str = msg!("Alt text");
pub const ALT_TEXT_PLACEHOLDER: &str = msg!("Describe the media");
/// `ALT_TEXT_MUST_BE_500_CHARACTERS_OR_LESS_DESCRIPTOR`.
pub const ALT_TEXT_TOO_LONG: &str = msg!("Alt text must be 500 characters or fewer");
/// `ADD_A_TAG_DESCRIPTOR`, `ADD_TAG_BUTTON_DESCRIPTOR`.
pub const ADD_A_TAG: &str = msg!("Add a tag");
pub const ADD: &str = msg!("Add");
pub const CANCEL: &str = msg!("Cancel");
pub const SAVE: &str = msg!("Save");
/// `maxLength={100}`, `maxLength={500}`, the tag input's `maxLength={30}`.
pub const MAX_NAME: usize = 100;
pub const MAX_ALT_TEXT: usize = 500;
pub const MAX_TAG: usize = 30;
/// `MAX_FAVORITE_MEME_TAGS` (`packages/constants/src/LimitConstants.ts:72`).
pub const MAX_TAGS: usize = 10;
/// `minRows={3}`, `maxRows={6}` of 20 px lines, with the input's padding.
const ALT_MIN_HEIGHT: f32 = 3.0 * 20.0 + 20.0;
const ALT_MAX_HEIGHT: f32 = 6.0 * 20.0 + 20.0;
const GAP: f32 = 16.0;

/// "Tags ({tagCount}/{tagLimit})" (`TAGS_COUNT_DESCRIPTOR`).
#[must_use]
pub fn tags_label(count: usize) -> String {
    tf!(
        msg!("Tags ({tagCount}/{tagLimit})"),
        tagCount = count,
        tagLimit = MAX_TAGS
    )
}

/// The open form.
#[derive(Debug)]
pub struct State {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub media: MediaItem,
    pub name: String,
    pub alt_text: Content,
    pub tags: Vec<String>,
    /// What is typed into "Add a tag".
    pub tag_input: String,
    /// "Save" was pressed with a blank name: the error shows.
    pub tried: bool,
}

impl Clone for State {
    fn clone(&self) -> Self {
        Self {
            channel_id: self.channel_id,
            message_id: self.message_id,
            media: self.media,
            name: self.name.clone(),
            alt_text: Content::with_text(&self.alt_text.text()),
            tags: self.tags.clone(),
            tag_input: self.tag_input.clone(),
            tried: self.tried,
        }
    }
}

impl State {
    /// The form for `media` of a message, filled in as the original does; `None` when the
    /// message or the item is not known.
    #[must_use]
    pub fn open(
        app: &App,
        channel_id: Snowflake,
        message_id: Snowflake,
        media: MediaItem,
    ) -> Option<Self> {
        let draft = saved_media_draft(app, channel_id, message_id, media)?;
        Some(Self {
            channel_id,
            message_id,
            media,
            name: draft.name.chars().take(MAX_NAME).collect(),
            alt_text: Content::with_text(&draft.alt_text),
            tags: Vec::new(),
            tag_input: String::new(),
            tried: false,
        })
    }

    /// The alt text as typed.
    #[must_use]
    pub fn alt_text(&self) -> String {
        self.alt_text.text().replace("\r\n", "\n")
    }

    /// The tag typed can be added: not blank, at most 30 characters, fewer than 10 tags, not
    /// there already (`handleAddTag`).
    #[must_use]
    pub fn can_add_tag(&self) -> bool {
        let tag = self.tag_input.trim();
        !tag.is_empty()
            && tag.chars().count() <= MAX_TAG
            && self.tags.len() < MAX_TAGS
            && !self.tags.iter().any(|existing| existing == tag)
    }

    /// The name's error: blank after a try, or too long.
    #[must_use]
    pub fn name_error(&self) -> Option<&'static str> {
        if self.name.chars().count() > MAX_NAME {
            Some(NAME_TOO_LONG)
        } else if self.tried && self.name.trim().is_empty() {
            Some(NAME_REQUIRED)
        } else {
            None
        }
    }

    /// The alt text's error.
    #[must_use]
    pub fn alt_text_error(&self) -> Option<&'static str> {
        (self.alt_text().chars().count() > MAX_ALT_TEXT).then_some(ALT_TEXT_TOO_LONG)
    }

    /// "Save" is on: a name (`disabled={!form.watch('name')?.trim()}`) and no error.
    #[must_use]
    pub fn can_save(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.chars().count() <= MAX_NAME
            && self.alt_text_error().is_none()
    }
}

/// What the star of an item does.
#[derive(Debug)]
pub enum Favorite {
    /// It is saved: remove it (`DELETE /users/@me/memes/{id}`).
    Remove(UserAction),
    /// Open "Add to saved media".
    Open(State),
}

/// What the star of `media` of a message does; `None` when the store does not have it.
#[must_use]
pub fn favorite(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    media: MediaItem,
) -> Option<Favorite> {
    if is_favorited(app, channel_id, message_id, media) {
        return Some(Favorite::Remove(UserAction::FavoriteAttachment {
            channel_id,
            message_id,
            media,
            name: String::new(),
            alt_text: None,
            tags: Vec::new(),
        }));
    }
    State::open(app, channel_id, message_id, media).map(Favorite::Open)
}

/// What the user did in the form.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Name(String),
    AltText(text_editor::Action),
    TagInput(String),
    /// "Add" or Enter in "Add a tag".
    AddTag,
    RemoveTag(String),
    Save,
    /// "Cancel", the X, a click beside the modal, Escape.
    Cancel,
}

/// Applies `message` to the open form; closes it on "Save" and "Cancel". Says what the
/// store has to hear.
pub fn update(state: &mut Option<State>, message: Message) -> Vec<UserAction> {
    let Some(open) = state else {
        return Vec::new();
    };
    match message {
        Message::Name(name) => open.name = name.chars().take(MAX_NAME).collect(),
        Message::AltText(action) => {
            open.alt_text.perform(action);
            let typed = open.alt_text();
            if typed.chars().count() > MAX_ALT_TEXT {
                let kept: String = typed.chars().take(MAX_ALT_TEXT).collect();
                open.alt_text = Content::with_text(&kept);
                open.alt_text
                    .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
            }
        }
        Message::TagInput(tag) => open.tag_input = tag.chars().take(MAX_TAG).collect(),
        Message::AddTag => {
            if open.can_add_tag() {
                open.tags.push(open.tag_input.trim().to_owned());
                open.tag_input.clear();
            }
        }
        Message::RemoveTag(tag) => open.tags.retain(|existing| *existing != tag),
        Message::Cancel => *state = None,
        Message::Save => {
            if !open.can_save() {
                open.tried = true;
                return Vec::new();
            }
            let alt_text = open.alt_text();
            let alt_text = alt_text.trim();
            let action = UserAction::FavoriteAttachment {
                channel_id: open.channel_id,
                message_id: open.message_id,
                media: open.media,
                name: open.name.trim().to_owned(),
                alt_text: (!alt_text.is_empty()).then(|| alt_text.to_owned()),
                tags: open.tags.clone(),
            };
            *state = None;
            return vec![action];
        }
    }
    Vec::new()
}

/// `base` with the form over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    state: &'a State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let cancel = wrap(Message::Cancel);
    let body = view(state).map(wrap.clone());
    let card = modal::card(
        t(TITLE),
        Some(cancel.clone()),
        body,
        vec![
            button::secondary(t(CANCEL)).on_press(cancel.clone()).into(),
            button::primary(t(SAVE))
                .on_press_maybe(state.can_save().then(|| wrap(Message::Save)))
                .into(),
        ],
        modal::SMALL,
    );
    modal::over(base, card, cancel)
}

fn label<'a>(content: String) -> Element<'a, Message> {
    text(content)
        .size(text_input::TEXT_SIZE)
        .line_height(Pixels(text_input::LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .into()
}

/// A tag pill with its ×.
fn tag<'a>(tag: &str) -> Element<'a, Message> {
    let remove = iced::widget::button(text("×").size(14).line_height(Pixels(16.0)))
        .padding([0.0, 4.0])
        .style(|theme: &Theme, status| iced::widget::button::Style {
            background: None,
            text_color: match status {
                iced::widget::button::Status::Hovered | iced::widget::button::Status::Pressed => {
                    theme.colors().text_primary
                }
                _ => theme.colors().text_tertiary,
            },
            ..iced::widget::button::Style::default()
        })
        .on_press(Message::RemoveTag(tag.to_owned()));
    container(
        row![
            text(tag.to_owned()).size(13).line_height(Pixels(18.0)),
            remove
        ]
        .spacing(2)
        .align_y(Center),
    )
    .padding([2.0, 8.0])
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_modifier_accent.into()),
        border: border::rounded(4),
        ..container::Style::default()
    })
    .into()
}

/// The fields.
fn view(state: &State) -> Element<'_, Message> {
    let name = text_input::field(
        t(NAME),
        text_input::input(t(NAME_PLACEHOLDER), &state.name).on_input(Message::Name),
        state.name_error().map(|error| t(error).to_owned()),
    );
    let area = editor(&state.alt_text)
        .placeholder(t(ALT_TEXT_PLACEHOLDER))
        .on_action(Message::AltText)
        .size(text_input::TEXT_SIZE)
        .line_height(LineHeight::Absolute(Pixels(text_input::LINE_HEIGHT)))
        .padding([10, 16])
        .min_height(ALT_MIN_HEIGHT)
        .max_height(ALT_MAX_HEIGHT)
        .style(palette::text_editor::default);
    let mut alt = column![label(t(ALT_TEXT).to_owned()), area].spacing(6.0);
    if let Some(error) = state.alt_text_error() {
        alt = alt.push(text_input::error_text(t(error).to_owned()));
    }
    let full = state.tags.len() >= MAX_TAGS;
    let mut input = text_input::input(t(ADD_A_TAG), &state.tag_input);
    if !full {
        input = input.on_input(Message::TagInput).on_submit(Message::AddTag);
    }
    let add = button::primary(t(ADD))
        .width(iced::Length::Shrink)
        .on_press_maybe(state.can_add_tag().then_some(Message::AddTag));
    let mut tags = column![
        label(tags_label(state.tags.len())),
        row![container(input).width(Fill), add]
            .spacing(8)
            .align_y(Center),
    ]
    .spacing(6.0);
    if !state.tags.is_empty() {
        tags = tags.push(
            Row::with_children(state.tags.iter().map(|value| tag(value)))
                .spacing(6)
                .wrap(),
        );
    }
    column![name, alt, tags].spacing(GAP).into()
}

//! "Edit attachment" (`fork:fluxer_app/src/features/messaging/components/modals/AttachmentEditModal.{tsx,module.css}`):
//! a small modal with the file name (at most 512 characters), the alt text of an image or a
//! video (at most 4096, with its counter) and the "Mark as spoiler" switch; "Cancel" and
//! "Save". Save sends `UserAction::EditAttachment` with what the form holds; the store
//! keeps the old name when the new one is blank and trims the alt text.
//!
//! The form is view state ([`Form`]), opened from a tile of the upload tray.

use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::text::LineHeight;
use iced::widget::text_editor::{self, Content};
use iced::widget::{column, container, row, text, text_editor as editor, toggler};
use iced::{Center, Fill, Pixels};

use crate::Element;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM};
use crate::theme::{Theme, palette};
use crate::widgets::{button, modal, text_input};

/// `EDIT_ATTACHMENT_DESCRIPTOR`.
pub const TITLE: &str = msg!("Edit attachment");
/// `FILENAME_DESCRIPTOR`.
pub const FILENAME: &str = msg!("Filename");
/// `ALT_TEXT_DESCRIPTION_DESCRIPTOR`.
pub const ALT_TEXT: &str = msg!("Alt text description");
/// `DESCRIBE_THIS_MEDIA_FOR_SCREEN_READERS_DESCRIPTOR`.
pub const ALT_TEXT_PLACEHOLDER: &str = msg!("Describe this media for screen readers");
/// `MARK_AS_SPOILER_DESCRIPTOR`.
pub const MARK_AS_SPOILER: &str = msg!("Mark as spoiler");
/// `<Input maxLength={512}>`.
pub const MAX_FILENAME: usize = 512;
/// `MAX_ATTACHMENT_ALT_TEXT_LENGTH`.
pub const MAX_ALT_TEXT: usize = 4096;
/// `.content { gap: 1rem }`.
const GAP: f32 = 16.0;
/// `minRows={3}`, `maxRows={8}` of 20 px lines, with the input's 10 px padding.
const ALT_MIN_HEIGHT: f32 = 3.0 * 20.0 + 20.0;
const ALT_MAX_HEIGHT: f32 = 8.0 * 20.0 + 20.0;

/// The open form.
#[derive(Debug)]
pub struct Form {
    pub channel_id: Snowflake,
    /// The attachment's place in the tray.
    pub index: usize,
    pub filename: String,
    pub description: Content,
    pub spoiler: bool,
    /// Images and videos have alt text.
    pub alt_text: bool,
}

impl Clone for Form {
    fn clone(&self) -> Self {
        Self {
            channel_id: self.channel_id,
            index: self.index,
            filename: self.filename.clone(),
            description: Content::with_text(&self.description.text()),
            spoiler: self.spoiler,
            alt_text: self.alt_text,
        }
    }
}

impl Form {
    /// The form of the `index`th attachment of `channel_id`'s tray, filled in with what it
    /// has now; `None` when there is no such attachment.
    #[must_use]
    pub fn open(app: &App, channel_id: Snowflake, index: usize) -> Option<Self> {
        let attachment = app
            .chat
            .composer
            .by_channel
            .get(&channel_id)?
            .attachments
            .get(index)?;
        let media = attachment.file.content_type.to_ascii_lowercase();
        Some(Self {
            channel_id,
            index,
            filename: attachment.filename.clone(),
            description: Content::with_text(attachment.description.as_deref().unwrap_or("")),
            spoiler: attachment.spoiler,
            alt_text: media.starts_with("image/") || media.starts_with("video/"),
        })
    }

    /// The alt text as typed.
    #[must_use]
    pub fn description_text(&self) -> String {
        self.description.text().replace("\r\n", "\n")
    }
}

/// What the user did in the form.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Filename(String),
    Description(text_editor::Action),
    Spoiler(bool),
    Save,
    /// "Cancel", the X, a click beside the modal, Escape.
    Cancel,
}

/// Applies `message` to the open form; closes it on "Save" and "Cancel". Says what the
/// store has to hear.
pub fn update(form: &mut Option<Form>, message: Message) -> Vec<UserAction> {
    let Some(open) = form else {
        return Vec::new();
    };
    match message {
        Message::Filename(name) => {
            open.filename = name.chars().take(MAX_FILENAME).collect();
            Vec::new()
        }
        Message::Description(action) => {
            open.description.perform(action);
            let typed = open.description_text();
            if typed.chars().count() > MAX_ALT_TEXT {
                let kept: String = typed.chars().take(MAX_ALT_TEXT).collect();
                open.description = Content::with_text(&kept);
                open.description
                    .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
            }
            Vec::new()
        }
        Message::Spoiler(spoiler) => {
            open.spoiler = spoiler;
            Vec::new()
        }
        Message::Cancel => {
            *form = None;
            Vec::new()
        }
        Message::Save => {
            let Some(open) = form.take() else {
                return Vec::new();
            };
            let description = open.alt_text.then(|| open.description_text());
            vec![UserAction::EditAttachment {
                channel_id: open.channel_id,
                index: open.index,
                filename: open.filename,
                description,
                spoiler: open.spoiler,
            }]
        }
    }
}

/// `base` with the form over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    form: &'a Form,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let cancel = wrap(Message::Cancel);
    let card = view(form).map(wrap.clone());
    let card = modal::card(
        t(TITLE),
        Some(cancel.clone()),
        card,
        vec![
            button::secondary(t(msg!("Cancel")))
                .on_press(cancel.clone())
                .into(),
            button::primary(t(msg!("Save")))
                .on_press(wrap(Message::Save))
                .into(),
        ],
        modal::SMALL,
    );
    modal::over(base, card, cancel)
}

fn label<'a>(content: &str) -> Element<'a, Message> {
    text(content.to_owned())
        .size(text_input::TEXT_SIZE)
        .line_height(Pixels(text_input::LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .into()
}

/// The fields.
fn view(form: &Form) -> Element<'_, Message> {
    let filename = text_input::field(
        t(FILENAME),
        text_input::input("", &form.filename).on_input(Message::Filename),
        None,
    );
    let mut fields = column![filename].spacing(GAP);
    if form.alt_text {
        let count = form.description_text().chars().count();
        let area = editor(&form.description)
            .placeholder(t(ALT_TEXT_PLACEHOLDER))
            .on_action(Message::Description)
            .size(text_input::TEXT_SIZE)
            .line_height(LineHeight::Absolute(Pixels(text_input::LINE_HEIGHT)))
            .padding([10, 16])
            .min_height(ALT_MIN_HEIGHT)
            .max_height(ALT_MAX_HEIGHT)
            .style(palette::text_editor::default);
        let counter = text(format!("{}/{}", grouped(count), grouped(MAX_ALT_TEXT)))
            .size(12.0)
            .line_height(Pixels(16.0))
            .font(FONT_MONO)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            });
        fields = fields.push(
            column![
                label(t(ALT_TEXT)),
                area,
                container(counter).width(Fill).align_right(Fill)
            ]
            .spacing(6.0),
        );
    }
    let switch = row![
        container(label(t(MARK_AS_SPOILER))).width(Fill),
        toggler(form.spoiler).size(20).on_toggle(Message::Spoiler),
    ]
    .align_y(Center);
    fields.push(switch).into()
}

/// `n` with thousands separators, as `Intl.NumberFormat('en')` writes it.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

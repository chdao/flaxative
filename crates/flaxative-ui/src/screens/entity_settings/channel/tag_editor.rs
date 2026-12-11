//! The forum tag editor (`forum/components/settings/ForumTagEditModal.tsx`,
//! `Forum.module.css` `.settingsSection`, `.fieldLabel`, `.settingsRow`): the modal a forum
//! Overview's "Add tag" or a tag's pencil opens, over the channel settings.
//!
//! ```text
//! | Create tag / Edit tag                           x |   Modal.Root size="small", centred
//! | Tag name                                          |
//! | [ Question                                     ]  |   at most 50 characters
//! | Emoji                                             |
//! | [☺] [Remove]                                      |   the emoji button opens the picker
//! | Only moderators can use this tag            (o)   |
//! | Members who can manage posts can add or remove it.|
//! |                   [Delete tag] [Cancel] [Save]    |   "Delete tag" for an existing tag
//! ```
//!
//! The fields are the store's ([`TagEditorModel`]); "Save" (a name is needed) and "Delete
//! tag" send at once, and the editor closes when the forum comes back.

use flaxative_core::admin::channel::{TagEdit, tag_editor_model};
use flaxative_core::admin::forum_settings::{
    DELETE_TAG, REMOVE, TAG_EMOJI, TAG_MODERATED, TAG_MODERATED_HINT, TAG_NAME, TagEditorModel,
};
use flaxative_core::admin::{AdminAction, ChannelAdminAction};
use flaxative_core::channel_create::CANCEL;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::models::forum::TAG_NAME_MAX;
use iced::widget::{column, row, text, toggler};
use iced::{Center, Fill, Length, Pixels, Rectangle};

use super::overview::{emoji_picker_button, small_button};
use crate::Element;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::{Theme, palette};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::text_input::{field, synced};
use crate::widgets::{button as buttons, modal};

/// `SAVE_DESCRIPTOR` (`CommonMessageDescriptors.ts`).
pub const SAVE: &str = msg!("Save");

/// `.settingsSection { gap: 0.75rem }`; `.fieldLabel { margin-bottom: -0.375rem }`.
const GAP: f32 = 12.0;
const LABEL_PULL: f32 = 6.0;
/// `.settingsRow { gap: 0.5rem }`.
const ROW_GAP: f32 = 8.0;
/// `.fieldLabel { font-size: 0.875rem; line-height: 1.25rem }`; the switch's description
/// 13 px on 20 px.
const LABEL_SIZE: f32 = 14.0;
const LINE: f32 = 20.0;
const DESCRIPTION_SIZE: f32 = 13.0;

/// What the user did in the editor.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Name(String),
    Moderated(bool),
    /// The emoji button, at these bounds: the shell opens the picker beside it.
    Emoji(Rectangle),
    /// "Remove" beside the emoji.
    RemoveEmoji,
    /// "Save", or Enter in the name.
    Save,
    /// "Delete tag".
    Delete,
    /// "Cancel", the X, a click beside the card, Escape.
    Close,
}

/// The editor the store has open.
#[must_use]
pub fn model(app: &App) -> Option<TagEditorModel> {
    tag_editor_model(app)
}

/// What the store is told; the emoji button is the shell's.
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    let action = |action: ChannelAdminAction| vec![UserAction::Admin(AdminAction::Channel(action))];
    match message {
        Message::Name(name) => action(ChannelAdminAction::EditTag(TagEdit::Name(
            name.chars().take(TAG_NAME_MAX).collect(),
        ))),
        Message::Moderated(on) => action(ChannelAdminAction::EditTag(TagEdit::Moderated(on))),
        Message::Emoji(_) => Vec::new(),
        Message::RemoveEmoji => action(ChannelAdminAction::EditTag(TagEdit::Emoji(None))),
        Message::Save => action(ChannelAdminAction::SaveTag),
        Message::Delete => action(ChannelAdminAction::DeleteTag),
        Message::Close => vec![UserAction::Admin(AdminAction::CloseModal)],
    }
}

/// `base` with the editor over it; its messages go through `wrap`.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &TagEditorModel,
    images: Option<&EmojiImages<'_>>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, card(model, images).map(wrap), close)
}

/// The card: the title with the X, the name, the emoji, the moderated switch; "Delete tag"
/// (an existing tag), Cancel and Save.
pub fn card<'a>(model: &TagEditorModel, images: Option<&EmojiImages<'_>>) -> Element<'a, Message> {
    let idle = model.busy.is_none();
    let name = field(
        t(TAG_NAME),
        synced("", &model.name)
            .on_input(Message::Name)
            .on_submit(Message::Save),
        None,
    );
    let emoji_label = text(t(TAG_EMOJI))
        .size(LABEL_SIZE)
        .line_height(Pixels(LINE))
        .font(FONT_SANS_MEDIUM)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let mut emoji_row = row![emoji_picker_button(
        model.emoji.as_ref(),
        images,
        Message::Emoji
    )]
    .spacing(ROW_GAP)
    .align_y(Center);
    if model.emoji.is_some() {
        emoji_row = emoji_row.push(small_button(t(REMOVE), None, Some(Message::RemoveEmoji)));
    }
    let moderated = row![
        column![
            text(t(TAG_MODERATED))
                .size(LABEL_SIZE)
                .line_height(Pixels(LINE))
                .font(FONT_SANS_MEDIUM)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary),
                }),
            text(t(TAG_MODERATED_HINT))
                .size(DESCRIPTION_SIZE)
                .line_height(Pixels(LINE))
                .style(palette::text::muted),
        ]
        .spacing(4)
        .width(Fill),
        toggler(model.moderated)
            .size(20)
            .on_toggle_maybe(idle.then_some(Message::Moderated)),
    ]
    .spacing(16)
    .align_y(Center);
    let content = column![
        name,
        column![emoji_label, emoji_row].spacing(GAP - LABEL_PULL),
        moderated,
    ]
    .spacing(GAP)
    .width(Length::Fill);
    let mut footer: Vec<Element<'a, Message>> = Vec::new();
    if model.can_delete {
        footer.push(
            buttons::secondary(t(DELETE_TAG))
                .width(Length::Shrink)
                .style(palette::button::danger)
                .on_press_maybe(idle.then_some(Message::Delete))
                .into(),
        );
    }
    footer.push(
        buttons::secondary(t(CANCEL))
            .on_press(Message::Close)
            .into(),
    );
    footer.push(
        buttons::primary(t(SAVE))
            .width(Length::Shrink)
            .on_press_maybe(model.can_save.then_some(Message::Save))
            .into(),
    );
    modal::card(
        model.title,
        Some(Message::Close),
        content.into(),
        footer,
        modal::SMALL,
    )
}

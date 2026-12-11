//! The new-post composer's tags (`ForumTagPicker.tsx` `ForumComposerTags` and
//! `ForumTagPicker`, `Forum.module.css` `.composerTags`, `.tagPopout`, `.tagPicker`,
//! `.hint`): in the bar, "Add tags" (`Tag` 16 bold) then a pill per chosen tag (a click
//! removes it) and "Required" while the forum needs a tag and none is chosen; "Add tags"
//! opens a popout with every tag of the forum and "You can pick up to 5 tags." A moderated
//! tag is disabled without MANAGE_THREADS ("Only moderators can apply this tag."), and so is
//! every tag not chosen once five are.

use flaxative_core::UserAction;
use flaxative_core::chat::ForumAction;
use flaxative_core::selectors::ForumComposerModel;
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use fluxer_proto::models::ForumTag;
use iced::widget::{Row, column, container, text};
use iced::{Center, Padding, Pixels, Rectangle, border};

use super::{small_button, tags};
use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::IconName;
use crate::widgets::emoji::EmojiImages;
use crate::widgets::popout;

/// `ADD_TAGS_DESCRIPTOR`.
pub const ADD_TAGS: &str = msg!("Add tags");
/// `TAGS_REQUIRED_DESCRIPTOR`.
pub const REQUIRED: &str = msg!("Required");

/// `.tagPopout { max-width: 22rem; padding: 0.75rem }`.
const POPOUT_MAX_WIDTH: f32 = 352.0;
const POPOUT_PADDING: f32 = 12.0;
/// `.tagPopout { border-radius: 0.5rem }`.
const POPOUT_RADIUS: f32 = 8.0;
/// `.tagRow`, `.tagPicker`, `.composerTags { gap: 0.375rem }`.
const GAP: f32 = 6.0;
/// `.composerTags { margin-inline-start: 0.25rem }`.
const MARGIN_START: f32 = 4.0;
/// `.hint { font-size: 0.75rem }`.
const HINT_SIZE: f32 = 12.0;
const HINT_LINE: f32 = 16.0;

/// `TAG_LIMIT_DESCRIPTOR`.
#[must_use]
pub fn limit_hint(count: usize) -> String {
    tf!(msg!("You can pick up to {count} tags."), count = count)
}

/// A tag of the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerTag {
    pub tag: ForumTag,
    pub selected: bool,
    /// `!canUseTag(forum, tag) || (!isSelected && full)`.
    pub disabled: bool,
}

/// The forum's tags as the picker shows them.
#[must_use]
pub fn picker(model: &ForumComposerModel) -> Vec<PickerTag> {
    let full = selected(model).len() >= model.tag_limit;
    model
        .tags
        .iter()
        .map(|tag| PickerTag {
            tag: tag.tag.clone(),
            selected: tag.selected,
            disabled: !tag.usable || (!tag.selected && full),
        })
        .collect()
}

/// The chosen tags, as the bar's pills.
#[must_use]
pub fn chosen(model: &ForumComposerModel) -> Vec<&ForumTag> {
    model
        .tags
        .iter()
        .filter(|tag| tag.selected)
        .map(|tag| &tag.tag)
        .collect()
}

/// "Required" shows: the forum needs a tag and none is chosen.
#[must_use]
pub fn show_required(model: &ForumComposerModel) -> bool {
    model.tag_required && !model.tags.iter().any(|tag| tag.selected)
}

fn selected(model: &ForumComposerModel) -> Vec<Snowflake> {
    model
        .tags
        .iter()
        .filter(|tag| tag.selected)
        .map(|tag| tag.tag.id)
        .collect()
}

/// What the user did with the tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// A pill of the picker, or a chosen pill in the bar (which removes it).
    Toggle(Snowflake),
}

/// The tags the composer has after `message`; nothing when the click changes nothing (a
/// disabled tag).
#[must_use]
pub fn update(model: &ForumComposerModel, message: Message) -> Vec<UserAction> {
    let Message::Toggle(id) = message;
    let mut tags = selected(model);
    if let Some(at) = tags.iter().position(|tag| *tag == id) {
        tags.remove(at);
    } else if picker(model)
        .iter()
        .any(|tag| tag.tag.id == id && !tag.disabled)
    {
        tags.push(id);
    } else {
        return Vec::new();
    }
    vec![UserAction::Forum(ForumAction::ComposerTags(tags))]
}

/// The bar's part: "Add tags" (its bounds open the popout), the chosen pills and
/// "Required".
pub fn bar<'a, M: Clone + 'a>(
    model: &ForumComposerModel,
    images: Option<EmojiImages<'_>>,
    on_open: impl Fn(Rectangle) -> M + 'a,
    on: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let add = popout::trigger(
        small_button(Some(IconName::TagBold), t(ADD_TAGS), None, None, false, 4.0),
        on_open,
    );
    let mut row = Row::new().spacing(GAP).align_y(Center).push(add);
    for tag in chosen(model) {
        row = row.push(tags::pill(
            tag,
            true,
            Some(on(Message::Toggle(tag.id))),
            images,
        ));
    }
    if show_required(model) {
        row = row.push(hint(t(REQUIRED).to_owned()));
    }
    container(row.wrap().vertical_spacing(GAP))
        .padding(Padding {
            left: MARGIN_START,
            ..Padding::ZERO
        })
        .into()
}

/// The popout: every tag of the forum and the limit's hint.
pub fn popout<'a, M: Clone + 'a>(
    model: &ForumComposerModel,
    images: Option<EmojiImages<'_>>,
    on: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let mut pills = Row::new().spacing(GAP).align_y(Center);
    for tag in picker(model) {
        pills = pills.push(tags::pill_with(
            &tag.tag,
            tag.selected,
            Some(on(Message::Toggle(tag.tag.id))),
            tag.disabled,
            images,
        ));
    }
    container(
        column![
            pills.wrap().vertical_spacing(GAP),
            hint(limit_hint(model.tag_limit))
        ]
        .spacing(GAP),
    )
    .max_width(POPOUT_MAX_WIDTH)
    .padding(POPOUT_PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary.into()),
        text_color: Some(theme.colors().text_primary),
        border: border::rounded(POPOUT_RADIUS)
            .width(1)
            .color(theme.colors().background_modifier_accent),
        ..container::Style::default()
    })
    .into()
}

/// `.hint`: 0.75 rem in `--text-primary-muted`.
pub(crate) fn hint<'a, M: 'a>(content: String) -> Element<'a, M> {
    text(content)
        .size(HINT_SIZE)
        .line_height(Pixels(HINT_LINE))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        })
        .into()
}

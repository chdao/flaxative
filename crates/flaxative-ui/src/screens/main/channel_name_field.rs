//! The emoji of a channel name field: "Create channel"'s and "Create category"'s name, and
//! the channel settings' Overview (the fork's
//! `fluxer_app/src/features/channel/components/channel_name/ChannelNameField.tsx`).
//!
//! ```text
//! Channel name
//! [ #  lobby :pa                          (☺) ]   the emoji button, "Pick an emoji"
//! | (pp) :party:                               |   `:name` typed: up to 8 suggestions
//! | 🎉  :tada:                                 |
//! lobby (pp)                                      the name as the channel list draws it
//! ```
//!
//! The button opens the expression picker's emoji tab in its pick-one mode
//! ([`PickOwner::ChannelName`](super::expressions::PickOwner)), with the emoji usable in the
//! channel (the community's own, animated ones too); a pick goes at the end of the name (the
//! field's cursor is not known outside the field). Typing `:name` at the end of the name
//! offers the matching emoji, as the composer does; a click on one, or Enter, puts it in
//! place of the `:name` (Enter in this field only; a pick that would pass the 100
//! characters a name may hold changes nothing). A custom emoji goes in as its token (`<:name:id>`, `<a:name:id>`), a
//! Unicode emoji as its characters ([`flaxative_core::channel_name`]). The input cannot draw
//! images, so while the name holds a custom emoji a line under the field shows it as the
//! channel list will.

use flaxative_core::App;
use flaxative_core::chat::EmojiRef;
use flaxative_core::chat::autocomplete::{AutocompleteItem, Place, emoji_results};
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, button, container, row, stack, svg, text};
use iced::{Center, Fill, Padding, Pixels, Rectangle, border};

use super::media;
use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};
use crate::widgets::emoji::{self, EmojiImages};
use crate::widgets::{emoji_text, popout};

/// `PICK_EMOJI_DESCRIPTOR`: the button's tooltip.
pub const PICK_EMOJI: &str = "Pick an emoji";
/// `MAX_SUGGESTIONS`.
pub const MAX_SUGGESTIONS: usize = 8;

/// The button's box and its icon; it sits this far from the input's right edge.
pub const BUTTON: f32 = 28.0;
const BUTTON_ICON: f32 = 20.0;
const BUTTON_INSET: f32 = 8.0;
/// The input's right padding with the button in it.
pub const INPUT_RIGHT: f32 = BUTTON_INSET + BUTTON + 4.0;
/// The field's label and the gap under it, and the input's height (`field`).
const LABEL_BLOCK: f32 = 26.0;
const INPUT_HEIGHT: f32 = 40.0;
/// A suggestion row: `.suggestion { padding: 0.375rem 0.5rem }`, a 20 px emoji, 14 px text.
const SUGGESTION_EMOJI: f32 = 20.0;
const SUGGESTION_TEXT: f32 = 14.0;
const SUGGESTION_LINE: f32 = 20.0;
/// The preview line: the sidebar's channel name, 16 px on 20 px.
const PREVIEW_SIZE: f32 = 16.0;
const PREVIEW_LINE: f32 = 20.0;

/// An emoji offered for the `:name` typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub emoji: EmojiRef,
    /// The shortcode, without colons.
    pub name: String,
}

/// Where the field's emoji are usable: the channel itself, else (a new channel) the first
/// channel of the community (`emojiContextChannelId`), else anywhere.
#[must_use]
pub fn place(app: &App, channel: Option<Snowflake>, guild: Option<Snowflake>) -> Place {
    if let Some(channel) = channel {
        return Place::Channel(channel);
    }
    guild
        .and_then(|guild| {
            app.channels
                .by_id
                .values()
                .filter(|channel| channel.guild_id == Some(guild))
                .map(|channel| channel.id)
                .min()
        })
        .map_or(Place::Anywhere, Place::Channel)
}

/// The emoji offered for the `:name` at the end of `value`, at most [`MAX_SUGGESTIONS`]; none
/// while nothing is typed to complete.
#[must_use]
pub fn suggestions(app: &App, place: Place, value: &str) -> Vec<Suggestion> {
    let Some((query, _)) = flaxative_core::channel_name::emoji_query(value) else {
        return Vec::new();
    };
    emoji_results(app, place, &query)
        .into_iter()
        .flat_map(|section| section.items)
        .filter_map(|item| match item {
            AutocompleteItem::Emoji { emoji, name } => Some(Suggestion { emoji, name }),
            _ => None,
        })
        .take(MAX_SUGGESTIONS)
        .collect()
}

/// The name with `emoji` in place of the `:name` typed, or at its end when nothing is typed
/// to complete: what a suggestion (or Enter on the first) makes of the name. `None` when
/// that would pass the longest name ([`flaxative_core::channel_name::MAX_CHARS`]): the
/// field stays as it was rather than have the store cut the token.
#[must_use]
pub fn completed(value: &str, emoji: &EmojiRef) -> Option<String> {
    let name = flaxative_core::channel_name::complete(value, emoji)
        .unwrap_or_else(|| flaxative_core::channel_name::append(value, emoji));
    flaxative_core::channel_name::fits(&name).then_some(name)
}

/// The emoji button: the smiley, lit when hovered, that reports its bounds when pressed.
pub fn emoji_button<'a, M: 'a>(on_press: impl Fn(Rectangle) -> M + 'a) -> Element<'a, M> {
    let glyph = svg(icons::svg(IconName::Smiley))
        .width(BUTTON_ICON)
        .height(BUTTON_ICON)
        .style(|theme: &Theme, status| svg::Style {
            color: Some(if matches!(status, svg::Status::Hovered) {
                theme.colors().text_primary
            } else {
                theme.colors().text_tertiary
            }),
        });
    let trigger = popout::trigger(container(glyph).center(BUTTON), on_press);
    crate::widgets::tooltip::tooltip_for(trigger, PICK_EMOJI, iced::widget::tooltip::Position::Top)
        .into()
}

/// `field` (a `text_input::field`: its label over a 40 px input, whose right padding is
/// [`INPUT_RIGHT`]) with the emoji button in the input's right end.
pub fn with_button<'a, M: 'a>(
    field: Element<'a, M>,
    on_press: impl Fn(Rectangle) -> M + 'a,
) -> Element<'a, M> {
    let button = container(emoji_button(on_press))
        .width(Fill)
        .align_right(Fill)
        .padding(Padding {
            top: LABEL_BLOCK + (INPUT_HEIGHT - BUTTON) / 2.0,
            right: BUTTON_INSET,
            ..Padding::ZERO
        });
    stack![field, button].into()
}

/// Under the field: the suggestions for the `:name` typed, then, while the name holds a
/// custom emoji, the name as the channel list draws it. Nothing when there is neither.
pub fn below<'a, M: Clone + 'a>(
    value: &str,
    suggestions: &[Suggestion],
    images: Option<&EmojiImages<'_>>,
    on_pick: impl Fn(EmojiRef) -> M + 'a,
) -> Option<Element<'a, M>> {
    let preview = flaxative_core::channel_name::has_custom_emoji(value);
    if suggestions.is_empty() && !preview {
        return None;
    }
    let mut below = Column::new().spacing(8).width(Fill);
    if !suggestions.is_empty() {
        let animate = images.is_some_and(|images| images.animate);
        let rows = suggestions.iter().enumerate().fold(
            Column::new().spacing(2).width(Fill),
            |rows, (index, suggestion)| {
                rows.push(suggestion_row(
                    suggestion,
                    index == 0,
                    images,
                    animate,
                    on_pick(suggestion.emoji.clone()),
                ))
            },
        );
        below = below.push(
            container(rows)
                .padding(4)
                .width(Fill)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_secondary.into()),
                    border: border::rounded(8)
                        .width(1)
                        .color(theme.colors().background_modifier_accent),
                    ..container::Style::default()
                }),
        );
    }
    if preview {
        below = below.push(
            emoji_text::channel_name(value, images)
                .size(PREVIEW_SIZE)
                .line_height(PREVIEW_LINE)
                .width(Fill)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        );
    }
    Some(below.into())
}

/// A suggestion: its emoji and `:name:`; the first is highlighted (Enter picks it).
fn suggestion_row<'a, M: Clone + 'a>(
    suggestion: &Suggestion,
    first: bool,
    images: Option<&EmojiImages<'_>>,
    animate: bool,
    on_press: M,
) -> Element<'a, M> {
    let picture: Element<'a, M> = match images {
        Some(images) => emoji::view(
            &widget_emoji(&suggestion.emoji),
            SUGGESTION_EMOJI,
            images,
            animate,
        ),
        None => match &suggestion.emoji {
            EmojiRef::Unicode(surrogates) => text(surrogates.clone())
                .size(SUGGESTION_EMOJI * 0.85)
                .line_height(LineHeight::Absolute(Pixels(SUGGESTION_EMOJI)))
                .into(),
            EmojiRef::Custom { .. } => iced::widget::Space::new()
                .width(SUGGESTION_EMOJI)
                .height(SUGGESTION_EMOJI)
                .into(),
        },
    };
    let label = text(format!(":{}:", suggestion.name))
        .size(SUGGESTION_TEXT)
        .line_height(LineHeight::Absolute(Pixels(SUGGESTION_LINE)))
        .wrapping(Wrapping::None);
    button(row![picture, label].spacing(8).align_y(Center))
        .width(Fill)
        .padding(Padding::from([6.0, 8.0]))
        .on_press(on_press)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let lit = first || matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: lit.then(|| colors.background_modifier_hover.into()),
                text_color: colors.text_primary,
                border: border::rounded(6),
                ..button::Style::default()
            }
        })
        .into()
}

/// The open name field: the create modal's (on its details step) or the channel settings'
/// Overview's, with where its emoji are usable. `None` while neither shows.
#[must_use]
pub fn open_field(app: &App) -> Option<(String, Place)> {
    if let Some(form) = app.channel_create.modal.as_ref() {
        let details = flaxative_core::channel_create::create_modal(app)
            .is_some_and(|model| model.access.is_none());
        return details.then(|| (form.name.clone(), place(app, None, Some(form.guild_id))));
    }
    let settings = app.admin.channel_settings.as_ref()?;
    let model = crate::screens::entity_settings::channel::model(app)?;
    let flaxative_core::admin::channel::ChannelPage::Overview(overview) = &model.page else {
        return None;
    };
    let name = overview.name.as_ref()?;
    Some((
        name.value.clone(),
        place(app, Some(settings.channel_id), None),
    ))
}

/// What an emoji picked for the open field ([`open_field`]) tells the store: the name with
/// the emoji at its end, in the create modal or in the channel settings' draft. Nothing
/// while neither field shows, or when the emoji would pass the longest name.
#[must_use]
pub fn picked(app: &App, emoji: &EmojiRef) -> Vec<flaxative_core::UserAction> {
    let Some((name, _)) = open_field(app) else {
        return Vec::new();
    };
    let name = flaxative_core::channel_name::append(&name, emoji);
    if !flaxative_core::channel_name::fits(&name) {
        return Vec::new();
    }
    vec![set_name(app, name)]
}

/// What Enter in the open field ([`open_field`]) completes: the name with the first
/// suggestion in place of the `:name` typed. `None` when nothing is offered; `Some(None)`
/// when the first would pass the longest name (Enter then changes nothing).
#[must_use]
pub fn enter_completion(app: &App) -> Option<Option<String>> {
    let (name, place) = open_field(app)?;
    let first = suggestions(app, place, &name).into_iter().next()?;
    Some(completed(&name, &first.emoji))
}

/// The action that makes `name` the open field's name.
#[must_use]
pub fn set_name(app: &App, name: String) -> flaxative_core::UserAction {
    use flaxative_core::UserAction;
    if app.channel_create.modal.is_some() {
        UserAction::ChannelCreate(flaxative_core::ChannelCreateAction::SetName(name))
    } else {
        UserAction::Admin(flaxative_core::admin::AdminAction::Form(
            flaxative_core::admin::FormAction::Edit(flaxative_core::admin::FieldEdit::Name(name)),
        ))
    }
}

/// The images the open field ([`open_field`]) shows, still ones and animations: its
/// suggestions' emoji and its preview's custom emoji (the name being typed is no channel's
/// yet, so [`media::name_emoji`] does not cover it).
#[must_use]
pub fn wanted(app: &App) -> (Vec<url::Url>, Vec<url::Url>) {
    let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return (Vec::new(), Vec::new());
    };
    let Some((value, place)) = open_field(app) else {
        return (Vec::new(), Vec::new());
    };
    let play = media::animate_emoji(app);
    let mut still = emoji_text::channel_wanted(&value, endpoints);
    let mut animated = if play {
        emoji_text::channel_wanted_animated(&value, endpoints)
    } else {
        Vec::new()
    };
    for suggestion in suggestions(app, place, &value) {
        let emoji = widget_emoji(&suggestion.emoji);
        still.extend(emoji::url(&emoji, endpoints, SUGGESTION_EMOJI, false));
        if play && matches!(emoji, emoji::EmojiRef::Custom { animated: true, .. }) {
            animated.extend(emoji::url(&emoji, endpoints, SUGGESTION_EMOJI, true));
        }
    }
    (still, animated)
}

/// The store's emoji as the emoji widget names it.
fn widget_emoji(emoji: &EmojiRef) -> emoji::EmojiRef {
    match emoji {
        EmojiRef::Unicode(surrogates) => emoji::EmojiRef::Unicode(surrogates.clone()),
        EmojiRef::Custom { id, name, animated } => emoji::EmojiRef::Custom {
            id: *id,
            name: name.clone(),
            animated: *animated,
        },
    }
}

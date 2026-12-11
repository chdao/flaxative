//! A rich form field: the bio editor of Settings → Profile (#1098 spec §3.1, §8.3;
//! `fork:fluxer_app/src/features/user/components/modals/tabs/my_profile_tab/BioEditor.tsx`,
//! `BioEditor.module.css`, `fork:fluxer_app/src/features/ui/components/form/
//! FormInput.module.css:159-194`).
//!
//! ```text
//! About me
//! ┌────────────────────────────────────────────┬────────┐
//! │ text, Markdown highlighted as typed         │  [☺]  │  the emoji button
//! │ (100 px high, scrolls inside)               │        │
//! │                                             │  187   │  the counter
//! └────────────────────────────────────────────┴────────┘
//! the error, when the server refused the text
//! You can use links, emoji, and Markdown.
//! ```
//!
//! The field draws a [`BioEditorModel`] and keeps only the text box's view state
//! ([`State`], a [`Mirror`]). It knows nothing of profiles: its label and description are
//! [`Texts`], its placeholder is the model's, and what it means is the owner's: [`update`]
//! answers each [`Message`] with an [`Outcome`] (an edit to send, a popup key, the emoji
//! button's bounds to open the picker above). The completion popup is [`popup`], for the
//! owner to place above the field, as wide as it, `composer::POPUP_OFFSET` away.

use flaxative_core::App;
use flaxative_core::chat::port::AutocompleteAction;
use flaxative_core::selectors::profile_edit::{BioEditorModel, characters_left};
use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::widget::text::LineHeight;
use iced::widget::text_editor;
use iced::widget::tooltip::Position;
use iced::widget::{column, container, row, space, svg, text};
use iced::{Border, Center, Color, Event, Fill, Length, Pixels, Rectangle, Size, Vector, mouse};

use crate::Element;
use crate::screens::main::composer::{autocomplete, highlighter};
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM};
use crate::theme::icons::{self, IconName};
use crate::widgets::composer::{self as text_area, Key, KeyContext, Metrics, Mirror};
use crate::widgets::text_input::error_text;
use crate::widgets::{popout, tooltip};

/// The widget id of the field's text box, for giving it the keyboard focus (after a pick in
/// the emoji picker).
pub const EDITOR_ID: &str = "rich-field";
/// `OPEN_EMOJI_PICKER_DESCRIPTOR` (`BioEditor.tsx:27`): the emoji button's name.
pub const OPEN_EMOJI_PICKER: &str = flaxative_i18n::msg!("Open emoji picker");

/// The container ids of the field's parts, for the layout tests.
pub const WRAPPER_ID: &str = "rich-field-wrapper";
pub const INPUT_ID: &str = "rich-field-input";
pub const ACTIONS_ID: &str = "rich-field-actions";
pub const EMOJI_BUTTON_ID: &str = "rich-field-emoji-button";
pub const COUNTER_ID: &str = "rich-field-counter";

/// `.label { font-size: 0.875rem; font-weight: 500 }` on 1.25 rem lines; `.labelContainer`
/// is 0.5 rem above the field.
const LABEL_SIZE: f32 = 14.0;
const LABEL_LINE_HEIGHT: f32 = 20.0;
/// Between the label, the field, the error and the description (`.description
/// { margin-top: 0.5rem }`).
pub const GAP: f32 = 8.0;
/// `.textareaWrapper { border-radius: 0.5rem; border: 0.0625rem solid }`.
pub const RADIUS: f32 = 8.0;
pub const BORDER_WIDTH: f32 = 1.0;
/// `.editor [data-channel-textarea] { min-height: 6.25rem; max-height: 6.25rem }`.
pub const INPUT_HEIGHT: f32 = 100.0;
/// `.editor { padding-inline-start: 1rem }`.
pub const INPUT_LEFT: f32 = 16.0;
/// `.textareaActions { min-width: 3rem; padding: 0.625rem 0.75rem }`.
pub const ACTIONS_MIN_WIDTH: f32 = 48.0;
pub const ACTIONS_PADDING_Y: f32 = 10.0;
pub const ACTIONS_PADDING_X: f32 = 12.0;
/// `.emojiButton { width: 2rem; height: 2rem; border-radius: 0.25rem }`, `SmileyIcon` 20 px.
pub const EMOJI_BUTTON: f32 = 32.0;
const EMOJI_BUTTON_RADIUS: f32 = 4.0;
const EMOJI_ICON: f32 = 20.0;
/// `.characterCount { font-size: 0.75rem; line-height: 1rem }`.
const COUNTER_SIZE: f32 = 12.0;
const COUNTER_LINE_HEIGHT: f32 = 16.0;
/// `CharacterCounter`'s `isNearingLimit`: the danger colour under this many left.
pub const COUNTER_NEAR: usize = 50;
/// `.description { font-size: 0.875rem }`.
const DESCRIPTION_SIZE: f32 = 14.0;
const DESCRIPTION_LINE_HEIGHT: f32 = 20.0;
/// A dimmed field (a community without per-community profiles) is drawn at half opacity.
pub const DIMMED_ALPHA: f32 = 0.5;

/// The field's view state: the text box over the store's text, and the store's
/// [`revision`](BioEditorModel::revision) it last took in.
#[derive(Clone, Debug, Default)]
pub struct State {
    mirror: Mirror,
    /// The model's revision at the last [`sync`](Self::sync); `None` before the first.
    revision: Option<u64>,
}

impl PartialEq for State {
    /// Two fields are alike when their boxes show the same text with the cursor at the same
    /// place, synced from the same revision (what the box remembers of the store's echoes
    /// is not compared).
    fn eq(&self, other: &Self) -> bool {
        self.revision == other.revision
            && self.mirror.text() == other.mirror.text()
            && self.cursor() == other.cursor()
    }
}

impl State {
    /// The box's cursor, a byte offset into [`State::text`].
    #[must_use]
    pub fn cursor(&self) -> usize {
        crate::widgets::composer::cursor_offset(self.mirror.content())
    }

    /// Takes the store's text and cursor in, unless they only echo what was typed: a cut at
    /// the limit, a refill (Reset, a save's answer) or a pick replaces the box's text.
    ///
    /// When the model's revision is not the one last taken in, the store answered the box
    /// with a text of its own (an edit refused or cut at the limit, a refill): the box takes
    /// `text` and `cursor` whatever it showed, even when that text is one it saw before,
    /// which the echo rule alone would take for a late echo and leave the refused
    /// characters in the box.
    pub fn sync(&mut self, model: &BioEditorModel) {
        if self.revision == Some(model.revision) {
            self.mirror.sync(&model.text, model.cursor);
        } else {
            self.mirror = Mirror::new(&model.text, model.cursor);
            self.revision = Some(model.revision);
        }
    }

    /// The store is about to change the text itself (an emoji picked in the picker): its
    /// next text is that change, not an echo.
    pub fn expect_store_change(&mut self) {
        self.mirror.expect_change();
    }

    /// The box's text (lines joined with `\n`).
    #[must_use]
    pub fn text(&self) -> String {
        self.mirror.text()
    }
}

/// What the user did in the field.
#[derive(Clone, PartialEq)]
pub enum Message {
    /// The text was edited, or the cursor or selection moved.
    Edit(text_editor::Action),
    /// A key the field handles itself.
    Key(Key),
    /// A click on the popup's row at this index.
    Select(usize),
    /// A click on the emoji button, with its bounds in window coordinates.
    EmojiButton(Rectangle),
}

impl std::fmt::Debug for Message {
    /// An edit shows what kind it is, never the text it types or pastes (spec §7).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Edit(text_editor::Action::Edit(edit)) => {
                let kind = match edit {
                    text_editor::Edit::Insert(_) => "Insert",
                    text_editor::Edit::Paste(_) => "Paste",
                    text_editor::Edit::Enter => "Enter",
                    text_editor::Edit::Indent => "Indent",
                    text_editor::Edit::Unindent => "Unindent",
                    text_editor::Edit::Backspace => "Backspace",
                    text_editor::Edit::Delete => "Delete",
                };
                write!(f, "Edit({kind})")
            }
            Self::Edit(_) => f.write_str("Edit(cursor)"),
            Self::Key(key) => f.debug_tuple("Key").field(key).finish(),
            Self::Select(index) => f.debug_tuple("Select").field(index).finish(),
            Self::EmojiButton(bounds) => f.debug_tuple("EmojiButton").field(bounds).finish(),
        }
    }
}

/// What the owner does with a message.
#[derive(Clone, PartialEq)]
pub enum Outcome {
    /// Nothing.
    Nothing,
    /// The box's text or cursor changed: the store hears of it (`BioAction::Edited`).
    Edited { text: String, cursor: usize },
    /// A popup key or a click on a row (`BioAction::Autocomplete`).
    Autocomplete(AutocompleteAction),
    /// The emoji button was pressed: the picker opens for the field, above these bounds.
    OpenPicker(Rectangle),
}

impl std::fmt::Debug for Outcome {
    /// The text's length, never the text (spec §7).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Nothing => f.write_str("Nothing"),
            Self::Edited { text, cursor } => f
                .debug_struct("Edited")
                .field("text", &format_args!("{} bytes", text.len()))
                .field("cursor", cursor)
                .finish(),
            Self::Autocomplete(action) => f.debug_tuple("Autocomplete").field(action).finish(),
            Self::OpenPicker(bounds) => f.debug_tuple("OpenPicker").field(bounds).finish(),
        }
    }
}

fn edited(changed: Option<(String, usize)>) -> Outcome {
    changed.map_or(Outcome::Nothing, |(text, cursor)| Outcome::Edited {
        text,
        cursor,
    })
}

/// What the keys of the field's text box depend on: a form field, the popup.
#[must_use]
pub fn key_context(state: &State, model: &BioEditorModel) -> KeyContext {
    KeyContext {
        popup_open: model.autocomplete.is_some(),
        form: true,
        ..state.mirror.key_context()
    }
}

/// Applies `message` to the field and says what its owner does with it. A disabled field
/// takes nothing.
pub fn update(state: &mut State, message: Message, model: &BioEditorModel) -> Outcome {
    if model.disabled {
        return Outcome::Nothing;
    }
    match message {
        Message::Edit(action) => edited(state.mirror.perform(action)),
        Message::Key(key) => self::key(state, key, model),
        Message::Select(index) => {
            state.mirror.expect_change();
            Outcome::Autocomplete(AutocompleteAction::Select(index))
        }
        Message::EmojiButton(bounds) => Outcome::OpenPicker(bounds),
    }
}

fn key(state: &mut State, key: Key, model: &BioEditorModel) -> Outcome {
    let popup = model.autocomplete.as_ref();
    match key {
        Key::Wrap(wrap) => edited(state.mirror.wrap(wrap)),
        Key::DeleteWordBackward | Key::DeleteWordForward => {
            edited(state.mirror.delete_word(key == Key::DeleteWordForward))
        }
        // The window's Escape (spec §5.8) when no popup is open.
        Key::Escape => popup.map_or(Outcome::Nothing, |_| {
            Outcome::Autocomplete(AutocompleteAction::Dismiss)
        }),
        Key::PopupUp => popup.map_or(Outcome::Nothing, |_| {
            Outcome::Autocomplete(AutocompleteAction::Up)
        }),
        Key::PopupDown => popup.map_or(Outcome::Nothing, |_| {
            Outcome::Autocomplete(AutocompleteAction::Down)
        }),
        Key::PopupSelect => popup.map_or(Outcome::Nothing, |popup| {
            state.mirror.expect_change();
            Outcome::Autocomplete(AutocompleteAction::Select(popup.selected))
        }),
        // A form field never sends, edits a message or attaches a pasted image
        // (`KeyContext::form`).
        Key::Send | Key::EditLast | Key::Paste => Outcome::Nothing,
    }
}

/// The texts around the field.
#[derive(Clone, Copy)]
pub struct Texts<'a> {
    /// Above the field ("About me").
    pub label: &'a str,
    /// Under it ("You can use links, emoji, and Markdown.").
    pub description: &'a str,
}

/// The characters left: the maximum less the wire text's length, never negative.
#[must_use]
pub fn left(model: &BioEditorModel) -> usize {
    model.max.saturating_sub(model.length)
}

/// The counter's tooltip: "{n} characters left", "1 character left".
#[must_use]
pub fn counter_tooltip(model: &BioEditorModel) -> String {
    characters_left(left(model))
}

/// The counter's colour:`--text-tertiary`, `--status-danger` under [`COUNTER_NEAR`] left.
#[must_use]
pub fn counter_color(theme: &Theme, left: usize) -> Color {
    if left < COUNTER_NEAR {
        theme.colors().status_danger
    } else {
        theme.colors().text_tertiary
    }
}

/// The wrapper's border colour: `--status-danger` with an error, else
/// `--background-modifier-accent-focus` while the text box has the keyboard focus (never in
/// a disabled field), else `--background-modifier-accent`.
#[must_use]
pub fn border_color(theme: &Theme, model: &BioEditorModel, focused: bool) -> Color {
    let colors = theme.colors();
    if model.error.is_some() {
        colors.status_danger
    } else if focused && !model.disabled {
        colors.background_modifier_accent_focus
    } else {
        colors.background_modifier_accent
    }
}

/// The emoji button's colour: `--text-primary` while hovered (not disabled) or while its
/// picker is open, else `--text-tertiary`.
#[must_use]
pub fn emoji_button_color(
    theme: &Theme,
    hovered: bool,
    picker_open: bool,
    disabled: bool,
) -> Color {
    let colors = theme.colors();
    if picker_open || hovered && !disabled {
        colors.text_primary
    } else {
        colors.text_tertiary
    }
}

/// The opacity the field is drawn at: [`DIMMED_ALPHA`] when the model is dimmed.
#[must_use]
pub fn alpha(model: &BioEditorModel) -> f32 {
    if model.dimmed { DIMMED_ALPHA } else { 1.0 }
}

/// The highlighter's settings: the model's spans in `--text-link` when the box shows the
/// store's text (a frame drawn between a keystroke and its echo draws none), in the bio's
/// flavour.
#[must_use]
pub fn highlight(state: &State, model: &BioEditorModel) -> highlighter::Settings {
    let shown = state.mirror.text();
    let mut settings = if shown == model.text {
        highlighter::Settings::from_spans(&model.text, model.spans.iter().cloned())
    } else {
        highlighter::Settings::default()
    };
    settings.flavor = highlighter::Flavor::Bio;
    settings
}

/// [`highlighter::to_format`] at half opacity.
fn dimmed_format(
    style: &highlighter::Style,
    theme: &Theme,
) -> iced::advanced::text::highlighter::Format<iced::Font> {
    let format = highlighter::to_format(style, theme);
    iced::advanced::text::highlighter::Format {
        color: format.color.map(|color| color.scale_alpha(DIMMED_ALPHA)),
        ..format
    }
}

/// The label, the bordered field (the text box, the emoji button, the counter), the error
/// and the description. `picker_open` lights the emoji button while the picker is open for
/// this field; `media` draws the placeholder's emoji.
pub fn view<'a>(
    app: &'a App,
    state: &'a State,
    model: &BioEditorModel,
    texts: Texts<'a>,
    picker_open: bool,
    media: Option<&'a media::State>,
) -> Element<'a, Message> {
    let input = editor(app, state, model, media);
    around(input, model, texts, picker_open)
}

/// [`view`] for a view that does not hold the store and the field's state for its whole
/// life: the same field, the model's text (or its placeholder) drawn as plain text in place
/// of the text box, which takes no input.
pub fn view_static<'a>(model: &BioEditorModel, texts: Texts<'a>) -> Element<'a, Message> {
    let alpha = alpha(model);
    let empty = model.text.is_empty();
    let shown = if empty {
        model.placeholder.clone()
    } else {
        model.text.clone()
    };
    let input = container(
        text(shown)
            .size(Metrics::FORM.size)
            .line_height(LineHeight::Absolute(Pixels(Metrics::FORM.line_height)))
            .wrapping(text::Wrapping::WordOrGlyph)
            .style(move |theme: &Theme| {
                let style =
                    crate::theme::palette::text_editor::default(theme, text_editor::Status::Active);
                text::Style {
                    color: Some(
                        if empty {
                            style.placeholder
                        } else {
                            style.value
                        }
                        .scale_alpha(alpha),
                    ),
                }
            }),
    )
    .padding([Metrics::FORM.padding_y, 0.0])
    .width(Fill)
    .height(INPUT_HEIGHT)
    .clip(true);
    around(input.into(), model, texts, false)
}

/// The label, the bordered field around `input` with the actions column, the error and the
/// description.
fn around<'a>(
    input: Element<'a, Message>,
    model: &BioEditorModel,
    texts: Texts<'a>,
    picker_open: bool,
) -> Element<'a, Message> {
    let alpha = alpha(model);
    let label = text(texts.label.to_owned())
        .size(LABEL_SIZE)
        .line_height(Pixels(LABEL_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .style(move |theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary.scale_alpha(alpha)),
        });
    let description = text(texts.description.to_owned())
        .size(DESCRIPTION_SIZE)
        .line_height(Pixels(DESCRIPTION_LINE_HEIGHT))
        .style(move |theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted.scale_alpha(alpha)),
        });
    let error = model.error.clone().map(error_text);
    column![label, wrapper(input, model, picker_open)]
        .push(error)
        .push(description)
        .spacing(GAP)
        .width(Fill)
        .into()
}

/// The text box with its placeholder, inside the field's left padding.
fn editor<'a>(
    app: &'a App,
    state: &'a State,
    model: &BioEditorModel,
    media: Option<&'a media::State>,
) -> Element<'a, Message> {
    let alpha = alpha(model);
    let format = if model.dimmed {
        dimmed_format
    } else {
        highlighter::to_format
    };
    let editor = Metrics::FORM
        .text_area::<highlighter::Markdown>(
            EDITOR_ID,
            state.mirror.content(),
            key_context(state, model),
            model.disabled,
            (highlight(state, model), format),
        )
        .height(INPUT_HEIGHT)
        .style(move |theme: &Theme, status| {
            let style = crate::theme::palette::text_editor::default(theme, status);
            text_editor::Style {
                // The border around the editor is the wrapper's.
                background: Color::TRANSPARENT.into(),
                border: iced::border::width(0),
                placeholder: style.placeholder.scale_alpha(alpha),
                value: style.value.scale_alpha(alpha),
                ..style
            }
        });
    let editor = Element::from(editor).map(|message| match message {
        text_area::Message::Edit(action) => Message::Edit(action),
        text_area::Message::Key(key) => Message::Key(key),
        // The bio's field has no context menu: nothing reports a right press here.
        text_area::Message::Menu { .. } => Message::Edit(text_editor::Action::Scroll { lines: 0 }),
    });
    let images = media.and_then(|media| media::name_images(app, media));
    Metrics::FORM.with_placeholder_at(
        editor,
        state.mirror.content(),
        &model.placeholder,
        images.as_ref(),
        alpha,
    )
}

fn wrapper<'a>(
    input: Element<'a, Message>,
    model: &BioEditorModel,
    picker_open: bool,
) -> Element<'a, Message> {
    let input = container(input)
        .id(Id::new(INPUT_ID))
        .padding(iced::Padding {
            left: INPUT_LEFT,
            ..iced::Padding::ZERO
        })
        .width(Fill)
        .height(INPUT_HEIGHT);
    let actions = container(
        column![
            emoji_button(model, picker_open),
            space().height(Fill),
            counter(model),
        ]
        .align_x(Center)
        .height(Fill),
    )
    .id(Id::new(ACTIONS_ID))
    .padding([ACTIONS_PADDING_Y, ACTIONS_PADDING_X])
    .height(INPUT_HEIGHT);
    let content = container(row![input, actions].height(INPUT_HEIGHT))
        .id(Id::new(WRAPPER_ID))
        .padding(BORDER_WIDTH)
        .width(Fill);
    Element::new(FocusBorder {
        content: content.into(),
        model: model.clone(),
    })
}

/// The emoji button: a click reports its bounds; inert in a disabled field.
fn emoji_button<'a>(model: &BioEditorModel, picker_open: bool) -> Element<'a, Message> {
    let disabled = model.disabled;
    let alpha = alpha(model);
    let glyph = svg(icons::svg(IconName::Smiley))
        .width(EMOJI_ICON)
        .height(EMOJI_ICON)
        .style(move |theme: &Theme, status| svg::Style {
            color: Some(
                emoji_button_color(
                    theme,
                    matches!(status, svg::Status::Hovered),
                    picker_open,
                    disabled,
                )
                .scale_alpha(alpha),
            ),
        });
    let button = container(glyph)
        .id(Id::new(EMOJI_BUTTON_ID))
        .center(EMOJI_BUTTON)
        .style(|_: &Theme| container::Style {
            border: iced::border::rounded(EMOJI_BUTTON_RADIUS),
            ..container::Style::default()
        });
    if disabled {
        button.into()
    } else {
        popout::trigger(button, Message::EmojiButton)
    }
}

/// The characters left, centred under the emoji button, with "{n} characters left" as its
/// tooltip.
fn counter<'a>(model: &BioEditorModel) -> Element<'a, Message> {
    let left = left(model);
    let alpha = alpha(model);
    let count = text(left.to_string())
        .font(FONT_MONO)
        .size(COUNTER_SIZE)
        .line_height(LineHeight::Absolute(Pixels(COUNTER_LINE_HEIGHT)))
        .style(move |theme: &Theme| text::Style {
            color: Some(counter_color(theme, left).scale_alpha(alpha)),
        });
    let count = container(count).id(Id::new(COUNTER_ID));
    tooltip::tooltip_for(count, &counter_tooltip(model), Position::Top).into()
}

/// The completion popup of the model, while it shows: the composer's, its rows' clicks
/// [`Message::Select`]. The owner places it above the field, as wide as it.
pub fn popup<'a>(
    app: &'a App,
    model: &BioEditorModel,
    media: Option<&'a media::State>,
) -> Option<Element<'a, Message>> {
    let popup = model.autocomplete.as_ref()?;
    Some(autocomplete::view(app, popup, None, media, Message::Select))
}

/// The wrapper's border, over its content, in the colour `color` gives for whether a widget
/// inside holds the keyboard focus (`.textareaWrapper:focus-within`).
struct FocusBorder<'a> {
    content: Element<'a, Message>,
    /// The model the colour is [`border_color`]'s for.
    model: BioEditorModel,
}

/// Finds whether any focusable widget inside has the focus.
#[derive(Default)]
struct AnyFocused {
    found: bool,
}

impl Operation for AnyFocused {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        if !self.found {
            operate(self);
        }
    }

    fn focusable(
        &mut self,
        _id: Option<&Id>,
        _bounds: Rectangle,
        state: &mut dyn iced::advanced::widget::operation::Focusable,
    ) {
        self.found |= state.is_focused();
    }
}

/// Whether a widget inside held the focus at the last event.
#[derive(Clone, Copy, Debug, Default)]
struct Focused(bool);

impl FocusBorder<'_> {
    fn find_focus(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
    ) -> bool {
        let mut finder = AnyFocused::default();
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, &mut finder);
        finder.found
    }
}

impl Widget<Message, Theme, iced::Renderer> for FocusBorder<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Focused>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Focused::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let focused = self.find_focus(tree, layout, renderer);
        let state = tree.state.downcast_mut::<Focused>();
        if state.0 != focused {
            state.0 = focused;
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let focused = tree.state.downcast_ref::<Focused>().0;
        renderer::Renderer::fill_quad(
            renderer,
            renderer::Quad {
                bounds: layout.bounds(),
                border: Border {
                    color: border_color(theme, &self.model, focused)
                        .scale_alpha(alpha(&self.model)),
                    width: BORDER_WIDTH,
                    radius: RADIUS.into(),
                },
                ..renderer::Quad::default()
            },
            Color::TRANSPARENT,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// `field`, what [`view`] draws, with `popup` (what [`popup`] gives, `None` while it is
/// closed) floating above its bordered box, as wide as the box, its lower edge
/// [`POPUP_OFFSET`](crate::screens::main::composer::POPUP_OFFSET) above it
/// (`autocompleteAnchor={wrapperRef}`, #1098 spec §5.6). The field keeps its widget state
/// (the text box's focus) whether the popup shows or not.
pub fn with_popup<'a>(
    field: Element<'a, Message>,
    popup: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let open = popup.is_some();
    Element::new(WithPopup {
        field,
        popup: popup.unwrap_or_else(|| space().into()),
        open,
    })
}

/// The id of the container around the popup [`with_popup`] places, for the layout tests.
pub const POPUP_ID: &str = "rich-field-popup";

/// [`with_popup`]'s widget: the field, and the popup in an overlay.
struct WithPopup<'a> {
    field: Element<'a, Message>,
    /// The popup, or an empty space while it is closed (the tree keeps two children).
    popup: Element<'a, Message>,
    open: bool,
}

impl Widget<Message, Theme, iced::Renderer> for WithPopup<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.field), Tree::new(&self.popup)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.field, &self.popup]);
    }

    fn size(&self) -> Size<Length> {
        self.field.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.field
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.field
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.field.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.field.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.field.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        // The bordered box is the field's second child, under its label.
        let anchor = layout
            .children()
            .nth(1)
            .map_or_else(|| layout.bounds(), |wrapper| wrapper.bounds())
            + translation;
        let [field_tree, popup_tree] = tree.children.as_mut_slice() else {
            return None;
        };
        let mut overlays = Vec::new();
        if let Some(own) =
            self.field
                .as_widget_mut()
                .overlay(field_tree, layout, renderer, viewport, translation)
        {
            overlays.push(own);
        }
        if self.open {
            overlays.push(overlay::Element::new(Box::new(PopupOverlay {
                popup: &mut self.popup,
                tree: popup_tree,
                anchor,
            })));
        }
        match overlays.len() {
            0 => None,
            1 => overlays.pop(),
            _ => Some(overlay::Group::with_children(overlays).overlay()),
        }
    }
}

/// The popup above `anchor` (the field's box, in window coordinates).
struct PopupOverlay<'a, 'b> {
    popup: &'b mut Element<'a, Message>,
    tree: &'b mut Tree,
    anchor: Rectangle,
}

impl overlay::Overlay<Message, Theme, iced::Renderer> for PopupOverlay<'_, '_> {
    fn layout(&mut self, renderer: &iced::Renderer, _bounds: Size) -> layout::Node {
        use crate::screens::main::composer::POPUP_OFFSET;
        let bottom = (self.anchor.y - POPUP_OFFSET).max(0.0);
        let width = self.anchor.width.max(0.0);
        let node = self.popup.as_widget_mut().layout(
            self.tree,
            renderer,
            &layout::Limits::new(Size::new(width, 0.0), Size::new(width, bottom)),
        );
        let height = node.size().height;
        let at = iced::Point::new(self.anchor.x, (bottom - height).max(0.0));
        layout::Node::with_children(node.size(), vec![node]).move_to(at)
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        let Some(child) = layout.children().next() else {
            return;
        };
        self.popup.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            child,
            cursor,
            &layout.bounds(),
        );
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(Some(&Id::new(POPUP_ID)), layout.bounds());
        if let Some(child) = layout.children().next() {
            self.popup
                .as_widget_mut()
                .operate(self.tree, child, renderer, operation);
        }
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let Some(child) = layout.children().next() else {
            return;
        };
        let bounds = layout.bounds();
        self.popup.as_widget_mut().update(
            self.tree, event, child, cursor, renderer, clipboard, shell, &bounds,
        );
        // A press on the popup goes no further, whatever row it is over.
        if matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_))) && cursor.is_over(bounds) {
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let Some(child) = layout.children().next() else {
            return mouse::Interaction::None;
        };
        if !cursor.is_over(layout.bounds()) {
            return mouse::Interaction::None;
        }
        // Over the popup the field under it sees no cursor.
        match self.popup.as_widget().mouse_interaction(
            self.tree,
            child,
            cursor,
            &layout.bounds(),
            renderer,
        ) {
            mouse::Interaction::None => mouse::Interaction::Idle,
            interaction => interaction,
        }
    }
}

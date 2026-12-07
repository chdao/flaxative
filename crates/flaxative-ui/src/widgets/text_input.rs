//! The form field of the web app
//! (`fork:fluxer_app/src/features/ui/components/form/FormInput.module.css`): a 14 px medium
//! label, a 40 px input (14 px text, 10 × 16 px padding) and, when there is one, the error
//! under it.

use iced::widget::{TextInput, column, text, text_input};
use iced::{Border, Color, Pixels};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::palette::{self, mix};

/// `.input { font-size: 0.875rem }`, also the label's and the error's size.
pub const TEXT_SIZE: f32 = 14.0;
/// `.input { line-height: 1.25rem }`.
pub const LINE_HEIGHT: f32 = 20.0;
/// `.inputContainer { gap: 0.375rem }`: between the label, the input and the error.
const GAP: f32 = 6.0;

/// A single-line input with the web app's metrics. Add `.on_input(..)` (without it the
/// input is disabled), `.on_submit(..)`, `.secure(true)` and `.id(..)` as needed.
pub fn input<'a, Message: Clone + 'a>(
    placeholder: &str,
    value: &str,
) -> TextInput<'a, Message, Theme> {
    text_input(placeholder, value)
        .size(TEXT_SIZE)
        .line_height(Pixels(LINE_HEIGHT))
        .padding([10, 16])
}

/// `input` under its `label`, with `error` below it when there is one; an input with an
/// error has the `.input.error` border. `input` is an iced [`TextInput`] or a [`Synced`].
pub fn field<'a, Message: Clone + 'a>(
    label: &str,
    input: impl FieldInput<'a, Message>,
    error: Option<String>,
) -> Element<'a, Message> {
    let input = if error.is_some() {
        input.invalid()
    } else {
        input
    };
    column![
        text(label.to_owned())
            .size(TEXT_SIZE)
            .line_height(Pixels(LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM),
        input.into_element(),
    ]
    .push(error.map(error_text))
    .spacing(GAP)
    .into()
}

/// A single-line input [`field`] can put under its label.
pub trait FieldInput<'a, Message> {
    /// With the `.input.error` border.
    #[must_use]
    fn invalid(self) -> Self;
    /// The input as an element.
    fn into_element(self) -> Element<'a, Message>;
}

impl<'a, Message: Clone + 'a> FieldInput<'a, Message> for TextInput<'a, Message, Theme> {
    fn invalid(self) -> Self {
        self.style(invalid)
    }

    fn into_element(self) -> Element<'a, Message> {
        self.into()
    }
}

impl<'a, Message: Clone + 'a> FieldInput<'a, Message> for Synced<'a, Message> {
    fn invalid(self) -> Self {
        self.style(invalid)
    }

    fn into_element(self) -> Element<'a, Message> {
        self.into()
    }
}

/// An inline error (`.errorText`), as shown under a field or above a form's buttons.
pub fn error_text<'a, Message: 'a>(error: String) -> Element<'a, Message> {
    text(error)
        // A long word from a server (a URL, an id) breaks instead of overflowing.
        .wrapping(text::Wrapping::WordOrGlyph)
        .size(TEXT_SIZE)
        .line_height(Pixels(LINE_HEIGHT))
        .style(|theme: &Theme| text::Style {
            color: Some(error_color(theme)),
        })
        .into()
}

/// `.errorText { color: color-mix(in srgb, var(--status-danger) 78%, var(--text-primary) 22%) }`.
fn error_color(theme: &Theme) -> Color {
    let colors = theme.colors();
    mix(colors.status_danger, colors.text_primary, 22.0)
}

/// `.input.error { border-color: var(--status-danger) }`, whatever the input's state.
fn invalid(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let style = palette::text_input::default(theme, status);
    text_input::Style {
        border: Border {
            color: theme.colors().status_danger,
            ..style.border
        },
        ..style
    }
}

/// What a [`Synced`] input's iced input publishes inside it.
#[derive(Clone, Debug)]
enum SyncedEdit {
    Input(String),
    Submit,
}

/// How a [`Synced`] input dresses its iced input (metrics, style, id), applied each time
/// the input is built.
type Look<'a> =
    Box<dyn Fn(TextInput<'a, SyncedEdit, Theme>) -> TextInput<'a, SyncedEdit, Theme> + 'a>;

/// A single-line input whose value is the store's (#1254): [`input`]'s metrics, for a value
/// that comes back from the store after the view has been drawn again without it. Build it
/// as [`input`] (`.on_input(..)`, `.on_input_maybe(..)`, `.on_submit(..)`, `.id(..)`,
/// `.secure(..)`, `.style(..)`, ...) and put it in a [`field`] or turn it into an element.
///
/// iced's `text_input` edits the value it is given: a second key that reaches the window
/// before the store has answered the first is applied to the text from before the first,
/// which is lost ("Charlieb" for "Charlieab"). This input keeps its own text and the texts
/// it sent, as [`multiline`] does: a frame whose value has not changed leaves the text
/// alone, a value that is one of the texts sent answers it, and any other value (a reset,
/// the store's cut at a limit) replaces the text. The cursor and the selection live in the
/// iced input's state, as with a plain `text_input`.
///
/// Every single-line field whose every edit goes to the store and back is built on it; a
/// field over the view's own state (answered before the next frame) needs it not.
pub fn synced<'a, Message: Clone + 'a>(placeholder: &str, value: &str) -> Synced<'a, Message> {
    synced_plain(placeholder, value)
        .size(TEXT_SIZE)
        .line_height(Pixels(LINE_HEIGHT))
        .padding([10, 16])
}

/// [`synced`] with iced's own metrics, for an input styled by its caller (as iced's
/// `text_input(placeholder, value)`).
pub fn synced_plain<'a, Message: Clone + 'a>(
    placeholder: &str,
    value: &str,
) -> Synced<'a, Message> {
    Synced {
        placeholder: placeholder.to_owned(),
        value: value.to_owned(),
        on_input: None,
        on_submit: None,
        look: Box::new(|input| input),
        width: iced::Length::Fill,
    }
}

/// A single-line input over a value of the store's; see [`synced`].
pub struct Synced<'a, Message> {
    placeholder: String,
    value: String,
    on_input: Option<Box<dyn Fn(String) -> Message + 'a>>,
    on_submit: Option<Message>,
    look: Look<'a>,
    width: iced::Length,
}

impl<'a, Message: Clone + 'a> Synced<'a, Message> {
    /// Sends `on_input` with the whole text after each edit; without it the input is
    /// disabled.
    #[must_use]
    pub fn on_input(mut self, on_input: impl Fn(String) -> Message + 'a) -> Self {
        self.on_input = Some(Box::new(on_input));
        self
    }

    /// [`Self::on_input`] when `Some`, else disabled.
    #[must_use]
    pub fn on_input_maybe(mut self, on_input: Option<impl Fn(String) -> Message + 'a>) -> Self {
        self.on_input = on_input.map(|f| Box::new(f) as Box<dyn Fn(String) -> Message + 'a>);
        self
    }

    /// Sends `message` for Enter.
    #[must_use]
    pub fn on_submit(mut self, message: Message) -> Self {
        self.on_submit = Some(message);
        self
    }

    /// The input's width (`Fill` by default).
    #[must_use]
    pub fn width(mut self, width: impl Into<iced::Length>) -> Self {
        let width = width.into();
        self.width = width;
        self.dress(move |input| input.width(width))
    }

    /// The iced input's id (to focus it).
    #[must_use]
    pub fn id(self, id: impl Into<iced::widget::Id>) -> Self {
        let id: iced::widget::Id = id.into();
        self.dress(move |input| input.id(id.clone()))
    }

    /// A password input.
    #[must_use]
    pub fn secure(self, secure: bool) -> Self {
        self.dress(move |input| input.secure(secure))
    }

    /// The text size.
    #[must_use]
    pub fn size(self, size: impl Into<Pixels>) -> Self {
        let size = size.into();
        self.dress(move |input| input.size(size))
    }

    /// The line height.
    #[must_use]
    pub fn line_height(self, line_height: impl Into<iced::widget::text::LineHeight>) -> Self {
        let line_height = line_height.into();
        self.dress(move |input| input.line_height(line_height))
    }

    /// The padding inside the border.
    #[must_use]
    pub fn padding(self, padding: impl Into<iced::Padding>) -> Self {
        let padding = padding.into();
        self.dress(move |input| input.padding(padding))
    }

    /// The font.
    #[must_use]
    pub fn font(self, font: iced::Font) -> Self {
        self.dress(move |input| input.font(font))
    }

    /// The style, as iced's `text_input::style`.
    #[must_use]
    pub fn style(
        self,
        style: impl Fn(&Theme, text_input::Status) -> text_input::Style + 'a,
    ) -> Self {
        let style = std::rc::Rc::new(style);
        self.dress(move |input| {
            let style = std::rc::Rc::clone(&style);
            input.style(move |theme: &Theme, status| style(theme, status))
        })
    }

    /// Adds `change` to how the iced input is dressed.
    fn dress(
        mut self,
        change: impl Fn(TextInput<'a, SyncedEdit, Theme>) -> TextInput<'a, SyncedEdit, Theme> + 'a,
    ) -> Self {
        let look = self.look;
        self.look = Box::new(move |input| change(look(input)));
        self
    }
}

/// What a [`Synced`] input keeps between frames: its text and the texts it sent.
struct SyncedState {
    text: String,
    echoes: Echoes,
}

impl SyncedState {
    fn new(value: &str) -> Self {
        Self {
            text: value.to_owned(),
            echoes: Echoes::new(value),
        }
    }

    fn sync(&mut self, value: &str) {
        if self.echoes.sync(value) && self.text != value {
            value.clone_into(&mut self.text);
        }
    }
}

impl<'a, Message: Clone + 'a> From<Synced<'a, Message>> for Element<'a, Message> {
    fn from(input: Synced<'a, Message>) -> Self {
        let Synced {
            placeholder,
            value,
            on_input,
            on_submit,
            look,
            width,
        } = input;
        let enabled = on_input.is_some();
        let submits = on_submit.is_some();
        let synced = value.clone();
        crate::widgets::stateful::Stateful::owned(
            move || SyncedState::new(&value),
            move |state: &SyncedState| {
                let mut input = text_input(&placeholder, &state.text);
                if enabled {
                    input = input.on_input(SyncedEdit::Input);
                }
                if submits {
                    input = input.on_submit(SyncedEdit::Submit);
                }
                look(input).into()
            },
            move |state: &mut SyncedState, edit: SyncedEdit| match edit {
                SyncedEdit::Input(text) => {
                    if text == state.text {
                        return None;
                    }
                    state.text.clone_from(&text);
                    let on_input = on_input.as_ref()?;
                    Some(on_input(state.echoes.send(text)))
                }
                SyncedEdit::Submit => on_submit.clone(),
            },
        )
        .sync(move |state: &mut SyncedState| state.sync(&synced))
        .width(width)
        .into()
    }
}

/// `.characterCount { font-size: 0.75rem; line-height: 1rem }`.
const COUNTER_SIZE: f32 = 12.0;
const COUNTER_LINE_HEIGHT: f32 = 16.0;
/// `minRows = 2`, `maxRows = 10` of `Textarea`, 20 px lines and 10 px padding.
const MULTILINE_MIN_HEIGHT: f32 = 2.0 * LINE_HEIGHT + 20.0;
const MULTILINE_MAX_HEIGHT: f32 = 10.0 * LINE_HEIGHT + 20.0;

/// A multi-line field: the original's form `Textarea` with `showCharacterCount`
/// (`fork:fluxer_app/src/features/ui/components/form/FormInput.{tsx,module.css}`), the
/// channel topic's field in this client (Server administration spec §3.6). It shows `value`,
/// holds at most `max` characters (`maxLength`: typing or pasting past it is cut), and sends
/// `on_change` with the whole text after each edit. The counter `n/max` is right of the
/// label, or above the field without one.
pub fn multiline<'a, Message: 'a>(
    value: &str,
    max: usize,
    on_change: impl Fn(String) -> Message + 'a,
) -> Multiline<'a, Message> {
    Multiline {
        value: value.to_owned(),
        max,
        on_change: Box::new(on_change),
        label: None,
        placeholder: String::new(),
        counter: true,
        min_height: MULTILINE_MIN_HEIGHT,
        disabled: false,
        faded: false,
    }
}

/// A multi-line field; see [`multiline`].
pub struct Multiline<'a, Message> {
    value: String,
    max: usize,
    on_change: Box<dyn Fn(String) -> Message + 'a>,
    label: Option<String>,
    placeholder: String,
    counter: bool,
    min_height: f32,
    disabled: bool,
    faded: bool,
}

impl<Message> Multiline<'_, Message> {
    /// Drawn at half opacity (a field the instance does not offer: the community bio
    /// without per-community profiles, #1092).
    #[must_use]
    pub fn faded(mut self, faded: bool) -> Self {
        self.faded = faded;
        self
    }

    /// Read-only, drawn disabled (a locked form, #1099).
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Without the `n/max` counter: the original's `Textarea` without `showCharacterCount`
    /// (the moderation modals' reasons).
    #[must_use]
    pub fn without_counter(mut self) -> Self {
        self.counter = false;
        self
    }

    /// At least `rows` lines high (`minRows`; 2 by default).
    #[must_use]
    pub fn min_rows(mut self, rows: u16) -> Self {
        self.min_height = f32::from(rows) * LINE_HEIGHT + 20.0;
        self
    }

    /// The label above the field, left of the counter.
    #[must_use]
    pub fn label(mut self, label: &str) -> Self {
        self.label = Some(label.to_owned());
        self
    }

    /// The text shown while the field is empty.
    #[must_use]
    pub fn placeholder(mut self, placeholder: &str) -> Self {
        placeholder.clone_into(&mut self.placeholder);
        self
    }
}

/// What the multi-line field keeps between frames: the editor (cursor, selection) and the
/// texts it sent ([`Echoes`]).
struct MultilineState {
    content: iced::widget::text_editor::Content,
    echoes: Echoes,
}

/// At most this many texts sent wait for their answer; older ones are forgotten (a caller
/// that never answers must not make the field hold every text typed).
const PENDING: usize = 64;

/// The value a field was last given and the texts it sent that have not come back yet: how
/// a field over a store tells the store's late answer from a change of the store's own.
///
/// The caller's value comes back late: its store takes an edit after the view has been
/// drawn again with the value from before the edit (#1251, #1254). So a frame whose value
/// has not changed leaves the field alone, a value that is one of the texts sent answers it
/// (and those sent before it), and only another value (a reset, the store's own change, a
/// cut at a limit) replaces the field's text.
struct Echoes {
    value: String,
    sent: std::collections::VecDeque<String>,
}

impl Echoes {
    fn new(value: &str) -> Self {
        Self {
            value: value.to_owned(),
            sent: std::collections::VecDeque::new(),
        }
    }

    /// The field's text after an edit: kept as sent, to be told from a change of the
    /// caller's when it comes back.
    fn send(&mut self, text: String) -> String {
        if self.sent.len() == PENDING {
            self.sent.pop_front();
        }
        self.sent.push_back(text.clone());
        text
    }

    /// Takes the caller's `value`; `true` when the field must show it (see the type's
    /// documentation).
    fn sync(&mut self, value: &str) -> bool {
        if self.value == value {
            return false;
        }
        value.clone_into(&mut self.value);
        if let Some(at) = self.sent.iter().position(|sent| sent == value) {
            self.sent.drain(..=at);
            // Later edits are on their way: the field is ahead of the caller.
            self.sent.is_empty()
        } else {
            self.sent.clear();
            true
        }
    }
}

impl MultilineState {
    fn new(value: &str) -> Self {
        Self {
            content: iced::widget::text_editor::Content::with_text(value),
            echoes: Echoes::new(value),
        }
    }

    /// Follows the caller's `value`: replaces the text when [`Echoes::sync`] says so, the
    /// cursor kept where it was as far as the new text allows.
    fn sync(&mut self, value: &str) {
        if self.echoes.sync(value) && self.content.text() != value {
            let cursor = self.content.cursor();
            self.content = iced::widget::text_editor::Content::with_text(value);
            let position = clamped(&self.content, cursor.position);
            self.content.move_to(iced::widget::text_editor::Cursor {
                position,
                selection: None,
            });
        }
    }
}

/// `position` moved into `content`: on its last line at most, at most at the end of its
/// line, on a character boundary.
fn clamped(
    content: &iced::widget::text_editor::Content,
    position: iced::widget::text_editor::Position,
) -> iced::widget::text_editor::Position {
    let line = position.line.min(content.line_count().saturating_sub(1));
    let text = content
        .line(line)
        .map(|line| line.text.into_owned())
        .unwrap_or_default();
    let mut column = position.column.min(text.len());
    while !text.is_char_boundary(column) {
        column -= 1;
    }
    iced::widget::text_editor::Position { line, column }
}

/// The characters an edit adds, the selection it replaces taken out, or `None` for an edit
/// that removes text.
fn added(edit: &iced::widget::text_editor::Edit) -> Option<usize> {
    use iced::widget::text_editor::Edit;
    match edit {
        Edit::Insert(_) | Edit::Enter => Some(1),
        Edit::Paste(text) => Some(text.chars().count()),
        Edit::Indent => Some(1),
        Edit::Unindent | Edit::Backspace | Edit::Delete => None,
    }
}

/// `action` cut to what fits in `max` characters, or `None` when nothing of it fits.
fn within_max(
    content: &iced::widget::text_editor::Content,
    action: iced::widget::text_editor::Action,
    max: usize,
) -> Option<iced::widget::text_editor::Action> {
    use iced::widget::text_editor::{Action, Edit};
    let Action::Edit(edit) = &action else {
        return Some(action);
    };
    let Some(adding) = added(edit) else {
        return Some(action);
    };
    let length = content.text().chars().count();
    let selected = content.selection().map_or(0, |text| text.chars().count());
    let room = max.saturating_sub(length - selected.min(length));
    if adding <= room {
        return Some(action);
    }
    match edit {
        Edit::Paste(text) if room > 0 => Some(Action::Edit(Edit::Paste(std::sync::Arc::new(
            text.chars().take(room).collect(),
        )))),
        _ => None,
    }
}

impl<'a, Message: 'a> From<Multiline<'a, Message>> for Element<'a, Message> {
    fn from(field: Multiline<'a, Message>) -> Self {
        use iced::widget::text_editor::{self, Action};
        use iced::widget::{container, row, space};

        let Multiline {
            value,
            max,
            on_change,
            label,
            placeholder,
            counter: show_counter,
            min_height,
            disabled,
            faded,
        } = field;
        let synced = value.clone();
        crate::widgets::stateful::Stateful::new(
            move || MultilineState::new(&value),
            move |state: &MultilineState| {
                let count = state.content.text().chars().count();
                let counter = text(format!("{}/{}", grouped(count), grouped(max)))
                    .font(crate::theme::fonts::FONT_MONO)
                    .size(COUNTER_SIZE)
                    .line_height(Pixels(COUNTER_LINE_HEIGHT))
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_tertiary),
                    });
                let heading: Option<Element<'_, Action>> = match &label {
                    Some(label) if !show_counter => Some(
                        text(label.clone())
                            .size(TEXT_SIZE)
                            .line_height(Pixels(LINE_HEIGHT))
                            .font(FONT_SANS_MEDIUM)
                            .into(),
                    ),
                    None if !show_counter => None,
                    Some(label) => Some(
                        row![
                            text(label.clone())
                                .size(TEXT_SIZE)
                                .line_height(Pixels(LINE_HEIGHT))
                                .font(FONT_SANS_MEDIUM)
                                .width(iced::Fill),
                            counter,
                        ]
                        .align_y(iced::Center)
                        .into(),
                    ),
                    None => Some(row![space().width(iced::Fill), counter].into()),
                };
                let mut editor =
                    text_editor::TextEditor::new(&state.content).placeholder(placeholder.clone());
                if !disabled {
                    editor = editor.on_action(|action| action);
                }
                let editor = editor
                    .size(TEXT_SIZE)
                    .line_height(Pixels(LINE_HEIGHT))
                    .padding([10, 16])
                    .min_height(min_height)
                    .max_height(MULTILINE_MAX_HEIGHT)
                    .style(move |theme: &Theme, status| {
                        let style = palette::text_editor::default(theme, status);
                        if !faded {
                            return style;
                        }
                        text_editor::Style {
                            background: style.background.scale_alpha(0.5),
                            border: iced::Border {
                                color: style.border.color.scale_alpha(0.5),
                                ..style.border
                            },
                            placeholder: style.placeholder.scale_alpha(0.5),
                            value: style.value.scale_alpha(0.5),
                            ..style
                        }
                    });
                column![]
                    .push(heading)
                    .push(container(editor).width(iced::Fill))
                    .spacing(GAP)
                    .into()
            },
            move |state: &mut MultilineState, action: Action| {
                let action = within_max(&state.content, action, max)?;
                if !action.is_edit() {
                    state.content.perform(action);
                    return None;
                }
                let before = state.content.text();
                state.content.perform(action);
                let text = state.content.text();
                if text == before {
                    return None;
                }
                Some(on_change(state.echoes.send(text)))
            },
        )
        .sync(move |state: &mut MultilineState| state.sync(&synced))
        .into()
    }
}

/// `n` with its thousands grouped by commas, as the original's `numberFormat` (en-US).
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

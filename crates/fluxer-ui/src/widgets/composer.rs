//! The composer's text area: an iced `text_editor` with the original's key bindings
//! (`fork:fluxer_app/src/features/lexical/composer/ComposerEnter.ts`,
//! `ComposerMarkdownShortcuts.ts`; Text chat spec §3.2, §9.1).
//!
//! The text lives in an iced `text_editor::Content` owned by the caller. What a key does
//! depends on the composer around it ([`KeyContext`]: the autocomplete popup, an empty text,
//! a code fence before the cursor), which the caller works out when it draws; [`binding`] is
//! the pure rule, [`text_area`] the widget. The rest of the composer (status rail, reply bar,
//! buttons, popup) is `screens::main::composer`.

use iced::keyboard::{Key as KeyboardKey, key};
use iced::widget::text::LineHeight;
use iced::widget::text_editor::{self, Binding, Content, KeyPress, Motion, TextEditor};
use iced::widget::{container, stack};
use iced::{Color, Fill, Font, Pixels, border};

use super::emoji_text;
use crate::Element;
use crate::theme::fonts::FONT_SANS;
use crate::theme::tokens::DARK;
use crate::theme::{Theme, palette};

/// The widget id of the composer's text box, for moving the keyboard focus to it.
pub const EDITOR_ID: &str = "composer";
/// The widget id of the inline edit box of a message.
pub const EDIT_EDITOR_ID: &str = "composer-edit";

/// `--textarea-font-size`: message text size.
pub const TEXT_SIZE: f32 = 16.0;
/// `--textarea-content-offset`: `(2rem − 1.375rem) / 2` above and under the text, so one
/// line is as high as a button (`--textarea-button-height`).
pub const PADDING_Y: f32 = 5.0;

/// The footer of the inline edit box (`EditingMessageInput.tsx:337-372`), in pieces: plain
/// text, the "cancel" link, the separator, plain text, the "save" link.
pub const EDIT_HINT: [&str; 5] = ["Escape to ", "cancel", " • ", "Enter to ", "save"];

/// What the user did in a text area.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The text was edited, or its cursor or selection moved.
    Edit(text_editor::Action),
    /// A key the composer handles itself.
    Key(Key),
}

/// The keys the composer handles itself; the rest is the editor's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Enter (Ctrl+Enter in a code fence): send, or save the inline edit.
    Send,
    /// Ctrl+B, Ctrl+I (with text), Ctrl+Shift+S: wrap the selection.
    Wrap(Wrap),
    /// Up in an empty composer: edit the last own message.
    EditLast,
    /// Escape.
    Escape,
    /// Up while the autocomplete popup is open.
    PopupUp,
    /// Down while the autocomplete popup is open.
    PopupDown,
    /// Enter or Tab while the autocomplete popup is open.
    PopupSelect,
    /// Ctrl+V or Shift+Insert in the composer (not the inline edit box): a clipboard image
    /// is attached, else the text is pasted (Text chat 26).
    Paste,
    /// Ctrl+Backspace: delete the selection, else back to where Ctrl+Left moves (#617).
    DeleteWordBackward,
    /// Ctrl+Delete: delete the selection, else on to where Ctrl+Right moves (#617).
    DeleteWordForward,
}

/// The Markdown a wrap key puts around the selection (`ComposerMarkdownShortcuts.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrap {
    /// Ctrl+B: `**`.
    Bold,
    /// Ctrl+I: `*`.
    Italic,
    /// `__` (no key: Ctrl+U is the member list's, as in the original, #642).
    Underline,
    /// Ctrl+Shift+S: `~~`.
    Strikethrough,
}

impl Wrap {
    /// The marker written on both sides.
    #[must_use]
    pub const fn marker(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Underline => "__",
            Self::Strikethrough => "~~",
        }
    }

    /// `marker + selection + marker`.
    #[must_use]
    pub fn apply(self, selection: &str) -> String {
        let marker = self.marker();
        format!("{marker}{selection}{marker}")
    }
}

/// What the keys depend on, worked out by the composer when it draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about the composer"
)]
pub struct KeyContext {
    /// The autocomplete popup is open: arrows, Enter and Tab are its.
    pub popup_open: bool,
    /// Nothing is typed: Up edits the last message.
    pub empty: bool,
    /// Nothing but white space is typed: Ctrl+I is the inbox's keybind, not italic (#641;
    /// `allow_when_empty` reads the text trimmed, as `keybinds::Context::composer_empty`).
    pub blank: bool,
    /// The cursor is inside a code fence: Enter is a new line, Ctrl+Enter sends.
    pub in_fence: bool,
    /// This is the inline edit box: Up is the editor's.
    pub inline_edit: bool,
}

/// Whether `before_cursor` (the text up to the cursor) leaves the cursor inside a ```` ``` ````
/// fence: an odd number of fence markers before it.
#[must_use]
pub fn in_code_fence(before_cursor: &str) -> bool {
    before_cursor.matches("```").count() % 2 == 1
}

/// The binding of `press` in a composer in `ctx`. Only a focused editor gets custom keys;
/// everything not listed is the editor's default.
#[must_use]
pub fn binding(press: KeyPress, ctx: &KeyContext) -> Option<Binding<Message>> {
    if !matches!(press.status, text_editor::Status::Focused { .. }) {
        return Binding::from_key_press(press);
    }
    let modifiers = press.modifiers;
    let custom = |key: Key| Some(Binding::Custom(Message::Key(key)));
    let plain = !modifiers.shift() && !modifiers.control() && !modifiers.alt() && !modifiers.logo();
    // Ctrl+Backspace / Ctrl+Delete (Option on macOS) delete by words (#617); iced's editor
    // deletes one character. The physical key too, in case a layout names it otherwise.
    if modifiers.jump() && !modifiers.logo() {
        let is = |named: key::Named, code: key::Code| {
            press.key == KeyboardKey::Named(named)
                || press.physical_key == key::Physical::Code(code)
        };
        if is(key::Named::Backspace, key::Code::Backspace) {
            return custom(Key::DeleteWordBackward);
        }
        if is(key::Named::Delete, key::Code::Delete) {
            return custom(Key::DeleteWordForward);
        }
    }
    // Whatever iced's editor pastes on (Ctrl+V; Shift+Insert, `third_party/iced_widget`)
    // attaches a clipboard image or pastes the text in the composer; the inline edit box
    // pastes text only, as the editor does.
    if !ctx.inline_edit
        && matches!(
            Binding::<Message>::from_key_press(press.clone()),
            Some(Binding::Paste)
        )
    {
        return custom(Key::Paste);
    }
    match press.key.as_ref() {
        KeyboardKey::Named(key::Named::Enter) => {
            if ctx.popup_open && !modifiers.shift() {
                custom(Key::PopupSelect)
            } else if modifiers.shift() || (ctx.in_fence && !modifiers.control()) {
                Some(Binding::Enter)
            } else {
                custom(Key::Send)
            }
        }
        KeyboardKey::Named(key::Named::Tab) if ctx.popup_open && plain => custom(Key::PopupSelect),
        KeyboardKey::Named(key::Named::ArrowUp) if ctx.popup_open && plain => custom(Key::PopupUp),
        KeyboardKey::Named(key::Named::ArrowDown) if ctx.popup_open && plain => {
            custom(Key::PopupDown)
        }
        KeyboardKey::Named(key::Named::ArrowUp) if ctx.empty && !ctx.inline_edit && plain => {
            custom(Key::EditLast)
        }
        KeyboardKey::Named(key::Named::Escape) => custom(Key::Escape),
        KeyboardKey::Character(c) if modifiers.command() && !modifiers.alt() => {
            let wrap = match (c.to_ascii_lowercase().as_str(), modifiers.shift()) {
                ("b", false) => Some(Wrap::Bold),
                // From the composer with nothing typed, the original's inbox keybind takes
                // Ctrl+I before the text area (#641); the inline edit box keeps it.
                ("i", false) if !ctx.blank || ctx.inline_edit => Some(Wrap::Italic),
                ("s", true) => Some(Wrap::Strikethrough),
                _ => None,
            };
            match wrap {
                Some(wrap) => custom(Key::Wrap(wrap)),
                // A Ctrl chord never types (Ctrl+1 … Ctrl+9, Ctrl+, are the window's
                // keybinds, Daily use 35). Ctrl+U is the member list's, as in the
                // original, whose keybind takes it before the text area (#642).
                None => Binding::from_key_press(press)
                    .filter(|binding| !matches!(binding, Binding::Insert(_))),
            }
        }
        KeyboardKey::Named(key::Named::ArrowUp) if plain => Some(Binding::Move(Motion::Up)),
        _ => Binding::from_key_press(press),
    }
}

/// What highlights a text area: the highlighter's settings and how a highlight is drawn.
pub type Highlight<H> = (
    <H as iced::advanced::text::Highlighter>::Settings,
    fn(
        &<H as iced::advanced::text::Highlighter>::Highlight,
        &Theme,
    ) -> iced::advanced::text::highlighter::Format<Font>,
);

/// The text area of a composer with `id`: `content`, highlighted by `H` with `settings`, keys
/// bound for `ctx`. `read_only` (no permission to send) takes no input. Its placeholder is
/// drawn over it by [`with_placeholder`].
pub fn text_area<'a, H: iced::advanced::text::Highlighter>(
    id: &'static str,
    content: &'a Content,
    ctx: KeyContext,
    read_only: bool,
    highlight: Highlight<H>,
) -> TextEditor<'a, H, Message, Theme> {
    let editor = iced::widget::text_editor(content)
        .id(id)
        .key_binding(move |press| binding(press, &ctx))
        .font(FONT_SANS)
        .size(TEXT_SIZE)
        .line_height(LineHeight::Absolute(Pixels(
            DARK.layout.message_line_height,
        )))
        .padding([PADDING_Y, 0.0])
        .style(|theme: &Theme, status| text_editor::Style {
            // The rounded box around the editor is the composer's.
            background: Color::TRANSPARENT.into(),
            border: border::width(0),
            ..palette::text_editor::default(theme, status)
        });
    let editor = if read_only {
        editor
    } else {
        editor.on_action(Message::Edit)
    };
    let (settings, to_format) = highlight;
    editor.highlight_with::<H>(settings, to_format)
}

/// `area` (a [`text_area`] of `content`) with `placeholder` over it while `content` is empty:
/// on one line, cut with an ellipsis when wider than the box (#419; the original's
/// placeholder is `white-space: nowrap; overflow: hidden; text-overflow: ellipsis`,
/// `ChannelTextarea.module.css`). iced's own placeholder wraps, and the one-line box clipped
/// it to its first line. The placeholder takes no input: a press goes to the text area. Its
/// emoji ("Message #💬 general") are drawn as images from `images` (#655): a text input holds
/// no images, so the placeholder is this overlay, not the input's own.
pub fn with_placeholder<'a, M: 'a>(
    area: Element<'a, M>,
    content: &Content,
    placeholder: &str,
    images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, M> {
    // Always a stack, so the text area keeps its place in the widget tree (and with it the
    // keyboard focus) when the text empties or fills.
    if !content.is_empty() || placeholder.is_empty() {
        return stack![area, iced::widget::space()].into();
    }
    let line = emoji_text::name(placeholder, images)
        .size(TEXT_SIZE)
        .line_height(DARK.layout.message_line_height)
        .font(FONT_SANS)
        .width(Fill)
        .style(|theme: &Theme| iced::widget::text::Style {
            color: Some(
                palette::text_editor::default(theme, text_editor::Status::Active).placeholder,
            ),
        });
    let line = container(line).padding([PADDING_Y, 0.0]).width(Fill);
    stack![area, line].into()
}

/// The byte offset of the cursor of `content` in its text (lines joined with `\n`).
#[must_use]
pub fn cursor_offset(content: &Content) -> usize {
    let position = content.cursor().position;
    let mut offset = 0;
    let mut last_len = 0;
    for (index, line) in content.lines().enumerate() {
        if index == position.line {
            return offset + position.column.min(line.text.len());
        }
        offset += line.text.len() + 1;
        last_len = line.text.len() + 1;
    }
    offset.saturating_sub(last_len.min(1))
}

/// The cursor position of byte offset `offset` in `text`.
#[must_use]
pub fn position_of(text: &str, offset: usize) -> text_editor::Position {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let column = before.rfind('\n').map_or(offset, |at| offset - at - 1);
    text_editor::Position { line, column }
}

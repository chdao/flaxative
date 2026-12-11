//! The composer's text area: an iced `text_editor` with the original's key bindings
//! (`fork:fluxer_app/src/features/lexical/composer/ComposerEnter.ts`,
//! `ComposerMarkdownShortcuts.ts`; Text chat spec §3.2, §9.1).
//!
//! The text lives in an iced `text_editor::Content` owned by the caller. What a key does
//! depends on the composer around it ([`KeyContext`]: the autocomplete popup, an empty text,
//! a code fence before the cursor, a form field rather than a channel's composer), which the
//! caller works out when it draws; [`binding`] is the pure rule, [`text_area`] the widget, and
//! [`Mirror`] the view state that keeps the box and the store's text apart. The text's size,
//! line height and padding are a [`Metrics`] value: the chat's ([`Metrics::CHAT`]) or a form
//! field's ([`Metrics::FORM`], the bio editor, #1098 spec §3.1, §5.7). The rest of the
//! composer (status rail, reply bar, buttons, popup) is `screens::main::composer`.

use std::collections::VecDeque;
use std::sync::Arc;

use iced::keyboard::{Key as KeyboardKey, key};
use iced::widget::text::{LineHeight, Shaping, Wrapping};
use iced::widget::text_editor::{self, Binding, Content, Cursor, KeyPress, Motion, TextEditor};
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

/// The size of a text area's text and the room above and under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// The text's size.
    pub size: f32,
    /// One line's height, in pixels.
    pub line_height: f32,
    /// Above and under the text.
    pub padding_y: f32,
    /// The placeholder wraps (`white-space: normal`) rather than staying on one line cut
    /// with an ellipsis.
    pub wrap_placeholder: bool,
}

impl Metrics {
    /// The chat's composer: [`TEXT_SIZE`] on the message line height, [`PADDING_Y`], a
    /// one-line placeholder.
    pub const CHAT: Self = Self {
        size: TEXT_SIZE,
        line_height: DARK.layout.message_line_height,
        padding_y: PADDING_Y,
        wrap_placeholder: false,
    };
    /// A form field (the bio editor, `fork:fluxer_app/src/features/user/components/modals/
    /// tabs/my_profile_tab/BioEditor.module.css`): 0.875 rem on 1.25 rem lines, 10 px above
    /// and under, the placeholder wrapping (`--composer-placeholder-white-space: normal`).
    pub const FORM: Self = Self {
        size: 14.0,
        line_height: 20.0,
        padding_y: 10.0,
        wrap_placeholder: true,
    };

    /// [`text_area`] with these metrics.
    pub fn text_area<'a, H: iced::advanced::text::Highlighter>(
        self,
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
            .size(self.size)
            .line_height(LineHeight::Absolute(Pixels(self.line_height)))
            .padding([self.padding_y, 0.0])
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

    /// [`with_placeholder`] with these metrics: with [`Self::wrap_placeholder`] the
    /// placeholder wraps over as many lines as it needs (its emoji are the font's glyphs,
    /// as the text area's own are).
    pub fn with_placeholder<'a, M: 'a>(
        self,
        area: Element<'a, M>,
        content: &Content,
        placeholder: &str,
        images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
    ) -> Element<'a, M> {
        self.with_placeholder_at(area, content, placeholder, images, 1.0)
    }

    /// [`Self::with_placeholder`] with the placeholder at `alpha` of its colour's opacity: a
    /// dimmed form field's (a community without per-community profiles, #1098 spec §5.10).
    pub fn with_placeholder_at<'a, M: 'a>(
        self,
        area: Element<'a, M>,
        content: &Content,
        placeholder: &str,
        images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
        alpha: f32,
    ) -> Element<'a, M> {
        self.with_placeholder_marked(area, content, placeholder, images, alpha, None)
    }

    /// [`Self::with_placeholder_at`] with `marks` (the misspelled words' squiggles,
    /// `widgets::squiggles`) over the text while it is not empty: the layer goes where the
    /// placeholder goes, so the text area keeps its place in the widget tree.
    pub fn with_placeholder_marked<'a, M: 'a>(
        self,
        area: Element<'a, M>,
        content: &Content,
        placeholder: &str,
        images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
        alpha: f32,
        marks: Option<Element<'a, M>>,
    ) -> Element<'a, M> {
        // Always a stack, so the text area keeps its place in the widget tree (and with it the
        // keyboard focus) when the text empties or fills.
        if !content.is_empty() || placeholder.is_empty() {
            let over = marks.unwrap_or_else(|| iced::widget::space().into());
            return stack![area, over].into();
        }
        let color = move |theme: &Theme| {
            palette::text_editor::default(theme, text_editor::Status::Active)
                .placeholder
                .scale_alpha(alpha)
        };
        let line: Element<'a, M> = if self.wrap_placeholder {
            iced::widget::text(placeholder.to_owned())
                .size(self.size)
                .line_height(LineHeight::Absolute(Pixels(self.line_height)))
                .font(FONT_SANS)
                .shaping(Shaping::Advanced)
                .wrapping(Wrapping::WordOrGlyph)
                .width(Fill)
                .style(move |theme: &Theme| iced::widget::text::Style {
                    color: Some(color(theme)),
                })
                .into()
        } else {
            emoji_text::name(placeholder, images)
                .size(self.size)
                .line_height(self.line_height)
                .font(FONT_SANS)
                .width(Fill)
                .style(move |theme: &Theme| iced::widget::text::Style {
                    color: Some(color(theme)),
                })
                .into()
        };
        let line = container(line).padding([self.padding_y, 0.0]).width(Fill);
        stack![area, line].into()
    }
}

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
    /// A right press (`screens::main::composer::context_menu::right_press`): the pointer at
    /// `anchor` in the window, at `at` in the text (relative to its top left, as the editor
    /// takes a click). The text boxes' context menu opens there (i18n spec §8.6).
    Menu {
        anchor: iced::Point,
        at: iced::Point,
    },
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
    /// Ctrl+U in a form field ([`KeyContext::form`]); no key in a channel's composer, where
    /// Ctrl+U is the member list's, as in the original (#642).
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
    /// This is a form field (the bio, #1098 spec §5.7), not a channel's composer: Enter is a
    /// new line and nothing sends, Up is the editor's, Ctrl+U underlines, Ctrl+I wraps even
    /// in a blank field, a paste is the editor's (text, never an image).
    pub form: bool,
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
        && !ctx.form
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
            } else if ctx.form || modifiers.shift() || (ctx.in_fence && !modifiers.control()) {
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
        KeyboardKey::Named(key::Named::ArrowUp)
            if ctx.empty && !ctx.inline_edit && !ctx.form && plain =>
        {
            custom(Key::EditLast)
        }
        KeyboardKey::Named(key::Named::Escape) => custom(Key::Escape),
        KeyboardKey::Character(c) if modifiers.command() && !modifiers.alt() => {
            let wrap = match (c.to_ascii_lowercase().as_str(), modifiers.shift()) {
                ("b", false) => Some(Wrap::Bold),
                // From the composer with nothing typed, the original's inbox keybind takes
                // Ctrl+I before the text area (#641); the inline edit box keeps it.
                ("i", false) if !ctx.blank || ctx.inline_edit || ctx.form => Some(Wrap::Italic),
                // A form field has no member list to open (#1098 spec §5.7).
                ("u", false) if ctx.form => Some(Wrap::Underline),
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
/// bound for `ctx`, in the chat's [`Metrics::CHAT`] (a form field's is
/// [`Metrics::text_area`] of [`Metrics::FORM`]). `read_only` (no permission to send) takes no
/// input. Its placeholder is drawn over it by [`with_placeholder`].
pub fn text_area<'a, H: iced::advanced::text::Highlighter>(
    id: &'static str,
    content: &'a Content,
    ctx: KeyContext,
    read_only: bool,
    highlight: Highlight<H>,
) -> TextEditor<'a, H, Message, Theme> {
    Metrics::CHAT.text_area(id, content, ctx, read_only, highlight)
}

/// `area` (a [`text_area`] of `content`) with `placeholder` over it while `content` is empty:
/// on one line, cut with an ellipsis when wider than the box (#419; the original's
/// placeholder is `white-space: nowrap; overflow: hidden; text-overflow: ellipsis`,
/// `ChannelTextarea.module.css`). iced's own placeholder wraps, and the one-line box clipped
/// it to its first line. The placeholder takes no input: a press goes to the text area. Its
/// emoji ("Message #💬 general") are drawn as images from `images` (#655): a text input holds
/// no images, so the placeholder is this overlay, not the input's own. In the chat's
/// [`Metrics::CHAT`]; a form field's is [`Metrics::with_placeholder`].
pub fn with_placeholder<'a, M: 'a>(
    area: Element<'a, M>,
    content: &Content,
    placeholder: &str,
    images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, M> {
    Metrics::CHAT.with_placeholder(area, content, placeholder, images)
}

/// A text box's text and what the store last said about it: the view state of a text area
/// whose text the store owns (the composer's boxes, a form's rich field). A change the store
/// makes itself (a pick, a send, a cut) reaches the box on the next [`sync`](Self::sync),
/// while the store's texts that only echo what was typed are recognised and leave the box
/// alone, so a snapshot that arrives late never takes keystrokes back. Its `Debug` shows
/// lengths, never the text (a bio's privacy, #1098 spec §7).
#[derive(Clone, Default)]
pub struct Mirror {
    editor: Content,
    /// The store's text at the last sync.
    seen: String,
    /// Texts sent to the store whose echo has not been seen yet.
    sent: VecDeque<String>,
    /// The last `(text, cursor)` the store was told.
    told: (String, usize),
    /// An action that changes the text in the store (a send, a pick) was sent: the next
    /// text of the store that differs is that change.
    expecting: bool,
    /// The misspelled words of the text and when to check it again (i18n spec §8.5).
    marks: crate::spell::Marks,
}

impl std::fmt::Debug for Mirror {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Mirror({} bytes, {} unechoed, expecting: {}, {:?})",
            self.text().len(),
            self.sent.len(),
            self.expecting,
            self.marks
        )
    }
}

impl Mirror {
    /// A box holding `text` with the cursor at byte `cursor`, as the store has it.
    #[must_use]
    pub fn new(text: &str, cursor: usize) -> Self {
        let mut mirror = Self {
            editor: Content::with_text(text),
            seen: text.to_owned(),
            sent: VecDeque::new(),
            told: (text.to_owned(), cursor),
            expecting: false,
            marks: crate::spell::Marks::default(),
        };
        mirror.move_cursor(cursor);
        mirror
    }

    /// The text box's content, for [`text_area`].
    #[must_use]
    pub fn content(&self) -> &Content {
        &self.editor
    }

    /// The box's text (lines joined with `\n`).
    #[must_use]
    pub fn text(&self) -> String {
        self.editor.text().replace("\r\n", "\n")
    }

    /// Puts the cursor at byte `cursor`, with no selection.
    pub fn move_cursor(&mut self, cursor: usize) {
        let text = self.text();
        self.editor.move_to(Cursor {
            position: position_of(&text, cursor),
            selection: None,
        });
    }

    /// Takes the store's `text` (and `cursor`) in, unless it is an echo of what was typed.
    pub fn sync(&mut self, text: &str, cursor: usize) {
        let local = self.text();
        if text == local {
            self.sent.clear();
        } else if self.expecting || text != self.seen && !self.sent.iter().any(|sent| sent == text)
        {
            // The box's marks follow the store's change, as they follow an edit.
            let mut marks = std::mem::take(&mut self.marks);
            marks.replaced(&local, text);
            *self = Self::new(text, cursor);
            self.marks = marks;
            return;
        } else if let Some(at) = self.sent.iter().position(|sent| sent == text) {
            self.sent.drain(..=at);
        }
        text.clone_into(&mut self.seen);
    }

    /// The store is about to change the text itself: what was typed is all in.
    pub fn expect_change(&mut self) {
        self.sent.clear();
        self.expecting = true;
    }

    /// Applies `action`; `Some((text, cursor))` when the store has to hear of it.
    pub fn perform(&mut self, action: text_editor::Action) -> Option<(String, usize)> {
        self.editor.perform(action);
        self.changed()
    }

    fn changed(&mut self) -> Option<(String, usize)> {
        let now = (self.text(), cursor_offset(&self.editor));
        if now == self.told {
            return None;
        }
        if now.0 == self.told.0 {
            self.marks.moved();
        } else {
            self.marks.edited(&self.told.0, &now.0);
            self.sent.push_back(now.0.clone());
            // Typing after a send that the store refused: the store's text is this again.
            self.expecting = false;
        }
        self.told.clone_from(&now);
        Some(now)
    }

    /// Wraps the selection in `wrap`'s markers; with nothing selected, puts the cursor
    /// between a pair of them.
    pub fn wrap(&mut self, wrap: Wrap) -> Option<(String, usize)> {
        match self
            .editor
            .selection()
            .filter(|selection| !selection.is_empty())
        {
            Some(selection) => self.paste(&wrap.apply(&selection)),
            None => {
                self.paste(&wrap.apply(""));
                for _ in 0..wrap.marker().len() {
                    self.editor
                        .perform(text_editor::Action::Move(text_editor::Motion::Left));
                }
                self.changed()
            }
        }
    }

    /// Ctrl+Backspace (Ctrl+Delete with `forward`): the selection goes, or with none the
    /// text from the cursor to the word boundary Ctrl+Left (Ctrl+Right) moves to, as the
    /// original's `<textarea>` deletes by words (#617).
    pub fn delete_word(&mut self, forward: bool) -> Option<(String, usize)> {
        let (motion, edit) = if forward {
            (text_editor::Motion::WordRight, text_editor::Edit::Delete)
        } else {
            (text_editor::Motion::WordLeft, text_editor::Edit::Backspace)
        };
        if self
            .editor
            .selection()
            .is_none_or(|selection| selection.is_empty())
        {
            self.editor.perform(text_editor::Action::Select(motion));
        }
        self.perform(text_editor::Action::Edit(edit))
    }

    /// Pastes `text` over the selection, or at the cursor.
    pub fn paste(&mut self, text: &str) -> Option<(String, usize)> {
        self.perform(text_editor::Action::Edit(text_editor::Edit::Paste(
            Arc::new(text.to_owned()),
        )))
    }

    /// A right press at `at` (relative to the text's top left): the cursor goes where the
    /// editor puts it for a click, unless the press is inside the selection, which stays.
    /// Returns the byte offset under the pointer and what the store has to hear.
    pub fn right_click(&mut self, at: iced::Point) -> (usize, Option<(String, usize)>) {
        let before = self.editor.cursor();
        let selection = self.selection_range();
        self.editor.perform(text_editor::Action::Click(at));
        let offset = self.cursor();
        if selection.is_some_and(|range| range.start <= offset && offset <= range.end) {
            self.editor.move_to(before);
        }
        (offset, self.changed())
    }

    /// The selection, as byte offsets into [`Self::text`]; `None` without one.
    #[must_use]
    pub fn selection_range(&self) -> Option<std::ops::Range<usize>> {
        let cursor = self.editor.cursor();
        let other = cursor.selection?;
        let text = self.text();
        let (a, b) = (offset_of(&text, cursor.position), offset_of(&text, other));
        (a != b).then(|| a.min(b)..a.max(b))
    }

    /// The selected text, if any.
    #[must_use]
    pub fn selected(&self) -> Option<String> {
        let range = self.selection_range()?;
        self.text().get(range).map(str::to_owned)
    }

    /// Replaces the bytes `range` of the text with `with`, the cursor after it.
    pub fn replace(
        &mut self,
        range: std::ops::Range<usize>,
        with: &str,
    ) -> Option<(String, usize)> {
        let text = self.text();
        text.get(range.clone())?;
        self.editor.move_to(Cursor {
            position: position_of(&text, range.end),
            selection: (range.start != range.end).then(|| position_of(&text, range.start)),
        });
        self.paste(with)
    }

    /// Deletes the selection; `None` (and nothing deleted) without one.
    pub fn delete_selection(&mut self) -> Option<(String, usize)> {
        self.selection_range()?;
        self.perform(text_editor::Action::Edit(text_editor::Edit::Delete))
    }

    /// Selects the whole text.
    pub fn select_all(&mut self) -> Option<(String, usize)> {
        self.perform(text_editor::Action::SelectAll)
    }

    /// The misspelled words of the text and when to check it again.
    #[must_use]
    pub fn marks(&self) -> &crate::spell::Marks {
        &self.marks
    }

    /// [`Self::marks`], to poll them and take an answer in.
    pub fn marks_mut(&mut self) -> &mut crate::spell::Marks {
        &mut self.marks
    }

    /// The byte offset of the cursor in [`Self::text`].
    #[must_use]
    pub fn cursor(&self) -> usize {
        cursor_offset(&self.editor)
    }

    /// What the keys depend on that the box knows (empty, blank, in a fence); the caller
    /// adds the rest (the popup, the inline edit box, a form).
    #[must_use]
    pub fn key_context(&self) -> KeyContext {
        let text = self.text();
        let cursor = cursor_offset(&self.editor).min(text.len());
        let mut at = cursor;
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        KeyContext {
            empty: text.is_empty(),
            blank: text.trim().is_empty(),
            in_fence: in_code_fence(&text[..at]),
            ..KeyContext::default()
        }
    }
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

/// The byte offset in `text` of the cursor position `position`.
#[must_use]
pub fn offset_of(text: &str, position: text_editor::Position) -> usize {
    let mut offset = 0;
    for (index, line) in text.split('\n').enumerate() {
        if index == position.line {
            let mut column = position.column.min(line.len());
            while !line.is_char_boundary(column) {
                column -= 1;
            }
            return offset + column;
        }
        offset += line.len() + 1;
    }
    text.len()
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

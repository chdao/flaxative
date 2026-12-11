//! The text boxes' context menu (i18n spec §8.6; the original's
//! `channel/components/textarea/TextareaContextMenu.tsx`): a right-click in the composer or the
//! inline edit box opens it at the pointer.
//!
//! From the top: on a misspelled word, up to [`SHOWN_SUGGESTIONS`] corrections (a click
//! replaces the word and leaves the cursor after it) and "Add to dictionary", or on a word of
//! the personal dictionary "Remove from dictionary"; "Cut", "Copy", "Paste", "Select all"
//! (cut and copy need a selection); then the "Spellcheck" submenu: "Enabled", "Detect while
//! typing", the languages picked and those whose dictionary is here without a download (while
//! detection is off), and "{productName} spellcheck settings…", which opens Settings →
//! Language.
//!
//! Suggesting takes up to a second (i18n Task 29), so the menu opens at once with the
//! dictionary row and a row of dots where the corrections go; the shell asks the `Speller`
//! (`SpellRequest::Suggest`) and the corrections take the dots' place when they come. The
//! three engines, "Undo", "Redo" and "Show send button" are not drawn (spec §8.6, §13).
//!
//! The context menu widget has no submenu in a submenu, so the languages are the Spellcheck
//! submenu's own rows under a "Languages" heading rather than a third card.
//!
//! What the menu shows is [`rows`] (a list the tests read); [`menu`] draws it. The right-click
//! itself is [`right_press`]: it reports where the pointer is in the window (the menu's place)
//! and where in the text (the editor's click), and the composer moves the cursor there unless
//! the click is inside the selection.

use std::ops::Range;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::prefs::SpellcheckPrefs;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::widget::{container, row, text};
use iced::{Element as IcedElement, Event, Length, Point, Rectangle, Size, Vector, border, mouse};

use super::SpellBox;
use crate::Element;
use crate::spell::{DictionaryState, DictionaryStatus};
use crate::theme::Theme;
use crate::theme::icons::IconName;
use crate::widgets::context_menu::{ITEM_HEIGHT, Item, Menu};

/// `ADD_TO_DICTIONARY_DESCRIPTOR`.
pub const ADD_TO_DICTIONARY: &str = msg!("Add to dictionary");
/// `REMOVE_FROM_DICTIONARY_DESCRIPTOR`.
pub const REMOVE_FROM_DICTIONARY: &str = msg!("Remove from dictionary");
/// `CUT_DESCRIPTOR`.
pub const CUT: &str = msg!("Cut");
/// `COPY_DESCRIPTOR`.
pub const COPY: &str = msg!("Copy");
/// `PASTE_DESCRIPTOR`.
pub const PASTE: &str = msg!("Paste");
/// `SELECT_ALL_DESCRIPTOR`.
pub const SELECT_ALL: &str = msg!("Select all");
/// `SPELLCHECK_DESCRIPTOR`: the submenu.
pub const SPELLCHECK: &str = msg!("Spellcheck");
/// `ENABLED_DESCRIPTOR`.
pub const ENABLED: &str = msg!("Enabled");
/// `AUTO_DETECT_LANGUAGE_DESCRIPTOR`.
pub const DETECT_WHILE_TYPING: &str = msg!("Detect while typing");
/// `LANGUAGES_DESCRIPTOR`.
pub const LANGUAGES: &str = msg!("Languages");
/// `SPELLCHECK_SETTINGS_DESCRIPTOR`, with `{productName}`.
pub const SPELLCHECK_SETTINGS: &str = msg!("{productName} spellcheck settings…");

/// How many corrections the menu shows (`suggestions.slice(0, 6)`).
pub const SHOWN_SUGGESTIONS: usize = 6;
/// The "Languages" heading of the Spellcheck submenu.
const HEADING_HEIGHT: f32 = 26.0;
/// `.item`'s inline padding, for the heading and the dots.
const ROW_PADDING_X: f32 = 9.0;

/// "{productName} spellcheck settings…" with the product's name.
#[must_use]
pub fn spellcheck_settings() -> String {
    tf!(
        SPELLCHECK_SETTINGS,
        productName = flaxative_core::selectors::profile::PRODUCT_NAME
    )
}

/// What kind of word the pointer was on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordKind {
    /// Marked misspelled: corrections and "Add to dictionary".
    Misspelled,
    /// In the personal dictionary: "Remove from dictionary".
    Personal,
}

/// The word the menu is about: where it is in the text, the word, and what kind.
#[derive(Clone, PartialEq, Eq)]
pub struct Word {
    pub range: Range<usize>,
    pub text: String,
    pub kind: WordKind,
}

impl std::fmt::Debug for Word {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Word({:?}, {:?})", self.range, self.kind)
    }
}

/// The corrections of a misspelled word. Its `Debug` shows how many, never the words.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum Suggestions {
    /// Not asked for yet: the shell asks on its next pass (`SpellRequest::Suggest`).
    #[default]
    Wanted,
    /// Asked; the menu shows its dots.
    Asked,
    /// The `Speller`'s answer, best first.
    Ready(Vec<String>),
}

impl std::fmt::Debug for Suggestions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Wanted => f.write_str("Wanted"),
            Self::Asked => f.write_str("Asked"),
            Self::Ready(words) => write!(f, "Ready({} words)", words.len()),
        }
    }
}

/// The open menu: what it is about and what it shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    /// The text box it was opened in.
    pub target: SpellBox,
    /// Where the pointer was, in window coordinates.
    pub anchor: Point,
    /// The text's revision when it opened: a correction is for that text only.
    pub revision: u64,
    /// The word under the pointer, when it is misspelled or a personal one.
    pub word: Option<Word>,
    pub suggestions: Suggestions,
    /// Text is selected: "Cut" and "Copy" do something.
    pub selection: bool,
    /// The box is empty: "Select all" does nothing.
    pub empty: bool,
    /// The box takes no input (no permission to send): "Cut" and "Paste" do nothing.
    pub read_only: bool,
    /// The "Spellcheck" submenu is open.
    pub spellcheck_open: bool,
    /// The dictionaries and where they stand, from the `Speller` (`None` until the shell has
    /// asked it).
    pub dictionaries: Option<Vec<DictionaryStatus>>,
}

/// What a row of the menu does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// The correction at this index replaces the word.
    Suggestion(usize),
    AddWord,
    RemoveWord,
    Cut,
    Copy,
    Paste,
    SelectAll,
    /// "Enabled" of the Spellcheck submenu.
    ToggleEnabled,
    /// "Detect while typing".
    ToggleDetect,
    /// A language of the submenu, by tag.
    ToggleLanguage(String),
    /// "{productName} spellcheck settings…".
    Settings,
    /// Open (`true`) or close the Spellcheck submenu.
    Submenu(bool),
    /// A click outside the menu, or Escape.
    Close,
}

/// A row of the menu, as [`rows`] lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// The corrections are on their way: a row of dots.
    Loading,
    /// A correction.
    Suggestion(String),
    AddToDictionary,
    RemoveFromDictionary,
    Separator,
    Cut {
        enabled: bool,
    },
    Copy {
        enabled: bool,
    },
    Paste {
        enabled: bool,
    },
    SelectAll {
        enabled: bool,
    },
    /// The Spellcheck submenu and its rows.
    Spellcheck(Vec<SubRow>),
}

/// A row of the Spellcheck submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubRow {
    Enabled(bool),
    DetectWhileTyping(bool),
    Separator,
    /// The heading over the languages.
    Languages,
    /// A language: its tag, "{native name} ({tag})", and whether it is picked.
    Language {
        tag: String,
        label: String,
        checked: bool,
    },
    Settings,
}

/// The rows of `open`, with the account's spellcheck preferences `prefs`.
#[must_use]
pub fn rows(open: &Open, prefs: &SpellcheckPrefs) -> Vec<Row> {
    let mut rows = Vec::new();
    match open.word.as_ref().filter(|_| prefs.enabled) {
        Some(Word {
            kind: WordKind::Misspelled,
            ..
        }) => {
            match &open.suggestions {
                Suggestions::Wanted | Suggestions::Asked => rows.push(Row::Loading),
                Suggestions::Ready(words) => rows.extend(
                    words
                        .iter()
                        .take(SHOWN_SUGGESTIONS)
                        .cloned()
                        .map(Row::Suggestion),
                ),
            }
            rows.push(Row::AddToDictionary);
            rows.push(Row::Separator);
        }
        Some(Word {
            kind: WordKind::Personal,
            ..
        }) => {
            rows.push(Row::RemoveFromDictionary);
            rows.push(Row::Separator);
        }
        None => {}
    }
    rows.extend([
        Row::Cut {
            enabled: open.selection && !open.read_only,
        },
        Row::Copy {
            enabled: open.selection,
        },
        Row::Paste {
            enabled: !open.read_only,
        },
        Row::SelectAll {
            enabled: !open.empty,
        },
        Row::Separator,
        Row::Spellcheck(spellcheck_rows(prefs, open.dictionaries.as_deref())),
    ]);
    rows
}

/// The Spellcheck submenu (`SpellcheckSubmenu`): "Enabled"; while on, "Detect while typing" and,
/// while detection is off, the languages; then the settings row.
fn spellcheck_rows(
    prefs: &SpellcheckPrefs,
    dictionaries: Option<&[DictionaryStatus]>,
) -> Vec<SubRow> {
    let mut rows = vec![SubRow::Enabled(prefs.enabled)];
    if prefs.enabled {
        rows.push(SubRow::Separator);
        rows.push(SubRow::DetectWhileTyping(prefs.auto_detect));
        let languages = languages(prefs, dictionaries.unwrap_or_default());
        if !prefs.auto_detect && !languages.is_empty() {
            rows.push(SubRow::Languages);
            rows.extend(languages);
        }
    }
    rows.push(SubRow::Separator);
    rows.push(SubRow::Settings);
    rows
}

/// The languages the submenu offers, in the dictionary table's order: those picked, and those
/// whose dictionary is here without a download (bundled, the system's or downloaded).
fn languages(prefs: &SpellcheckPrefs, dictionaries: &[DictionaryStatus]) -> Vec<SubRow> {
    let picked = |tag: &str| {
        prefs
            .languages
            .iter()
            .any(|picked| picked.eq_ignore_ascii_case(tag))
    };
    let here = |tag: &str| {
        dictionaries.iter().any(|status| {
            status.tag.eq_ignore_ascii_case(tag)
                && matches!(
                    status.state,
                    DictionaryState::Bundled | DictionaryState::Installed | DictionaryState::Ready
                )
        })
    };
    let mut rows: Vec<SubRow> = flaxative_spell::LANGUAGES
        .iter()
        .filter(|language| picked(language.tag) || here(language.tag))
        .map(|language| SubRow::Language {
            tag: language.tag.to_owned(),
            label: format!("{} ({})", language.native_name, language.tag),
            checked: picked(language.tag),
        })
        .collect();
    // A picked tag the table does not know (written by another client) can still be unpicked.
    for tag in &prefs.languages {
        if flaxative_spell::language_for(tag).is_none() {
            rows.push(SubRow::Language {
                tag: tag.clone(),
                label: tag.clone(),
                checked: true,
            });
        }
    }
    rows
}

/// The word of `text` around byte `offset`: letters, digits and the apostrophes and hyphens
/// inside them. `None` off a word.
#[must_use]
pub fn word_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let inner = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '’' | '-');
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| inner(*c))
        .last()
        .map_or(offset, |(at, _)| at);
    let end = text[offset..]
        .char_indices()
        .find(|(_, c)| !inner(*c))
        .map_or(text.len(), |(at, _)| offset + at);
    // Apostrophes and hyphens only count between letters.
    let edge = |c: char| matches!(c, '\'' | '’' | '-');
    let word = text[start..end].trim_matches(edge);
    if word.is_empty() {
        return None;
    }
    let start = start + text[start..end].find(word).unwrap_or(0);
    Some(start..start + word.len())
}

/// The word the menu is about, with the pointer at byte `offset` of `text`: a misspelled one
/// (one of `marks`, the box's misspelled words) or one of the personal dictionary of `prefs`.
/// None while spellcheck is off.
#[must_use]
pub fn word(
    text: &str,
    offset: usize,
    marks: &[Range<usize>],
    prefs: &SpellcheckPrefs,
) -> Option<Word> {
    if !prefs.enabled {
        return None;
    }
    if let Some(range) = marks
        .iter()
        .find(|range| range.start <= offset && offset <= range.end)
        .filter(|range| text.get((*range).clone()).is_some())
    {
        return Some(Word {
            range: range.clone(),
            text: text[range.clone()].to_owned(),
            kind: WordKind::Misspelled,
        });
    }
    let range = word_at(text, offset)?;
    let word = &text[range.clone()];
    prefs
        .personal_dictionary
        .iter()
        .any(|personal| personal == word)
        .then(|| Word {
            range,
            text: word.to_owned(),
            kind: WordKind::Personal,
        })
}

/// The menu of `open` (its rows as [`rows`] lists them); `on` makes its actions the caller's
/// messages.
pub fn menu<'a, M: Clone + 'a>(
    open: &Open,
    prefs: &SpellcheckPrefs,
    on: impl Fn(Action) -> M + Clone + 'a,
) -> Menu<'a, M> {
    let rows = rows(open, prefs);
    let mut spellcheck = None;
    let mut suggestion = 0;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let action =
            |label: &str, action: Action, enabled: bool, icon: Option<IconName>| Item::Action {
                label: label.to_owned(),
                on_press: on(action),
                danger: false,
                hint: None,
                disabled: !enabled,
                icon,
            };
        items.push(match row {
            Row::Loading => Item::Custom {
                content: dots(),
                height: ITEM_HEIGHT,
            },
            Row::Suggestion(word) => {
                let item = action(&word, Action::Suggestion(suggestion), true, None);
                suggestion += 1;
                item
            }
            Row::AddToDictionary => action(t(ADD_TO_DICTIONARY), Action::AddWord, true, None),
            Row::RemoveFromDictionary => {
                action(t(REMOVE_FROM_DICTIONARY), Action::RemoveWord, true, None)
            }
            Row::Separator => Item::Separator,
            Row::Cut { enabled } => action(t(CUT), Action::Cut, enabled, Some(IconName::Scissors)),
            Row::Copy { enabled } => action(t(COPY), Action::Copy, enabled, Some(IconName::Copy)),
            Row::Paste { enabled } => action(
                t(PASTE),
                Action::Paste,
                enabled,
                Some(IconName::ClipboardText),
            ),
            Row::SelectAll { enabled } => action(
                t(SELECT_ALL),
                Action::SelectAll,
                enabled,
                Some(IconName::Selection),
            ),
            Row::Spellcheck(rows) => {
                spellcheck = Some(items.len());
                Item::Submenu {
                    label: t(SPELLCHECK).to_owned(),
                    items: rows.into_iter().map(|row| sub_item(row, &on)).collect(),
                    on_press: None,
                }
            }
        });
    }
    let on_submenu = on.clone();
    Menu {
        items,
        anchor: open.anchor,
        open_submenu: spellcheck.filter(|_| open.spellcheck_open),
        on_submenu: Box::new(move |index| on_submenu(Action::Submenu(index.is_some()))),
        on_close: on(Action::Close),
    }
}

fn sub_item<'a, M: Clone + 'a>(row: SubRow, on: &impl Fn(Action) -> M) -> Item<'a, M> {
    match row {
        SubRow::Enabled(checked) => Item::Toggle {
            label: t(ENABLED).to_owned(),
            checked,
            on_toggle: on(Action::ToggleEnabled),
        },
        SubRow::DetectWhileTyping(checked) => Item::Toggle {
            label: t(DETECT_WHILE_TYPING).to_owned(),
            checked,
            on_toggle: on(Action::ToggleDetect),
        },
        SubRow::Separator => Item::Separator,
        SubRow::Languages => {
            Item::Custom {
                content: container(text(t(LANGUAGES)).size(12.0).style(|theme: &Theme| {
                    text::Style {
                        color: Some(theme.colors().text_tertiary),
                    }
                }))
                .padding([0.0, ROW_PADDING_X])
                .height(HEADING_HEIGHT)
                .align_y(iced::Center)
                .into(),
                height: HEADING_HEIGHT,
            }
        }
        SubRow::Language {
            tag,
            label,
            checked,
        } => Item::Toggle {
            label,
            checked,
            on_toggle: on(Action::ToggleLanguage(tag)),
        },
        SubRow::Settings => Item::Action {
            label: spellcheck_settings(),
            on_press: on(Action::Settings),
            danger: false,
            hint: None,
            disabled: false,
            icon: None,
        },
    }
}

/// The corrections' place while they are on their way: three still dots, as the client's
/// other waiting rows (`Spinner`).
fn dots<'a, M: 'a>() -> Element<'a, M> {
    let dot = || {
        container(iced::widget::space())
            .width(6.0)
            .height(6.0)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().text_secondary.scale_alpha(0.5).into()),
                border: border::rounded(3.0),
                ..container::Style::default()
            })
    };
    container(row![dot(), dot(), dot()].spacing(3.0))
        .padding([0.0, ROW_PADDING_X])
        .height(ITEM_HEIGHT)
        .align_y(iced::Center)
        .into()
}

/// `area` (a text box `padding_y` above and under its text) reporting a right press: where the
/// pointer is in the window (`anchor`, where the menu opens) and where in the text (`at`,
/// relative to the text's top left, as the editor takes a click). Inside the message list (the
/// inline edit box) the layout and the cursor iced hands down are in the list's coordinates;
/// the pointer's window position comes with every move, so the difference is added back, as
/// `message_actions::row_input` does.
pub fn right_press<'a, M: 'a>(
    area: Element<'a, M>,
    padding_y: f32,
    on_press: impl Fn(Point, Point) -> M + 'a,
) -> Element<'a, M> {
    IcedElement::new(RightPress {
        content: area,
        padding_y,
        on_press: Box::new(on_press),
    })
}

struct RightPress<'a, M> {
    content: Element<'a, M>,
    padding_y: f32,
    on_press: Box<dyn Fn(Point, Point) -> M + 'a>,
}

/// Window position minus the position iced reports, from the last pointer move.
#[derive(Default)]
struct Offset(Vector);

impl<M> Widget<M, Theme, iced::Renderer> for RightPress<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Offset>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Offset::default())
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
        shell: &mut Shell<'_, M>,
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
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event
            && let Some(local) = cursor.position()
        {
            let offset: &mut Offset = tree.state.downcast_mut();
            offset.0 = *position - local;
        }
        if shell.is_event_captured() {
            return;
        }
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && let Some(position) = cursor.position_over(layout.bounds())
        {
            let offset: &Offset = tree.state.downcast_ref();
            let bounds = layout.bounds();
            let at = Point::new(
                position.x - bounds.x,
                position.y - bounds.y - self.padding_y,
            );
            shell.publish((self.on_press)(position + offset.0, at));
            shell.capture_event();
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
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

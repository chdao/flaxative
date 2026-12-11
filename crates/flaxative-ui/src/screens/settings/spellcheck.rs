//! Settings → Language → Spellcheck (i18n spec §8.7, §3.6; i18n plan Task 34): the original's
//! section (`T/LanguageTab.tsx:438-603`) under "Date format", without its "Spellcheck engine"
//! choice (one engine here, spec §8.2, deviation 5).
//!
//! ```text
//! Spellcheck
//! Enable spellcheck                                              [on]
//! Languages
//! Detect while typing                                            [off]
//! Pick one or more dictionaries. Words from any selected dictionary are accepted, …
//! [x] Беларуская        be   [ ] Български         bg   [ ] Català            ca
//! [x] Français          fr   [x] Deutsch           de   [ ] Ελληνικά          el
//!     Downloading… 42%           Couldn't download. Try again.
//! …
//! Personal dictionary
//! [ Add a word…                                      ] [ Add ]
//! ( Fluxer × ) ( flaxative × ) ( Hampus × )
//! ```
//!
//! The values are the account's (`flaxative_core::selectors::spellcheck`, block 101 of the
//! synced preferences), changed through [`SpellcheckAction`]s. "Languages" and "Personal
//! dictionary" are drawn only while spellcheck is on, the grid only while "Detect while
//! typing" is off. The grid lists the original's language tags (`flaxative_spell::LANGUAGES`,
//! 43: the plan's "44" counted the interface's languages) by native name and tag, three to a
//! row: the page's 740 px give the original's `repeat(auto-fill, minmax(13.75rem, 1fr))` three
//! columns. A tag whose dictionary is on the system is marked "Installed", one being
//! downloaded shows its percentage, one whose download failed "Couldn't download. Try again."
//! as a button.
//!
//! Where each dictionary stands is the [`Speller`](crate::spell::Speller)'s
//! ([`crate::spell::DictionaryStatus`]): the screen keeps the last answer in its [`State`].
//! The shell asks for it when the tab opens ([`opened`]), after a language is picked or a
//! download retried ([`Fetch::ensure`]: `Speller::ensure` first), and again every
//! [`POLL`] while one downloads and the tab is open; all of it through `iced::Task::perform`.
//! What is typed in "Add a word…" is the screen's too; its `Debug` shows no word.

use std::fmt;
use std::time::Duration;

use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::spellcheck::SpellcheckAction;
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::prefs::SpellcheckPrefs;
use iced::widget::text::Wrapping;
use iced::widget::{Column, Row, button, checkbox, column, container, row, space, svg, text};
use iced::{Center, Fill, Padding, Pixels};

use super::Outcome;
use crate::Element;
use crate::spell::{DictionaryState, DictionaryStatus};
use crate::theme::fonts::{FONT_SANS_ITALIC, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::form::{BODY_LINE_HEIGHT, BODY_SIZE, section, switch_row};
use crate::widgets::text_input::input;
use crate::widgets::tooltip::tooltip_for;

/// The section's title (`LanguageTab.tsx:442`, `<Trans>Spellcheck</Trans>`).
pub const SPELLCHECK: &str = msg!("Spellcheck");
/// `ENABLE_SPELLCHECK_DESCRIPTOR` (`LanguageTab.tsx:88-91`).
pub const ENABLE_SPELLCHECK: &str = msg!("Enable spellcheck");
/// `SPELLCHECK_LANGUAGES_DESCRIPTOR` (`LanguageTab.tsx:124-127`): the sub-section's title.
pub const LANGUAGES: &str = msg!("Languages");
/// `AUTO_DETECT_LANGUAGE_DESCRIPTOR` (`LanguageTab.tsx:128-132`).
pub const DETECT_WHILE_TYPING: &str = msg!("Detect while typing");
/// `PICK_ONE_OR_MORE_DICTIONARIES_DESCRIPTOR` (`LanguageTab.tsx:134-138`): above the grid.
pub const PICK_DICTIONARIES: &str = msg!(
    "Pick one or more dictionaries. Words from any selected dictionary are accepted, which is useful for multilingual chats."
);
/// `PERSONAL_DICTIONARY_DESCRIPTOR` (`SharedDescriptors.ts`): the sub-section's title.
pub const PERSONAL_DICTIONARY: &str = msg!("Personal dictionary");
/// `ADD_A_WORD_DESCRIPTOR` (`LanguageTab.tsx:139-142`): the field's placeholder.
pub const ADD_A_WORD: &str = msg!("Add a word…");
/// The button beside the field (`LanguageTab.tsx:578`, `<Trans>Add</Trans>`).
pub const ADD: &str = msg!("Add");
/// `REMOVE_FROM_DICTIONARY_DESCRIPTOR` (`LanguageTab.tsx:143-147`), with `word`: the
/// accessible name of a word's remove button, its tooltip here (iced has no accessible names).
pub const REMOVE_WORD: &str = msg!("Remove \"{word}\" from dictionary");
/// When the personal dictionary is empty (`LanguageTab.tsx:587`).
pub const NO_PERSONAL_WORDS: &str = msg!("No personal words yet.");
/// The client's own: a tag whose dictionary is on the system (Linux's `hunspell` and
/// `myspell` directories; spec §8.7).
pub const INSTALLED: &str = msg!("Installed");
/// The client's own: a tag whose dictionary is being downloaded, with `percent`.
pub const DOWNLOADING: &str = msg!("Downloading… {percent}%");
/// The client's own: a tag whose download failed; a click retries.
pub const DOWNLOAD_FAILED: &str = msg!("Couldn't download. Try again.");

/// How often the dictionaries' state is asked for again while one downloads.
pub const POLL: Duration = Duration::from_millis(500);
/// The grid's columns (see the module's description).
pub const COLUMNS: usize = 3;

/// What the section shows: the account's spellcheck preferences.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellcheckModel {
    pub enabled: bool,
    pub auto_detect: bool,
    /// The dictionaries picked, by tag, in order.
    pub languages: Vec<String>,
    /// The personal dictionary, in order.
    pub words: Vec<String>,
}

impl From<SpellcheckPrefs> for SpellcheckModel {
    fn from(prefs: SpellcheckPrefs) -> Self {
        Self {
            enabled: prefs.enabled,
            auto_detect: prefs.auto_detect,
            languages: prefs.languages,
            words: prefs.personal_dictionary,
        }
    }
}

/// The section for the store `app`: the account in view's values, a change on its way
/// included.
#[must_use]
pub fn model(app: &App) -> SpellcheckModel {
    flaxative_core::selectors::spellcheck(app).into()
}

/// One tag of the grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryRow {
    pub tag: &'static str,
    /// The language's name in itself (`Deutsch`).
    pub native_name: &'static str,
    /// Picked (the tag ignoring ASCII case, as `ToggleLanguage` compares).
    pub checked: bool,
    /// Where its dictionary stands, when the speller said.
    pub state: Option<DictionaryState>,
}

/// The grid's tags, in the original's order, with whether each is picked in `model` and
/// where its dictionary stands in `dictionaries`.
#[must_use]
pub fn grid(model: &SpellcheckModel, dictionaries: &[DictionaryStatus]) -> Vec<DictionaryRow> {
    flaxative_spell::LANGUAGES
        .iter()
        .map(|language| DictionaryRow {
            tag: language.tag,
            native_name: language.native_name,
            checked: model
                .languages
                .iter()
                .any(|picked| picked.eq_ignore_ascii_case(language.tag)),
            state: dictionaries
                .iter()
                .find(|status| status.tag == language.tag)
                .map(|status| status.state),
        })
        .collect()
}

/// The note under a tag's name: "Installed", the download's percentage, or `None` (a
/// failed download is a button, [`DOWNLOAD_FAILED`]).
#[must_use]
pub fn note(state: Option<DictionaryState>) -> Option<String> {
    match state? {
        DictionaryState::Installed => Some(t(INSTALLED).to_owned()),
        DictionaryState::Downloading(percent) => Some(tf!(DOWNLOADING, percent = percent)),
        DictionaryState::Bundled
        | DictionaryState::Ready
        | DictionaryState::Failed
        | DictionaryState::Absent => None,
    }
}

/// What the screen keeps of the section: the word being typed and the dictionaries' state.
#[derive(Clone, Default, PartialEq)]
pub struct State {
    /// "Add a word…" as typed.
    pub word: String,
    /// The speller's last answer ([`Message::Dictionaries`]).
    pub dictionaries: Vec<DictionaryStatus>,
    /// The Language tab was open at the last snapshot ([`opened`]).
    pub open: bool,
    /// The number of the last question asked ([`Fetch::asked`]): only its answer goes on
    /// asking while a dictionary downloads.
    pub asked: u64,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("State")
            .field("word", &self.word.len())
            .field("dictionaries", &self.dictionaries)
            .field("open", &self.open)
            .field("asked", &self.asked)
            .finish()
    }
}

impl State {
    /// A new question for the speller: after `after`, `ensure` that tag's dictionary (if
    /// any), then send where every dictionary stands.
    fn ask(
        &mut self,
        action: Option<UserAction>,
        ensure: Option<String>,
        after: Duration,
    ) -> Fetch {
        self.asked += 1;
        Fetch {
            action,
            ensure,
            after,
            asked: self.asked,
        }
    }
}

/// What the shell does for the section ([`Outcome::Spellcheck`]): send `action` to the store,
/// call `Speller::ensure` with `ensure` if any, and, after `after`, answer with
/// `Speller::status` in [`Message::Dictionaries`] numbered `asked`. Without a speller, only
/// the action. Its `Debug` shows no word (`SpellcheckAction`'s does not).
#[derive(Clone, Debug)]
pub struct Fetch {
    pub action: Option<UserAction>,
    pub ensure: Option<String>,
    pub after: Duration,
    pub asked: u64,
}

/// Follows the settings tab at each snapshot (`open`: the Language tab is open): when it has
/// just opened, the question for the dictionaries' state.
pub fn opened(state: &mut State, open: bool) -> Option<Fetch> {
    let was = std::mem::replace(&mut state.open, open);
    (open && !was).then(|| state.ask(None, None, Duration::ZERO))
}

/// What the user did in the section, or the speller's answer.
#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    /// "Enable spellcheck".
    Enabled(bool),
    /// "Detect while typing".
    AutoDetect(bool),
    /// A tag of the grid clicked.
    Toggle(&'static str),
    /// "Couldn't download. Try again." of this tag.
    Retry(&'static str),
    /// "Add a word…" edited.
    Word(String),
    /// "Add", or Enter in the field.
    AddWord,
    /// A word's remove button.
    RemoveWord(String),
    /// Where the dictionaries stand ([`crate::spell::Speller::status`]), for question `asked`.
    Dictionaries(u64, Vec<DictionaryStatus>),
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Enabled(on) => f.debug_tuple("Enabled").field(on).finish(),
            Self::AutoDetect(on) => f.debug_tuple("AutoDetect").field(on).finish(),
            Self::Toggle(tag) => f.debug_tuple("Toggle").field(tag).finish(),
            Self::Retry(tag) => f.debug_tuple("Retry").field(tag).finish(),
            // The personal words are the user's text.
            Self::Word(_) => f.write_str("Word(..)"),
            Self::AddWord => f.write_str("AddWord"),
            Self::RemoveWord(_) => f.write_str("RemoveWord(..)"),
            Self::Dictionaries(asked, list) => f
                .debug_tuple("Dictionaries")
                .field(asked)
                .field(list)
                .finish(),
        }
    }
}

fn action(action: SpellcheckAction) -> UserAction {
    UserAction::Settings(SettingsAction::Spellcheck(action))
}

/// The store's action for `message`, or what the shell is to ask the speller; `state` takes
/// the word typed and the speller's answers.
pub fn update(state: &mut State, message: Message, app: &App) -> Outcome {
    let current = model(app);
    match message {
        Message::Enabled(on) if on == current.enabled => Outcome::None,
        Message::Enabled(on) => Outcome::Action(action(SpellcheckAction::SetEnabled(on))),
        Message::AutoDetect(on) if on == current.auto_detect => Outcome::None,
        Message::AutoDetect(on) => Outcome::Action(action(SpellcheckAction::SetAutoDetect(on))),
        Message::Toggle(tag) => {
            let picked = current
                .languages
                .iter()
                .any(|known| known.eq_ignore_ascii_case(tag));
            let toggle = action(SpellcheckAction::ToggleLanguage(tag.to_owned()));
            if picked {
                Outcome::Action(toggle)
            } else {
                // A tag picked: its dictionary is fetched if it is not here.
                Outcome::Spellcheck(state.ask(Some(toggle), Some(tag.to_owned()), Duration::ZERO))
            }
        }
        Message::Retry(tag) => {
            Outcome::Spellcheck(state.ask(None, Some(tag.to_owned()), Duration::ZERO))
        }
        Message::Word(word) => {
            state.word = word;
            Outcome::None
        }
        Message::AddWord => {
            let word = state.word.trim().to_owned();
            if word.is_empty() {
                return Outcome::None;
            }
            state.word.clear();
            Outcome::Action(action(SpellcheckAction::AddWord(word)))
        }
        Message::RemoveWord(word) => Outcome::Action(action(SpellcheckAction::RemoveWord(word))),
        Message::Dictionaries(asked, list) => {
            let downloading = list
                .iter()
                .any(|status| matches!(status.state, DictionaryState::Downloading(_)));
            state.dictionaries = list;
            let open = app.ui.settings == Some(SettingsTab::Language);
            if asked == state.asked && downloading && open {
                Outcome::Spellcheck(state.ask(None, None, POLL))
            } else {
                Outcome::None
            }
        }
    }
}

/// `.dictionaryGrid { gap: 0.5rem }`.
const GRID_GAP: f32 = 8.0;
/// `.dictionaryRow { padding: 0.5rem 0.625rem; border-radius: 0.375rem; gap: 0.5rem }`.
const ROW_PADDING: Padding = Padding {
    top: 8.0,
    right: 10.0,
    bottom: 8.0,
    left: 10.0,
};
const ROW_RADIUS: f32 = 6.0;
const ROW_GAP: f32 = 8.0;
/// `.dictionaryTag`, `.spellcheckHint`, `.personalDictChip`: 12 and 13 px.
const TAG_SIZE: f32 = 12.0;
const SMALL_SIZE: f32 = 13.0;
/// `.spellcheckHint { line-height: 1.35 }`.
const SMALL_LINE_HEIGHT: f32 = 18.0;
/// `.manualDictionaryBlock { gap: var(--spacing-3) }`.
const BLOCK_GAP: f32 = 12.0;
/// `.personalDictList { gap: 0.375rem }`.
const CHIP_GAP: f32 = 6.0;
/// `.personalDictChip { padding-block: 0.25rem; padding-inline: 0.625rem 0.5rem }`.
const CHIP_PADDING: Padding = Padding {
    top: 4.0,
    right: 8.0,
    bottom: 4.0,
    left: 10.0,
};
/// The remove button's cross.
const CROSS: f32 = 10.0;
/// `.sectionContent` of a `SettingsTabSection`: its title, 1rem semibold.
const SUBSECTION_TITLE_SIZE: f32 = 16.0;

/// Draws the section with the screen's `state` (the word typed, the dictionaries' state).
pub fn view<'a>(model: &SpellcheckModel, state: &State) -> Element<'a, Message> {
    let mut content = column![switch_row(
        t(ENABLE_SPELLCHECK),
        model.enabled,
        Message::Enabled
    )]
    .spacing(DARK.spacing.s6);
    if model.enabled {
        let mut languages = column![switch_row(
            t(DETECT_WHILE_TYPING),
            model.auto_detect,
            Message::AutoDetect
        )]
        .spacing(BLOCK_GAP);
        if !model.auto_detect {
            languages = languages
                .push(small_text(t(PICK_DICTIONARIES)))
                .push(grid_view(&grid(model, &state.dictionaries)));
        }
        content = content
            .push(subsection(t(LANGUAGES), languages.into()))
            .push(subsection(
                t(PERSONAL_DICTIONARY),
                personal_view(model, state),
            ));
    }
    section(t(SPELLCHECK), None, Some(content.into()))
}

/// A `SettingsTabSection`: its title, then its content.
fn subsection<'a>(title: &str, content: Element<'a, Message>) -> Element<'a, Message> {
    column![
        text(title.to_owned())
            .size(SUBSECTION_TITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD),
        content
    ]
    .spacing(DARK.spacing.s3)
    .width(Fill)
    .into()
}

/// 13 px in `--text-primary-muted` (`.spellcheckHint`).
fn small_text<'a>(content: &str) -> Element<'a, Message> {
    text(content.to_owned())
        .size(SMALL_SIZE)
        .line_height(Pixels(SMALL_LINE_HEIGHT))
        .style(muted)
        .into()
}

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

/// The tags, [`COLUMNS`] to a row.
fn grid_view<'a>(rows: &[DictionaryRow]) -> Element<'a, Message> {
    let mut grid = Column::new().spacing(GRID_GAP);
    for line in rows.chunks(COLUMNS) {
        let mut cells = Row::new().spacing(GRID_GAP);
        for row in line {
            cells = cells.push(container(cell(row)).width(Fill));
        }
        for _ in line.len()..COLUMNS {
            cells = cells.push(space().width(Fill));
        }
        grid = grid.push(cells);
    }
    grid.into()
}

/// One tag (`.dictionaryRow`): its check box, its native name over its note, its tag; the
/// whole row toggles it.
fn cell<'a>(entry: &DictionaryRow) -> Element<'a, Message> {
    let tag = entry.tag;
    // The native name at the start of its line, at iced's default alignment: a
    // right-to-left one (فارسی, עברית) keeps its glyphs (`theme::fonts::align_start`).
    let mut name = column![
        text(entry.native_name)
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
    ]
    .width(Fill);
    if let Some(note) = note(entry.state) {
        name = name.push(
            text(note)
                .size(TAG_SIZE)
                .line_height(Pixels(16.0))
                .style(muted),
        );
    }
    if entry.state == Some(DictionaryState::Failed) {
        name = name.push(
            button(
                text(t(DOWNLOAD_FAILED))
                    .size(TAG_SIZE)
                    .line_height(Pixels(16.0))
                    .wrapping(Wrapping::WordOrGlyph),
            )
            .padding(0)
            .on_press(Message::Retry(tag))
            .style(|theme: &Theme, status| {
                let colors = theme.colors();
                button::Style {
                    background: None,
                    text_color: match status {
                        button::Status::Hovered | button::Status::Pressed => colors.text_primary,
                        button::Status::Active | button::Status::Disabled => colors.status_danger,
                    },
                    ..button::Style::default()
                }
            }),
        );
    }
    let checked = entry.checked;
    button(
        row![
            checkbox(checked)
                .on_toggle(move |_| Message::Toggle(tag))
                .style(palette::checkbox::default),
            name,
            text(tag)
                .size(TAG_SIZE)
                .line_height(Pixels(16.0))
                .style(muted),
        ]
        .spacing(ROW_GAP)
        .align_y(Center),
    )
    .width(Fill)
    .padding(ROW_PADDING)
    .on_press(Message::Toggle(tag))
    .style(move |theme: &Theme, status| {
        let colors = theme.colors();
        let background = match status {
            button::Status::Hovered | button::Status::Pressed => {
                Some(colors.background_modifier_hover.into())
            }
            _ if checked => Some(colors.background_modifier_selected.into()),
            _ => None,
        };
        button::Style {
            background,
            text_color: colors.text_primary,
            border: iced::border::rounded(ROW_RADIUS),
            ..button::Style::default()
        }
    })
    .into()
}

/// "Personal dictionary": the field and "Add", then the words or "No personal words yet.".
fn personal_view<'a>(model: &SpellcheckModel, state: &State) -> Element<'a, Message> {
    let typed = !state.word.trim().is_empty();
    let add =
        crate::widgets::button::secondary(t(ADD)).on_press_maybe(typed.then_some(Message::AddWord));
    let field = row![
        input(t(ADD_A_WORD), &state.word)
            .on_input(Message::Word)
            .on_submit(Message::AddWord)
            .width(Fill),
        add,
    ]
    .spacing(ROW_GAP)
    .align_y(Center);
    let words: Element<'a, Message> = if model.words.is_empty() {
        text(t(NO_PERSONAL_WORDS))
            .size(SMALL_SIZE)
            .line_height(Pixels(SMALL_LINE_HEIGHT))
            .font(FONT_SANS_ITALIC)
            .style(muted)
            .into()
    } else {
        Row::with_children(model.words.iter().map(|word| chip(word)))
            .spacing(CHIP_GAP)
            .wrap()
            .vertical_spacing(CHIP_GAP)
            .into()
    };
    column![field, words].spacing(BLOCK_GAP).into()
}

/// A word of the personal dictionary and its remove button (`.personalDictChip`).
fn chip<'a>(word: &str) -> Element<'a, Message> {
    let remove = button(
        svg(icons::svg(IconName::X))
            .width(CROSS)
            .height(CROSS)
            .style(|theme: &Theme, status| svg::Style {
                color: Some(match status {
                    svg::Status::Hovered => theme.colors().text_primary,
                    svg::Status::Idle => theme.colors().text_primary_muted,
                }),
            }),
    )
    .padding([2, 2])
    .on_press(Message::RemoveWord(word.to_owned()))
    .style(|_: &Theme, _| button::Style::default());
    let remove = tooltip_for(
        remove,
        &tf!(REMOVE_WORD, word = word),
        iced::widget::tooltip::Position::Top,
    );
    container(
        row![
            text(word.to_owned())
                .size(SMALL_SIZE)
                .line_height(Pixels(SMALL_LINE_HEIGHT)),
            remove,
        ]
        .spacing(4)
        .align_y(Center),
    )
    .padding(CHIP_PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_modifier_accent.into()),
        text_color: Some(theme.colors().text_primary),
        border: iced::border::rounded(999),
        ..container::Style::default()
    })
    .into()
}

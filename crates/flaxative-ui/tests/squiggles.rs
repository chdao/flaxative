//! The misspelled words' squiggles (i18n Task 31, spec §8.5): the layer over the composer's
//! text area finds each word where the editor draws it, the checks are timed and dropped as
//! the spec says, and only through a `Speller`.

#![allow(
    clippy::single_range_in_vec_init,
    reason = "the ranges are misspelled words, one of them"
)]

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::screens::main::composer::highlighter::{self, Markdown, Settings};
use flaxative_ui::screens::main::composer::{
    self, ComposerOptions, Message as ComposerMessage, SpellBox, SpellRequest, Spelling, State,
};
use flaxative_ui::spell::{
    DEBOUNCE, DictionaryStatus, Marks, NoSpeller, Poll, SpellLanguages, Speller,
};
use flaxative_ui::theme::Theme;
use flaxative_ui::theme::fonts::FONT_SANS;
use flaxative_ui::widgets::composer::{self as text_area, KeyContext, Metrics};
use flaxative_ui::widgets::squiggles;
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::advanced::graphics::text::{Editor, Paragraph};
use iced::advanced::text::editor::{Cursor, Position, Selection};
use iced::advanced::text::{Editor as _, Highlighter as _, LineHeight, Wrapping};
use iced::futures::future::BoxFuture;
use iced::widget::{container, text_editor};
use iced::{Pixels, Point, Rectangle, Size, mouse};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod headless;

/// A small deterministic generator (no randomness in tests).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).expect("31 bits") % below
    }
}

const WORDS: [&str; 24] = [
    "the",
    "quick",
    "brwon",
    "fox",
    "jumsp",
    "over",
    "**bold**",
    "**teh**",
    "`code`",
    "`recieve`",
    "*slanted*",
    "emoji😀",
    "👍🏽",
    "🇫🇷",
    "naïve",
    "façade",
    "definately",
    "a",
    "longerwordthatgoesonandon",
    "https://example.com/path",
    "@ada",
    ":smile:",
    "#general",
    "seperate",
];

/// A draft of a few lines of the words above, and the byte ranges of its words.
fn draft(rng: &mut Lcg) -> (String, Vec<Range<usize>>) {
    let mut text = String::new();
    let mut words = Vec::new();
    let count = 3 + rng.next(40);
    for index in 0..count {
        if index > 0 {
            text.push(if rng.next(9) == 0 { '\n' } else { ' ' });
        }
        let word = WORDS[rng.next(WORDS.len())];
        let start = text.len();
        text.push_str(word);
        // The letters of the word, without its Markdown markers.
        let inner = word.trim_matches(['*', '`']);
        let offset = word.find(inner).unwrap_or(0);
        words.push(start + offset..start + offset + inner.len());
    }
    (text, words)
}

/// The editor's own bounds of `range` in `text` laid out `width` wide: the rectangles of its
/// selection, as the editor draws a selection.
fn editor_bounds(editor: &mut Editor, text: &str, range: &Range<usize>) -> Vec<Rectangle> {
    let position = |offset: usize| {
        let before = &text[..offset];
        Position {
            line: before.matches('\n').count(),
            column: before.rfind('\n').map_or(offset, |at| offset - at - 1),
        }
    };
    editor.move_to(Cursor {
        position: position(range.end),
        selection: Some(position(range.start)),
    });
    match editor.selection() {
        Selection::Range(rectangles) => rectangles,
        Selection::Caret(_) => Vec::new(),
    }
}

fn close(a: &[Rectangle], b: &[Rectangle]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            (a.x - b.x).abs() < 0.5
                && (a.y - b.y).abs() < 0.5
                && (a.width - b.width).abs() < 0.5
                && (a.height - b.height).abs() < 0.5
        })
}

/// Step 1 of the task: a paragraph laid out with the editor's fonts (the highlighter's bold,
/// italic and code), size, line height and width wraps as the editor does, over 200 drafts
/// with bold, code and emoji, so every word's squiggle is where the editor draws the word.
#[test]
fn ranges_map_to_bounds_on_wrapped_lines() {
    let _harness = headless::Harness::new();
    let metrics = Metrics::CHAT;
    let theme = Theme::DARK;
    let mut rng = Lcg(0x5eed);
    let mut wrapped = 0;
    for _ in 0..200 {
        let (text, words) = draft(&mut rng);
        let width = 120.0 + f32::from(u16::try_from(rng.next(400)).expect("small"));
        let settings = Settings::default();
        let mut editor = Editor::with_text(&text);
        let mut highlighter = Markdown::new(&settings);
        editor.update(
            Size::new(width, 100_000.0),
            FONT_SANS,
            Pixels(metrics.size),
            LineHeight::Absolute(Pixels(metrics.line_height)),
            Wrapping::default(),
            &mut highlighter,
        );
        editor.highlight(FONT_SANS, &mut highlighter, |style| {
            highlighter::to_format(style, &theme)
        });
        let highlight = (settings.clone(), highlighter::to_format as _);
        let fonts = squiggles::fonts::<Markdown>(&text, &highlight, &theme);
        let (marks, _) = squiggles::bounds::<Paragraph>(&text, &words, &fonts, metrics, width);
        for (range, mark) in words.iter().zip(&marks) {
            let expected = editor_bounds(&mut editor, &text, range);
            assert!(
                close(mark, &expected),
                "{:?} of {text:?} at {width}: layer {mark:?}, editor {expected:?}",
                &text[range.clone()]
            );
            assert!(!expected.is_empty(), "{:?}", &text[range.clone()]);
            if expected.len() > 1 || expected.first().is_some_and(|r| r.y > 0.0) {
                wrapped += 1;
            }
        }
    }
    // The drafts did wrap: words on later lines were compared.
    assert!(wrapped > 500, "{wrapped}");
}

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const CHARLIE: u64 = 1_554_240_000_000_000_001;
const MINE: Snowflake = Snowflake(1_554_260_000_000_000_001);

/// Logged in with the textchat READY, #general open with one message of the user's.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let frame: Value = serde_json::from_str(READY).expect("fixture frame");
    let ready = GatewayEvent::from_dispatch(
        frame["t"].as_str().expect("dispatch name"),
        frame["d"].clone(),
    )
    .expect("typed dispatch");
    app.apply(CoreEvent::Gateway(ready));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    let mine: fluxer_proto::Message = serde_json::from_value(json!({
        "id": MINE.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": { "id": CHARLIE.to_string(), "username": "charlie", "discriminator": "0000" },
        "type": 0,
        "content": "first draft",
        "timestamp": "2026-11-11T13:50:00Z",
    }))
    .expect("message");
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![mine],
    }));
    app
}

/// Runs `message` through the composer of #general and the store, as the shell does.
fn run(state: &mut State, app: &mut App, message: ComposerMessage, now: Instant) {
    let actions = composer::update(state, message, app, GENERAL, now);
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    state.sync(app, GENERAL);
}

fn paste(text: &str) -> text_area::Message {
    text_area::Message::Edit(text_editor::Action::Edit(text_editor::Edit::Paste(
        Arc::new(text.to_owned()),
    )))
}

/// A speller that marks every occurrence of its words.
struct Marking(Vec<&'static str>);

impl Speller for Marking {
    fn check(&self, text: String, _: SpellLanguages) -> BoxFuture<'static, Vec<Range<usize>>> {
        let mut ranges: Vec<Range<usize>> = self
            .0
            .iter()
            .flat_map(|word| {
                text.match_indices(word)
                    .map(|(at, _)| at..at + word.len())
                    .collect::<Vec<_>>()
            })
            .collect();
        ranges.sort_by_key(|range| range.start);
        Box::pin(async move { ranges })
    }

    fn suggest(&self, _: String, _: SpellLanguages) -> BoxFuture<'static, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn status(&self) -> Vec<DictionaryStatus> {
        Vec::new()
    }

    fn ensure(&self, _: String) {}
}

/// What the shell does at `now` for `state`'s spellcheck with `speller`: each check run to
/// its answer (as `Task::perform` would, here at once), each wait answered as due. Returns
/// the requests.
fn spell(
    state: &mut State,
    speller: &dyn Speller,
    now: Instant,
    enabled: bool,
) -> Vec<SpellRequest> {
    let requests = state.spell_requests(now, enabled);
    for request in &requests {
        if let SpellRequest::Check {
            target,
            revision,
            text,
        } = request
        {
            let ranges = iced::futures::executor::block_on(
                speller.check(text.clone(), SpellLanguages::default()),
            );
            state.spelling(Spelling::Checked {
                target: *target,
                revision: *revision,
                ranges,
            });
        }
    }
    requests
}

fn is_check(requests: &[SpellRequest], target: SpellBox) -> bool {
    matches!(requests, [SpellRequest::Check { target: t, .. }] if *t == target)
}

#[test]
fn a_check_is_requested_300_ms_after_the_last_edit() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let start = Instant::now();
    // The empty draft is answered without a check.
    assert!(state.spell_requests(start, true).is_empty());

    run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(paste("helo")),
        start,
    );
    // Right after the edit: a wake-up when the 300 ms are over, once.
    assert_eq!(
        format!("{:?}", state.spell_requests(start, true)),
        format!(
            "{:?}",
            [SpellRequest::Wait {
                target: SpellBox::Main,
                after: DEBOUNCE
            }]
        )
    );
    assert!(state.spell_requests(start, true).is_empty());

    // Another edit 200 ms later restarts the wait from it: the first wake-up, due at 300 ms,
    // finds 200 ms left, the next one none.
    let later = start + Duration::from_millis(200);
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(paste(" wrld")),
        later,
    );
    assert!(state.spell_requests(later, true).is_empty());
    state.spelling(Spelling::Due(SpellBox::Main));
    assert_eq!(
        format!("{:?}", state.spell_requests(start + DEBOUNCE, true)),
        format!(
            "{:?}",
            [SpellRequest::Wait {
                target: SpellBox::Main,
                after: Duration::from_millis(200)
            }]
        )
    );
    state.spelling(Spelling::Due(SpellBox::Main));
    let requests = state.spell_requests(later + DEBOUNCE, true);
    match requests.as_slice() {
        [
            SpellRequest::Check {
                target: SpellBox::Main,
                text,
                ..
            },
        ] => {
            assert_eq!(text, "helo wrld");
        }
        other => panic!("{other:?}"),
    }
    // Asked once per text.
    assert!(state.spell_requests(later + DEBOUNCE * 2, true).is_empty());
}

#[test]
fn answers_for_an_older_revision_are_dropped() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let start = Instant::now();
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(paste("teh cat")),
        start,
    );
    let _ = state.spell_requests(start, true);
    let requests = state.spell_requests(start + DEBOUNCE, true);
    let [SpellRequest::Check { revision, .. }] = requests.as_slice() else {
        panic!("{requests:?}");
    };
    // The text changes before the answer arrives: the answer is for the old text.
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(paste("x")),
        start + DEBOUNCE,
    );
    state.spelling(Spelling::Checked {
        target: SpellBox::Main,
        revision: *revision,
        ranges: vec![0..3],
    });
    assert!(state.misspelled(SpellBox::Main).is_empty());

    // Marks move with the text: a word typed before a mark shifts it.
    let mut marks = Marks::default();
    marks.edited("", "teh cat");
    let revision = marks.revision();
    assert!(marks.answer(revision, vec![0..3], "teh cat"));
    marks.edited("teh cat", "oh teh cat");
    assert_eq!(marks.ranges(), &[3..6]);
    // An edit inside the mark drops it.
    marks.edited("oh teh cat", "oh tea cat");
    assert!(marks.ranges().is_empty());
    // An answer off the text or off its characters is left out, never a panic.
    let mut marks = Marks::default();
    marks.edited("", "é");
    let revision = marks.revision();
    assert!(marks.answer(revision, vec![0..1, 0..9, 0..2], "é"));
    assert_eq!(marks.ranges(), &[0..2]);
}

#[test]
fn only_the_focused_composer_is_checked() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let start = Instant::now();
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(paste("helo")),
        start,
    );
    assert_eq!(state.spell_focus(), SpellBox::Main);

    // An edit starts: the edit box takes the keyboard, and only it is checked.
    app.apply(CoreEvent::User(UserAction::StartEdit {
        channel_id: GENERAL,
        message_id: MINE,
    }));
    state.sync(&app, GENERAL);
    assert_eq!(state.spell_focus(), SpellBox::Edit);
    let requests = state.spell_requests(start + DEBOUNCE, true);
    assert!(is_check(&requests, SpellBox::Edit), "{requests:?}");
    run(
        &mut state,
        &mut app,
        ComposerMessage::EditArea(paste(" agian")),
        start + DEBOUNCE,
    );
    let later = start + DEBOUNCE * 3;
    let _ = state.spell_requests(later, true);
    let requests = state.spell_requests(later + DEBOUNCE, true);
    assert!(is_check(&requests, SpellBox::Edit), "{requests:?}");
    assert!(state.spell_requests(later + DEBOUNCE * 2, true).is_empty());

    // A click back in the composer's box makes it the one checked.
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(text_area::Message::Edit(text_editor::Action::Move(
            text_editor::Motion::Left,
        ))),
        later,
    );
    assert_eq!(state.spell_focus(), SpellBox::Main);
    let requests = state.spell_requests(later + DEBOUNCE * 3, true);
    assert!(
        matches!(
            requests.as_slice(),
            [SpellRequest::Check {
                target: SpellBox::Main,
                ..
            } | SpellRequest::Wait {
                target: SpellBox::Main,
                ..
            }]
        ),
        "{requests:?}"
    );
}

#[test]
fn nothing_is_checked_when_disabled() {
    let speller = Marking(vec!["helo"]);
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let start = Instant::now();
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(paste("helo")),
        start,
    );
    let _ = spell(&mut state, &speller, start, true);
    assert!(is_check(
        &spell(&mut state, &speller, start + DEBOUNCE, true),
        SpellBox::Main
    ));
    assert_eq!(state.misspelled(SpellBox::Main), &[0..4]);

    // Off: the marks go, nothing is asked however long the wait.
    assert!(spell(&mut state, &speller, start + DEBOUNCE * 2, false).is_empty());
    assert!(state.misspelled(SpellBox::Main).is_empty());
    assert!(spell(&mut state, &speller, start + DEBOUNCE * 9, false).is_empty());
    // The shell reads "off" from the account's preferences.
    let off = fluxer_proto::prefs::SpellcheckPrefs {
        enabled: false,
        ..fluxer_proto::prefs::SpellcheckPrefs::default()
    };
    assert_eq!(SpellLanguages::of(&off), None);
    assert!(
        SpellLanguages::of(&fluxer_proto::prefs::SpellcheckPrefs::default())
            .is_some_and(|languages| languages.auto_detect)
    );
}

#[test]
fn the_word_under_the_cursor_is_not_marked_while_typed() {
    let mut marks = Marks::default();
    marks.edited("", "helo wrld");
    let revision = marks.revision();
    assert!(marks.answer(revision, vec![0..4, 5..9], "helo wrld"));
    // Typing at the end of "wrld": it is not shown, "helo" is.
    assert_eq!(marks.shown(9), vec![0..4]);
    // The cursor moved without typing: both are.
    marks.moved();
    assert_eq!(marks.shown(9), vec![0..4, 5..9]);
    // Typed again inside "helo" (the mark goes: the word changed).
    marks.edited("helo wrld", "hello wrld");
    assert_eq!(marks.shown(5), vec![6..10]);
    // A fresh text is checked at once, an edited one after the debounce.
    let mut fresh = Marks::default();
    let now = Instant::now();
    assert_eq!(fresh.poll(now), Poll::Check(0));
    fresh.edited("", "a");
    assert_eq!(fresh.poll(now), Poll::Wait(DEBOUNCE));
}

/// The pixels of `color` drawn in `pixels` inside `area`.
fn count(pixels: &[u8], area: Rectangle, color: iced::Color) -> usize {
    let [r, g, b, _] = color.into_rgba8();
    let mut found = 0;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small positive frame coordinates"
    )]
    for y in area.y as usize..(area.y + area.height) as usize {
        for x in area.x as usize..(area.x + area.width) as usize {
            let [pr, pg, pb, _] = headless::pixel(pixels, x, y);
            if pr.abs_diff(r) < 24 && pg.abs_diff(g) < 24 && pb.abs_diff(b) < 24 {
                found += 1;
            }
        }
    }
    found
}

fn danger() -> iced::Color {
    Theme::DARK.colors().status_danger
}

/// The composer's text box of `state`, as the channel's composer draws it, in a box 400 wide.
fn composer_box<'a>(app: &'a App, state: &'a State) -> flaxative_ui::Element<'a, ComposerMessage> {
    let view = composer::model(app, GENERAL, &ComposerOptions::default());
    container(composer::editor(app, state, &view, text_area::EDITOR_ID))
        .width(400)
        .into()
}

#[test]
fn no_speller_marks_nothing() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let start = Instant::now();
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(paste("helo wrld")),
        start,
    );
    let _ = spell(&mut state, &NoSpeller, start, true);
    assert!(is_check(
        &spell(&mut state, &NoSpeller, start + DEBOUNCE, true),
        SpellBox::Main
    ));
    assert!(state.misspelled(SpellBox::Main).is_empty());
    let mut harness = headless::Harness::new();
    let frame = harness.frame(composer_box(&app, &state));
    let pixels = harness.draw(&frame, Point::ORIGIN, "squiggles_none");
    assert_eq!(
        count(
            &pixels,
            Rectangle::new(Point::ORIGIN, Size::new(400.0, 40.0)),
            danger()
        ),
        0
    );
}

/// The squiggles of `state`'s text box under its words, drawn: the danger pixels under the
/// first `width` pixels of the text's first line, and under the rest of it.
#[test]
fn the_composer_draws_a_wave_under_each_word() {
    let speller = Marking(vec!["helo"]);
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let start = Instant::now();
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(paste("helo there")),
        start,
    );
    // The cursor leaves the word.
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(text_area::Message::Edit(text_editor::Action::Move(
            text_editor::Motion::Home,
        ))),
        start,
    );
    let _ = spell(&mut state, &speller, start, true);
    let _ = spell(&mut state, &speller, start + DEBOUNCE, true);
    assert_eq!(state.misspelled(SpellBox::Main), &[0..4]);
    let mut harness = headless::Harness::new();
    let frame = harness.frame(composer_box(&app, &state));
    let pixels = harness.draw(&frame, Point::new(800.0, 500.0), "squiggles_composer");
    let line = Metrics::CHAT.line_height + text_area::PADDING_Y;
    // Under "helo" (about 35 px wide), not under "there".
    let under = count(
        &pixels,
        Rectangle::new(Point::new(0.0, line - 6.0), Size::new(30.0, 7.0)),
        danger(),
    );
    let after = count(
        &pixels,
        Rectangle::new(Point::new(45.0, 0.0), Size::new(100.0, 40.0)),
        danger(),
    );
    assert!(under >= 20, "{under}");
    assert_eq!(after, 0);
}

#[test]
fn the_layer_takes_no_input() {
    let mut harness = headless::Harness::new();
    let content = text_editor::Content::with_text("helo wrld");
    let ranges = [0..4, 5..9];
    let view = || {
        use iced::advanced::text::highlighter::{Format, PlainText};
        let area = text_area::text_area::<PlainText>(
            text_area::EDITOR_ID,
            &content,
            KeyContext::default(),
            false,
            ((), |(), _| Format::default()),
        );
        let layer = squiggles::squiggles::<text_area::Message, Markdown>(
            "helo wrld",
            &ranges,
            &(Settings::default(), highlighter::to_format),
            Metrics::CHAT,
        );
        let boxed = Metrics::CHAT.with_placeholder_marked(
            area.into(),
            &content,
            "",
            None,
            1.0,
            Some(layer),
        );
        container(boxed).width(300)
    };
    let mut frame = harness.frame(view());
    let on_word = Point::new(10.0, 12.0);
    // The pointer over a marked word is the text area's, and a press there is its click.
    assert_eq!(
        harness.interaction(&frame, on_word),
        mouse::Interaction::Text
    );
    let published = harness.click(&mut frame, on_word, mouse::Button::Left);
    assert!(
        published.iter().any(|message| matches!(
            message,
            text_area::Message::Edit(text_editor::Action::Click(_))
        )),
        "{published:?}"
    );
}

#[test]
fn the_edit_box_is_checked_too() {
    let speller = Marking(vec!["drfat"]);
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    app.apply(CoreEvent::User(UserAction::StartEdit {
        channel_id: GENERAL,
        message_id: MINE,
    }));
    state.sync(&app, GENERAL);
    let start = Instant::now();
    run(
        &mut state,
        &mut app,
        ComposerMessage::EditArea(paste(" drfat")),
        start,
    );
    run(
        &mut state,
        &mut app,
        ComposerMessage::EditArea(text_area::Message::Edit(text_editor::Action::Move(
            text_editor::Motion::Home,
        ))),
        start,
    );
    let _ = spell(&mut state, &speller, start, true);
    assert!(is_check(
        &spell(&mut state, &speller, start + DEBOUNCE, true),
        SpellBox::Edit
    ));
    assert_eq!(state.edit_text().as_deref(), Some("first draft drfat"));
    assert_eq!(state.misspelled(SpellBox::Edit), &[12..17]);
    assert!(state.misspelled(SpellBox::Main).is_empty());

    // And drawn under it.
    let view = composer::model(&app, GENERAL, &ComposerOptions::default());
    let mut harness = headless::Harness::new();
    let edit = composer::edit_box(&app, &state, &view).expect("the edit box");
    let frame = harness.frame(container(edit).width(500));
    let pixels = harness.draw(&frame, Point::new(800.0, 500.0), "squiggles_edit_box");
    let found = count(
        &pixels,
        Rectangle::new(Point::ORIGIN, Size::new(500.0, 60.0)),
        danger(),
    );
    assert!(found >= 20, "{found}");
}

/// A speller that records the texts it is asked to check.
#[derive(Default)]
struct Recording(std::sync::Mutex<Vec<String>>);

impl Speller for Recording {
    fn check(&self, text: String, _: SpellLanguages) -> BoxFuture<'static, Vec<Range<usize>>> {
        self.0.lock().expect("not poisoned").push(text);
        Box::pin(async { Vec::new() })
    }

    fn suggest(&self, _: String, _: SpellLanguages) -> BoxFuture<'static, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn status(&self) -> Vec<DictionaryStatus> {
        Vec::new()
    }

    fn ensure(&self, _: String) {}
}

struct NoFiles;

impl flaxative_ui::files::SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<flaxative_core::voice::SoundBytes, flaxative_ui::files::FileError>>
    {
        Box::pin(async { Err(flaxative_ui::files::FileError::Unsupported) })
    }
}

/// The window asks the injected `Speller` (and nothing else does): a text typed is checked
/// once the debounce is over, when the shell next handles a message.
#[test]
fn the_shell_checks_through_the_injected_speller() {
    use flaxative_ui::UiMessage;
    use flaxative_ui::app::{Services, TestDaemon};
    use flaxative_ui::screens::main::ComposerAt;
    use flaxative_ui::shell::WindowSystem;
    use tokio::sync::{mpsc, watch};

    let speller = Arc::new(Recording::default());
    let (_snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app()));
    let (events, _received) = mpsc::channel(64);
    let mut services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
    services.speller = Some(Arc::clone(&speller) as Arc<dyn Speller>);
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::Wayland);
    let typed = |text: &str| {
        UiMessage::Main(ComposerAt::Channel.message(ComposerMessage::TextArea(paste(text))))
    };
    daemon.update(typed("helo"));
    assert!(speller.0.lock().expect("not poisoned").is_empty());
    std::thread::sleep(DEBOUNCE);
    daemon.update(UiMessage::Main(
        ComposerAt::Channel.message(ComposerMessage::Spell(Spelling::Due(SpellBox::Main))),
    ));
    assert_eq!(*speller.0.lock().expect("not poisoned"), ["helo"]);
}

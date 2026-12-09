//! Selecting message text with the mouse (#946), through iced's widget protocol with the
//! software renderer: no window, no GPU. Hit-testing in the three ways message text is drawn
//! (the inline flow of a paragraph with emoji or mentions, iced's `rich_text` for the others,
//! code blocks), a click on a link or a mention that still acts while a drag from it
//! selects, the pointer's look, a drag in the channel's list and in the thread side panel
//! through the main screen, and Ctrl+C beside a text box with a selection of its own.

use std::collections::BTreeSet;
use std::time::Duration;

use flaxative_core::{ApiResult, App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::images::Images;
use flaxative_ui::screens::main;
use flaxative_ui::theme::fonts::{FONT_MONO, FONT_SANS};
use flaxative_ui::widgets::emoji::EmojiImages;
use flaxative_ui::widgets::inline_flow::{self, FlowLayout, FragmentKind, measure_text};
use flaxative_ui::widgets::rich_text::{self, Message, RenderCtx, parse_message};
use flaxative_ui::widgets::text_selection::{self, Clicks, Event, List, Root, TextPos};
use fluxer_proto::{Endpoints, Message as ProtoMessage, Snowflake, WellKnown};
use iced::advanced::widget::Tree;
use iced::widget::container;
use iced::{Color, Event as IcedEvent, Point, Rectangle, Size, keyboard, mouse};
use serde_json::json;
use time::UtcOffset;

mod common;
use common::{ADA, GENERAL, GUILD, textchat_app, user};

mod headless;
use headless::Harness;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
/// The column the paragraphs are laid out in.
const WIDTH: f32 = 220.0;
/// `--message-line-height`.
const LINE: f32 = 22.0;

fn name(id: Snowflake) -> String {
    if id.0 == 1 {
        "ada".to_owned()
    } else {
        "general".to_owned()
    }
}

fn no_color(_: Snowflake) -> Option<Color> {
    None
}

fn endpoints() -> Endpoints {
    serde_json::from_str::<WellKnown>(WELL_KNOWN)
        .expect("the well-known fixture")
        .endpoints
}

/// `content` drawn selectable in a [`WIDTH`] column (with emoji images, none of them
/// loaded), no selection yet, and the spans its first paragraph has.
fn frame_of<'a>(
    harness: &mut Harness,
    content: &str,
    endpoints: &'a Endpoints,
    images: &'a Images,
) -> (headless::Frame<'a, Message>, Vec<rich_text::SpanModel>) {
    let revealed = BTreeSet::new();
    let ctx = RenderCtx {
        resolve_user: &name,
        resolve_channel: &name,
        resolve_role: &name,
        resolve_role_color: &no_color,
        revealed_spoilers: &revealed,
        utc_offset: UtcOffset::UTC,
        now_unix: 0,
        emoji: Some(EmojiImages {
            images,
            endpoints,
            elapsed: Duration::ZERO,
            animate: false,
        }),
        animate_emoji: false,
        display: Default::default(),
    };
    let nodes = parse_message(content);
    let spans = rich_text::spans(&nodes, &ctx);
    let element = container(rich_text::rich_text_selectable(&nodes, &ctx, None)).width(WIDTH);
    (harness.frame(element), spans)
}

/// What a press at `at` reports: the position it selects from, or `None` (it waits).
fn press_at(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, Message>,
    at: Point,
) -> Option<TextPos> {
    let moved = IcedEvent::Mouse(mouse::Event::CursorMoved { position: at });
    harness.event(frame, at, &moved);
    let pressed = harness.event(
        frame,
        at,
        &IcedEvent::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    );
    harness.event(
        frame,
        at,
        &IcedEvent::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    );
    pressed.into_iter().find_map(|message| match message {
        Message::Select(Event::Press { pos, .. }) => Some(pos),
        _ => None,
    })
}

/// The inline flow's layout of `spans` in the column, as the widget lays them out.
fn flow(spans: &[rich_text::SpanModel]) -> FlowLayout {
    inline_flow::layout(
        &rich_text::flow_shapes(spans, false),
        WIDTH,
        LINE,
        16.0,
        &mut measure_text,
    )
}

/// The characters of `spans` before fragment `index` of `flow`.
fn chars_before_fragment(spans: &[rich_text::SpanModel], flow: &FlowLayout, index: usize) -> usize {
    let fragment = &flow.fragments[index];
    let before: usize = spans[..fragment.run]
        .iter()
        .map(|span| span.text.chars().count())
        .sum();
    match fragment.kind {
        FragmentKind::Text => {
            before
                + spans[fragment.run].text[..fragment.range.start]
                    .chars()
                    .count()
        }
        FragmentKind::Box => before,
    }
}

#[test]
fn inline_flow_hit_testing() {
    let mut harness = Harness::new();
    let (endpoints, images) = (endpoints(), Images::default());
    let content = "hello world 😄 <@1> and then a few more words to wrap";
    let (mut frame, spans) = frame_of(&mut harness, content, &endpoints, &images);
    let layout = flow(&spans);
    assert!(layout.lines >= 2, "the paragraph wraps: {layout:?}");
    let middle = LINE / 2.0;

    // The start of the text.
    assert_eq!(
        press_at(&mut harness, &mut frame, Point::new(0.5, middle)),
        Some(TextPos::new(0, 0))
    );
    // Inside a word: the nearest boundary.
    let hel = measure_text("hel", FONT_SANS, 16.0);
    assert_eq!(
        press_at(&mut harness, &mut frame, Point::new(hel + 0.3, middle)),
        Some(TextPos::new(0, 3))
    );
    // Between inline boxes: the emoji's nearer edge.
    let emoji = layout
        .fragments
        .iter()
        .position(|fragment| fragment.kind == FragmentKind::Box)
        .expect("the emoji's box");
    let bounds = layout.fragments[emoji].bounds;
    let at_emoji = chars_before_fragment(&spans, &layout, emoji);
    assert_eq!(at_emoji, "hello world ".chars().count());
    assert_eq!(
        press_at(&mut harness, &mut frame, Point::new(bounds.x + 2.0, middle)),
        Some(TextPos::new(0, at_emoji))
    );
    assert_eq!(
        press_at(
            &mut harness,
            &mut frame,
            Point::new(bounds.x + bounds.width - 2.0, middle)
        ),
        Some(TextPos::new(0, at_emoji + "😄".chars().count()))
    );
    // Past the end of the first line: its end, which is where the second line starts.
    let second = layout
        .fragments
        .iter()
        .position(|fragment| fragment.line == 1)
        .expect("a second line");
    let line_start = chars_before_fragment(&spans, &layout, second);
    assert_eq!(
        press_at(&mut harness, &mut frame, Point::new(WIDTH - 1.0, middle)),
        Some(TextPos::new(0, line_start))
    );
    // The start of the wrapped line.
    assert_eq!(
        press_at(&mut harness, &mut frame, Point::new(0.5, LINE + middle)),
        Some(TextPos::new(0, line_start))
    );
    // Past the end of the last line: the end of the text.
    let total: usize = spans.iter().map(|span| span.text.chars().count()).sum();
    #[expect(clippy::cast_precision_loss, reason = "a few lines")]
    let last_line = (layout.lines - 1) as f32 * LINE + middle;
    assert_eq!(
        press_at(&mut harness, &mut frame, Point::new(WIDTH - 1.0, last_line)),
        Some(TextPos::new(0, total))
    );
}

#[test]
fn rich_text_and_code_block_hit_testing() {
    let mut harness = Harness::new();
    let (endpoints, images) = (endpoints(), Images::default());
    let middle = LINE / 2.0;
    // No emoji, no mention: iced's `rich_text`.
    let content = "plain words that wrap around the narrow column";
    let (mut frame, _) = frame_of(&mut harness, content, &endpoints, &images);
    assert_eq!(
        press_at(&mut harness, &mut frame, Point::new(0.5, middle)),
        Some(TextPos::new(0, 0))
    );
    let plain = measure_text("plain", FONT_SANS, 16.0);
    assert_eq!(
        press_at(&mut harness, &mut frame, Point::new(plain + 0.3, middle)),
        Some(TextPos::new(0, 5))
    );
    let wrapped = press_at(&mut harness, &mut frame, Point::new(0.5, LINE + middle))
        .expect("a press on the second line");
    let chars: Vec<char> = content.chars().collect();
    assert!(
        wrapped.offset > 0 && chars[wrapped.offset - 1] == ' ' && chars[wrapped.offset] != ' ',
        "the second line starts a word: {wrapped:?}"
    );
    let end = press_at(&mut harness, &mut frame, Point::new(WIDTH - 1.0, middle))
        .expect("a press past the end of the first line");
    assert!(
        (wrapped.offset - 1..=wrapped.offset).contains(&end.offset),
        "the first line's end: {end:?}"
    );

    // A code block: 14 px of padding, 16 px lines of mono text, its second line.
    let (mut frame, _) = frame_of(
        &mut harness,
        "```\nlet x = 1;\nlet y = 2;\n```",
        &endpoints,
        &images,
    );
    assert_eq!(
        press_at(
            &mut harness,
            &mut frame,
            Point::new(14.5, 14.0 + 16.0 + 8.0)
        ),
        Some(TextPos::new(0, 11))
    );
    let let_ = measure_text("let", FONT_MONO, 12.0);
    assert_eq!(
        press_at(
            &mut harness,
            &mut frame,
            Point::new(14.0 + let_ + 0.3, 14.0 + 8.0)
        ),
        Some(TextPos::new(0, 3))
    );
}

/// What a press at `from`, a move to `to` and a release report.
fn drag_from(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, Message>,
    from: Point,
    to: Point,
) -> Vec<Message> {
    let mut published = Vec::new();
    for (at, event) in [
        (
            from,
            IcedEvent::Mouse(mouse::Event::CursorMoved { position: from }),
        ),
        (
            from,
            IcedEvent::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        ),
        (
            to,
            IcedEvent::Mouse(mouse::Event::CursorMoved { position: to }),
        ),
        (
            to,
            IcedEvent::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ),
    ] {
        published.extend(harness.event(frame, at, &event));
    }
    published
}

#[test]
fn a_click_on_a_link_or_mention_acts_and_a_drag_from_it_selects() {
    let mut harness = Harness::new();
    let (endpoints, images) = (endpoints(), Images::default());
    let middle = LINE / 2.0;
    // A link in iced's `rich_text`.
    let (mut frame, _) = frame_of(
        &mut harness,
        "see https://example.com/x",
        &endpoints,
        &images,
    );
    let link = Point::new(measure_text("see ", FONT_SANS, 16.0) + 10.0, middle);
    let clicked = drag_from(&mut harness, &mut frame, link, link);
    assert_eq!(
        clicked,
        vec![Message::LinkClicked("https://example.com/x".to_owned())],
        "a click opens the link and selects nothing"
    );
    let dragged = drag_from(
        &mut harness,
        &mut frame,
        link,
        Point::new(link.x + 30.0, middle),
    );
    assert!(
        matches!(
            dragged.as_slice(),
            [
                Message::Select(Event::Press {
                    clicks: Clicks::Single,
                    ..
                }),
                Message::Select(Event::Drag(_))
            ]
        ),
        "a drag selects and does not open the link: {dragged:?}"
    );
    // A move within the threshold is still a click.
    let nudged = drag_from(
        &mut harness,
        &mut frame,
        link,
        Point::new(link.x + 3.0, middle),
    );
    assert_eq!(
        nudged,
        vec![Message::LinkClicked("https://example.com/x".to_owned())]
    );
    assert_eq!(
        hover(&mut harness, &mut frame, link),
        mouse::Interaction::Pointer
    );
    assert_eq!(
        hover(&mut harness, &mut frame, Point::new(5.0, middle)),
        mouse::Interaction::Text
    );

    // A mention in the inline flow: a click opens the profile, a drag selects.
    let (mut frame, spans) = frame_of(&mut harness, "hi <@1> there", &endpoints, &images);
    let layout = flow(&spans);
    let pill = layout
        .fragments
        .iter()
        .find(|fragment| spans[fragment.run].user.is_some())
        .expect("the mention's pill")
        .bounds;
    let on_pill = Point::new(pill.x + pill.width / 2.0, middle);
    let clicked = drag_from(&mut harness, &mut frame, on_pill, on_pill);
    assert!(
        matches!(clicked.as_slice(), [Message::UserPopout { user_id, .. }] if user_id.0 == 1),
        "{clicked:?}"
    );
    let dragged = drag_from(
        &mut harness,
        &mut frame,
        on_pill,
        Point::new(on_pill.x + 40.0, middle),
    );
    assert!(
        matches!(
            dragged.as_slice(),
            [
                Message::Select(Event::Press { .. }),
                Message::Select(Event::Drag(_))
            ]
        ),
        "{dragged:?}"
    );
    assert_eq!(
        hover(&mut harness, &mut frame, on_pill),
        mouse::Interaction::Pointer
    );
    assert_eq!(
        hover(&mut harness, &mut frame, Point::new(3.0, middle)),
        mouse::Interaction::Text
    );
}

/// The pointer's look once it moved to `at`.
fn hover(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, Message>,
    at: Point,
) -> mouse::Interaction {
    harness.event(
        frame,
        at,
        &IcedEvent::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    harness.interaction(frame, at)
}

/// "Release checklist", a thread of #general the user joined.
const THREAD: Snowflake = Snowflake(1_554_256_794_769_948_672);
const IN_CHANNEL: u64 = 1_554_260_100_000_000_001;
const IN_THREAD: u64 = 1_554_260_100_000_000_002;
const WINDOW: Size = Size::new(1600.0, 900.0);

fn adas(channel: Snowflake, id: u64, content: &str) -> ProtoMessage {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": content,
        "timestamp": "2026-11-11T14:00:00.000Z",
    }))
    .expect("a message")
}

/// #general with one message of ada's, the thread open in the side panel with another.
fn app() -> App {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![adas(GENERAL, IN_CHANNEL, "words in the channel")],
    }));
    user(&mut app, UserAction::OpenThread(THREAD));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: THREAD,
        before: None,
        items: vec![adas(THREAD, IN_THREAD, "words in the thread")],
    }));
    app
}

/// The main screen as the window runs it, frame after frame: the widget tree is kept, and
/// what the widgets publish goes through `main::update`.
struct Screen {
    harness: Harness,
    tree: Option<Tree>,
    local: Local,
    app: App,
}

impl Screen {
    fn new(app: App) -> Self {
        let mut local = Local::default();
        local.account.messages.sync(&app);
        local.account.threads.sync(&app, &local.account.messages);
        Self {
            harness: Harness::sized(WINDOW),
            tree: None,
            local,
            app,
        }
    }

    /// One frame with `events` at `at`: the texts it shows, and what was published.
    fn frame(
        &mut self,
        at: Point,
        events: &[IcedEvent],
    ) -> (Vec<(String, Rectangle)>, Vec<main::Message>) {
        let model = main::model(&self.app);
        let (placed, published) = {
            let view = text_selection::root(
                main::view(
                    &model,
                    &main::RailModel::solo(&self.app),
                    &self.local,
                    &self.app,
                ),
                main::text_selection_active(&self.local),
                main::Message::TextSelection,
            );
            let mut frame = match self.tree.take() {
                Some(tree) => self.harness.frame_after(view, tree),
                None => self.harness.frame(view),
            };
            let mut published = Vec::new();
            for event in events {
                published.extend(self.harness.event(&mut frame, at, event));
            }
            let placed = self.harness.placed(&mut frame);
            self.tree = Some(frame.into_tree());
            (placed, published)
        };
        for message in published.clone() {
            for action in main::update(&mut self.local, message, &self.app) {
                self.app.apply(CoreEvent::User(action));
            }
            self.local.account.messages.sync(&self.app);
            self.local
                .account
                .threads
                .sync(&self.app, &self.local.account.messages);
        }
        (placed, published)
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            let redraw = IcedEvent::Window(iced::window::Event::RedrawRequested(
                std::time::Instant::now(),
            ));
            self.frame(Point::ORIGIN, &[redraw]);
        }
    }

    /// Where the first line of a message's text is: under its author's name, the
    /// `index`th one from the left.
    fn text_line(&mut self, index: usize) -> Point {
        let (placed, _) = self.frame(Point::ORIGIN, &[]);
        let mut names: Vec<Rectangle> = placed
            .into_iter()
            .filter(|(text, _)| text == "ada")
            .map(|(_, bounds)| bounds)
            .collect();
        names.sort_by(|a, b| a.x.total_cmp(&b.x));
        let name = names.get(index).copied().unwrap_or_else(|| {
            panic!("ada's name, {index}: {names:?}");
        });
        Point::new(name.x, name.y + name.height + LINE / 2.0)
    }

    /// A drag from `from` to `to`, a frame per step.
    fn drag(&mut self, from: Point, to: Point) {
        self.frame(
            from,
            &[
                IcedEvent::Mouse(mouse::Event::CursorMoved { position: from }),
                IcedEvent::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            ],
        );
        self.frame(
            to,
            &[IcedEvent::Mouse(mouse::Event::CursorMoved { position: to })],
        );
        self.frame(
            to,
            &[IcedEvent::Mouse(mouse::Event::ButtonReleased(
                mouse::Button::Left,
            ))],
        );
    }

    fn selected(&self) -> Option<String> {
        main::selected_text(&self.local, &self.app).map(text_selection::SelectedText::into_string)
    }
}

#[test]
fn drags_select_in_the_channel_and_in_the_thread_panel() {
    let mut screen = Screen::new(app());
    screen.settle();
    // The channel's message is left of the panel's.
    let channel = screen.text_line(0);
    let words = measure_text("words", FONT_SANS, 16.0);
    screen.drag(
        Point::new(channel.x + 0.5, channel.y),
        Point::new(channel.x + words + 0.3, channel.y),
    );
    assert_eq!(screen.selected().as_deref(), Some("words"));
    let selection = screen
        .local
        .account
        .messages
        .text_selection()
        .expect("the channel's");
    assert_eq!(
        (selection.list, selection.message),
        (List::Channel, Snowflake(IN_CHANNEL))
    );
    assert!(!selection.dragging);

    // In the panel: it replaces the channel's.
    let panel = screen.text_line(1);
    screen.drag(
        Point::new(panel.x + 0.5, panel.y),
        Point::new(panel.x + words + 0.3, panel.y),
    );
    assert_eq!(screen.local.account.messages.text_selection(), None);
    let selection = screen
        .local
        .account
        .threads
        .panel
        .chat
        .text_selection()
        .expect("the panel's");
    assert_eq!(
        (selection.list, selection.message),
        (List::ThreadPanel, Snowflake(IN_THREAD))
    );
    assert_eq!(screen.selected().as_deref(), Some("words"));

    // Dragged far below and right of the message: to its last character.
    screen.drag(
        Point::new(panel.x + 0.5, panel.y),
        Point::new(WINDOW.width - 2.0, WINDOW.height - 2.0),
    );
    assert_eq!(screen.selected().as_deref(), Some("words in the thread"));
    // Dragged far above: to its first character.
    let thread = measure_text("words in", FONT_SANS, 16.0);
    screen.drag(
        Point::new(panel.x + thread + 0.3, panel.y),
        Point::new(panel.x + 200.0, 2.0),
    );
    assert_eq!(screen.selected().as_deref(), Some("words in"));

    // A double click selects a word (away from the last press, which would count).
    let at = Point::new(panel.x + 2.0, panel.y);
    for _ in 0..2 {
        screen.frame(
            at,
            &[
                IcedEvent::Mouse(mouse::Event::CursorMoved { position: at }),
                IcedEvent::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                IcedEvent::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
        );
    }
    assert_eq!(screen.selected().as_deref(), Some("words"));

    // A press that starts no selection (on the channel header, far from any text) clears it.
    let (_, published) = screen.frame(
        Point::new(WINDOW.width - 300.0, 20.0),
        &[IcedEvent::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        ))],
    );
    assert!(published.contains(&main::Message::TextSelection(Root::Pressed)));
    assert_eq!(screen.selected(), None);
    assert!(!main::text_selection_active(&screen.local));
}

/// Ctrl+C.
fn ctrl_c() -> IcedEvent {
    IcedEvent::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Character("c".into()),
        modified_key: keyboard::Key::Character("c".into()),
        physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyC),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::CTRL,
        text: None,
        repeat: false,
    })
}

#[test]
fn ctrl_c_copies_unless_a_text_box_copies_its_own_selection() {
    use iced::widget::{column, text_editor};

    let mut harness = Harness::new();
    let mut content = text_editor::Content::with_text("typed text");
    content.perform(text_editor::Action::SelectAll);
    let view = |content| {
        text_selection::root(
            column![text_editor(content).on_action(|_| Root::Released)].into(),
            true,
            |root| root,
        )
    };
    let mut frame = harness.frame(view(&content));
    // Nothing focused: Ctrl+C is the selection's.
    let copied = harness.event(&mut frame, Point::new(5.0, 5.0), &ctrl_c());
    assert_eq!(copied, vec![Root::Copy]);
    // The text box focused, with a selection of its own: it copies, the selection does not.
    let pressed = harness.event(
        &mut frame,
        Point::new(5.0, 5.0),
        &IcedEvent::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    );
    assert!(pressed.contains(&Root::Pressed), "{pressed:?}");
    harness.event(
        &mut frame,
        Point::new(5.0, 5.0),
        &IcedEvent::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    );
    let mut content = text_editor::Content::with_text("typed text");
    content.perform(text_editor::Action::SelectAll);
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(&content), tree);
    let copied = harness.event(&mut frame, Point::new(5.0, 5.0), &ctrl_c());
    assert!(!copied.contains(&Root::Copy), "{copied:?}");
}

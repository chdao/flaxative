//! The hover card of a streaming participant in the sidebar, and the double click that
//! watches (`fork:fluxer_app/src/features/voice/components/{StreamWatchHoverPopout.tsx,
//! StreamWatchHoverCard.{tsx,module.css}}`, `features/voice/hooks/useStreamWatchDoubleClick.ts`).
//!
//! A streaming participant's row ([`row`]) opens the card after the cursor has rested on it
//! for [`OPEN_DELAY`], and the card closes [`CLOSE_DELAY`] after the cursor has left both the
//! row and the card (Floating UI's `useHover` with `delay: {open: 200, close: 150}`; the card
//! is 16 px right of the row, so the cursor crosses the gap within the delay, as the
//! original's `safePolygon` lets it). Opening it asks the store for the stream's preview
//! (`UserAction::RequestStreamPreview`); the card shows the preview from the `FrameBus`
//! (dimmed, `brightness(0.6)`) or "No preview yet", and "Watch stream" / "Watching stream" /
//! "You're streaming!".
//!
//! Which card is open is view state ([`State`], in `Local`), and the card is drawn over the
//! main screen by [`over`], so that it is part of the frame (the screenshot tests draw no
//! iced overlays). The delays are kept by the row and the card themselves ([`HoverTimer`]):
//! they ask iced for a redraw when a delay ends and publish when it has.
//!
//! A double click (two presses within [`DOUBLE_CLICK_WINDOW`]) on a streaming row watches
//! the stream. The first press opens the participant's profile as on any row, so the second
//! one lands on the profile's backdrop: [`State::backdrop_press`] turns that press into the
//! watch, as the original closes its popouts and watches (`PopoutCommands.closeAll()`).

use std::time::{Duration, Instant};

use flaxative_core::voice::stream::preview_state;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use flaxative_video::{FrameBus, VideoKey};
use fluxer_proto::stream::StreamKey;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::widget::{Column, Row, button, column, container, mouse_area, space, stack, svg, text};
use iced::{
    Center, Color, Element as IcedElement, Event, Fill, Length, Padding, Pixels, Point, Rectangle,
    Shadow, Size, Vector, border, mouse, window,
};

use super::call::{VOICE_SURFACE_0, VOICE_SURFACE_2, text_align_x};
use crate::Element;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::video::{Fit, video};

/// `useHover`'s `delay.open`.
pub const OPEN_DELAY: Duration = Duration::from_millis(200);
/// `useHover`'s `delay.close`.
pub const CLOSE_DELAY: Duration = Duration::from_millis(150);
/// `useStreamWatchDoubleClick.ts`: a second press within 300 ms watches.
pub const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(300);

/// `WATCH_STREAM_DESCRIPTOR`.
pub const WATCH_STREAM: &str = msg!("Watch stream");
/// `WATCHING_STREAM_DESCRIPTOR`.
pub const WATCHING_STREAM: &str = msg!("Watching stream");
/// `YOU_RE_STREAMING_DESCRIPTOR`, on the card of this client's own share.
pub const YOURE_STREAMING: &str = msg!("You're streaming!");
/// `NO_PREVIEW_YET_DESCRIPTOR`.
pub const NO_PREVIEW_YET: &str = msg!("No preview yet");
/// `DOUBLE_CLICK_A_STREAMING_USER_IN_THE_PARTICIPANT_DESCRIPTOR`, under the button while
/// the stream is not watched.
pub const PROTIP: &str = msg!("Double-click someone to watch their stream.");

/// `offset(16)` of the popout's middleware.
const OFFSET: f32 = 16.0;
/// `shift({padding: 8})`.
const SHIFT_PADDING: f32 = 8.0;
/// `.variantList { width: 15rem }`.
pub const CARD_WIDTH: f32 = 240.0;
/// `.card { border-radius: var(--radius-md) }`.
const CARD_RADIUS: f32 = 6.0;
/// `.previewList { height: 7.5rem }`.
const PREVIEW_HEIGHT: f32 = 120.0;
/// `.previewImage { filter: brightness(0.6) }`: black at 40 % over the image.
const PREVIEW_DIM: f32 = 0.4;
/// `.previewFallback { font-size: 0.85rem; padding: 0.75rem }`.
const FALLBACK_SIZE: f32 = 13.6;
const FALLBACK_PADDING: f32 = 12.0;
/// `.actionRow { padding: 0.75rem 0.85rem }`.
const ACTION_PADDING: Padding = Padding {
    top: 12.0,
    right: 13.6,
    bottom: 12.0,
    left: 13.6,
};
/// `--voice-surface-3: #232326` (`VoiceCallView.module.css`), the action row.
const VOICE_SURFACE_3: Color = palette::voice_call::SURFACE_3;
/// The `Button` of the action row: `.button { height: 2.25rem }`, `.listButton {
/// font-size: 0.875rem; font-weight: 600; padding: 0.5rem 1rem }`, the icon 18 px.
const BUTTON_HEIGHT: f32 = 36.0;
const BUTTON_LABEL_SIZE: f32 = 14.0;
const BUTTON_PADDING: Padding = Padding {
    top: 8.0,
    right: 16.0,
    bottom: 8.0,
    left: 16.0,
};
const BUTTON_ICON_SIZE: f32 = 18.0;
/// The `Button`'s gap between the icon and the label.
const BUTTON_GAP: f32 = 8.0;
/// `.protipRow { margin-top: 0.4rem }`, `.protipText { font-size: 0.7rem; line-height: 1.3 }`.
const PROTIP_MARGIN: f32 = 6.4;
const PROTIP_SIZE: f32 = 11.2;
const PROTIP_LINE_HEIGHT: f32 = 1.3;

/// The hover card and double-click state of the sidebar's streaming participants. View
/// state: it lives in the window.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// Where the stream previews are, once the shell has a frame bus (#237); without one,
    /// every card shows "No preview yet".
    pub frames: Option<FrameBus>,
    /// The open card.
    open: Option<Open>,
    /// The last press on a streaming row.
    clicks: DoubleClick,
}

/// An open card.
#[derive(Clone, Debug, PartialEq)]
struct Open {
    key: StreamKey,
    /// The row's bounds, in window coordinates.
    anchor: Rectangle,
    /// The cursor is on the row (it opened the card and has not been away for the delay).
    row: bool,
    /// The cursor is on the card.
    card: bool,
}

impl State {
    /// The stream whose card is open.
    #[must_use]
    pub fn open_key(&self) -> Option<&StreamKey> {
        self.open.as_ref().map(|open| &open.key)
    }

    /// Opens the card of `key` beside `anchor` (window coordinates), as if the cursor had
    /// rested on its row; `false` when it was open already. For the screenshot tests and
    /// the views that open it themselves.
    pub fn open(&mut self, key: StreamKey, anchor: Rectangle) -> bool {
        match &mut self.open {
            Some(open) if open.key == key => {
                open.anchor = anchor;
                open.row = true;
                false
            }
            _ => {
                self.open = Some(Open {
                    key,
                    anchor,
                    row: true,
                    card: false,
                });
                true
            }
        }
    }

    /// A press on what covers the screen after the first press of a double click (the
    /// profile popout's backdrop), now: the stream to watch when it completes a double click
    /// on that stream's row and the open profile is its sharer's.
    pub fn backdrop_press(&mut self, app: &App) -> Option<StreamKey> {
        let key = self.clicks.elsewhere(Instant::now())?;
        let sharer = app
            .voice
            .states
            .by_connection(&key.connection_id)
            .map(|state| state.user_id);
        let profile = app.profiles.open.as_ref().map(|open| open.key.user_id);
        (sharer.is_some() && sharer == profile).then_some(key)
    }
}

/// What happens on the rows and the card.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The cursor rested on the row of `key` (at `anchor`, window coordinates): open its
    /// card.
    Open { key: StreamKey, anchor: Rectangle },
    /// The cursor has been away from the row of `key` for [`CLOSE_DELAY`].
    RowAway(StreamKey),
    /// The cursor is on the card.
    CardEntered,
    /// The cursor has been away from the card of `key` for [`CLOSE_DELAY`].
    CardAway(StreamKey),
    /// The row of `key` was pressed (the first or the second press of a double click).
    Pressed(StreamKey),
    /// "Watch stream" on the card.
    Watch(StreamKey),
}

/// Applies `message` to `state` and says what the store has to be told.
pub fn update(state: &mut State, message: Message) -> Vec<UserAction> {
    match message {
        Message::Open { key, anchor } => {
            if state.open(key.clone(), anchor) {
                vec![UserAction::RequestStreamPreview(key)]
            } else {
                Vec::new()
            }
        }
        Message::RowAway(key) => {
            if let Some(open) = state.open.as_mut().filter(|open| open.key == key) {
                open.row = false;
                if !open.card {
                    state.open = None;
                }
            }
            Vec::new()
        }
        Message::CardEntered => {
            if let Some(open) = state.open.as_mut() {
                open.card = true;
            }
            Vec::new()
        }
        Message::CardAway(key) => {
            if let Some(open) = state.open.as_mut().filter(|open| open.key == key) {
                open.card = false;
                if !open.row {
                    state.open = None;
                }
            }
            Vec::new()
        }
        Message::Pressed(key) => {
            if state.clicks.press(&key, Instant::now()) {
                state.open = None;
                watch_actions(key)
            } else {
                Vec::new()
            }
        }
        Message::Watch(key) => {
            state.open = None;
            watch_actions(key)
        }
    }
}

/// Watching from the sidebar (the card's button, the double click): watch the stream and
/// open its channel, whose call view then focuses it ([`super::call::State::sync`]), as
/// the original's `openAndWatchStream` → `applyStreamWatchFocus` selects the stream's
/// channel (#613).
#[must_use]
pub fn watch_actions(key: StreamKey) -> Vec<UserAction> {
    let mut actions = vec![UserAction::WatchStream(key.clone())];
    if let Some(channel_id) = key.channel_id {
        actions.push(UserAction::SelectGuild(key.guild_id()));
        actions.push(UserAction::SelectChannel(channel_id));
    }
    actions
}

/// The presses of a double click (`useStreamWatchDoubleClick.ts`): two on the same
/// streaming row within [`DOUBLE_CLICK_WINDOW`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DoubleClick {
    last: Option<(StreamKey, Instant)>,
}

impl DoubleClick {
    /// A press on the row of `key` at `at`: whether it completes a double click. A press
    /// that does starts no new one (a third press is the first of the next).
    pub fn press(&mut self, key: &StreamKey, at: Instant) -> bool {
        match self.last.take() {
            Some((last, when))
                if last == *key && at.saturating_duration_since(when) < DOUBLE_CLICK_WINDOW =>
            {
                true
            }
            _ => {
                self.last = Some((key.clone(), at));
                false
            }
        }
    }

    /// A press at `at` that did not reach a row because the first press opened something
    /// over it: the stream of that first press, when within the window.
    pub fn elsewhere(&mut self, at: Instant) -> Option<StreamKey> {
        let (key, when) = self.last.take()?;
        (at.saturating_duration_since(when) < DOUBLE_CLICK_WINDOW).then_some(key)
    }
}

/// What the cursor did, as far as a hover delay goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverChange {
    /// It has rested on the target for the open delay.
    Opened,
    /// After [`HoverChange::Opened`], it has been away for the close delay.
    Away,
}

/// Where the cursor is with respect to a hover target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Entering(Instant),
    Inside,
    Leaving(Instant),
}

/// The open and close delays of a hover target (Floating UI's `useHover` delays): the
/// testable half of [`row`] and of the card's hover handling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoverTimer {
    open_delay: Duration,
    close_delay: Duration,
    phase: Phase,
}

impl HoverTimer {
    #[must_use]
    pub fn new(open_delay: Duration, close_delay: Duration) -> Self {
        HoverTimer {
            open_delay,
            close_delay,
            phase: Phase::Idle,
        }
    }

    /// The cursor is over the target (or not) at `now`: what that changes, and when to look
    /// again (a delay is running).
    pub fn step(&mut self, over: bool, now: Instant) -> (Option<HoverChange>, Option<Instant>) {
        match (self.phase, over) {
            (Phase::Idle, true) => {
                self.phase = Phase::Entering(now);
                self.step(true, now)
            }
            (Phase::Idle, false) | (Phase::Inside, true) => (None, None),
            (Phase::Entering(_), false) => {
                self.phase = Phase::Idle;
                (None, None)
            }
            (Phase::Entering(since), true) => {
                let due = since + self.open_delay;
                if now >= due {
                    self.phase = Phase::Inside;
                    (Some(HoverChange::Opened), None)
                } else {
                    (None, Some(due))
                }
            }
            (Phase::Inside, false) => {
                self.phase = Phase::Leaving(now);
                self.step(false, now)
            }
            (Phase::Leaving(_), true) => {
                self.phase = Phase::Inside;
                (None, None)
            }
            (Phase::Leaving(since), false) => {
                let due = since + self.close_delay;
                if now >= due {
                    self.phase = Phase::Idle;
                    (Some(HoverChange::Away), None)
                } else {
                    (None, Some(due))
                }
            }
        }
    }
}

/// The row of a streaming participant: opens the card of `key` when the cursor rests on
/// it, reports when it has left, and reports presses for the double click. A press goes on
/// to what wraps the row (the profile popout's trigger).
pub fn row<'a, M: Clone + 'a>(
    content: Element<'a, M>,
    key: StreamKey,
    wrap: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let away = wrap(Message::RowAway(key.clone()));
    let press = wrap(Message::Pressed(key.clone()));
    let open = move |anchor| {
        wrap(Message::Open {
            key: key.clone(),
            anchor,
        })
    };
    IcedElement::new(Hover {
        content,
        timer: HoverTimer::new(OPEN_DELAY, CLOSE_DELAY),
        on_open: Box::new(open),
        on_away: away,
        on_press: Some(press),
    })
}

/// What the card shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardModel {
    pub key: StreamKey,
    /// This connection's own share.
    pub own: bool,
    /// This connection watches the stream.
    pub watching: bool,
    /// The button's label.
    pub label: &'static str,
    /// The button (and the preview) watch; off for the own share and one already watched.
    pub watch_enabled: bool,
    /// The preview's key on the frame bus, when an image of it has been fetched and the
    /// server still has one; `None` shows "No preview yet".
    pub preview: Option<VideoKey>,
    /// The double-click hint under the button: shown while the stream is not watched.
    pub protip: bool,
}

/// The card of `key` (`StreamWatchHoverPopout.tsx`: the labels and what is disabled).
#[must_use]
pub fn card_model(app: &App, key: &StreamKey, frames: Option<&FrameBus>) -> CardModel {
    let own = app.voice.connection.connection_id() == Some(key.connection_id.as_str());
    let watching = app.voice.streams.is_watching(key);
    let label = t(if own {
        YOURE_STREAMING
    } else if watching {
        WATCHING_STREAM
    } else {
        WATCH_STREAM
    });
    let state = preview_state(app, key);
    let preview_key = VideoKey::Preview {
        stream_key: key.to_string(),
    };
    let preview = (state.version > 0
        && !state.missing
        && frames.is_some_and(|bus| bus.generation(&preview_key).is_some()))
    .then_some(preview_key);
    CardModel {
        key: key.clone(),
        own,
        watching,
        label,
        watch_enabled: !own && !watching,
        preview,
        protip: !watching,
    }
}

/// The card (`StreamWatchHoverCard` with `variant = 'list'`).
pub fn card<'a>(model: &CardModel, frames: Option<&'a FrameBus>) -> Element<'a, Message> {
    let watch = model
        .watch_enabled
        .then(|| Message::Watch(model.key.clone()));

    let picture: Element<'a, Message> = match (frames, &model.preview) {
        (Some(bus), Some(preview)) => stack![
            container(video(bus, preview.clone(), Fit::Contain))
                .width(Fill)
                .height(Fill)
                .style(|_theme: &Theme| container::Style {
                    background: Some(VOICE_SURFACE_0.into()),
                    ..container::Style::default()
                }),
            container(space())
                .width(Fill)
                .height(Fill)
                .style(|_theme: &Theme| container::Style {
                    background: Some(palette::scrim(PREVIEW_DIM).into()),
                    ..container::Style::default()
                }),
        ]
        .into(),
        _ => container(text_align_x(
            text(t(NO_PREVIEW_YET))
                .size(FALLBACK_SIZE)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
            Center,
        ))
        .center(Fill)
        .padding(FALLBACK_PADDING)
        .into(),
    };
    let preview = container(picture)
        .width(Fill)
        .height(PREVIEW_HEIGHT)
        .style(|_theme: &Theme| container::Style {
            background: Some(VOICE_SURFACE_2.into()),
            ..container::Style::default()
        });
    let preview: Element<'a, Message> = match watch.clone() {
        Some(watch) => mouse_area(preview)
            .on_press(watch)
            .interaction(mouse::Interaction::Pointer)
            .into(),
        None => preview.into(),
    };

    let icon = svg(icons::svg(IconName::MonitorPlay))
        .width(BUTTON_ICON_SIZE)
        .height(BUTTON_ICON_SIZE)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().brand_primary_fill),
        });
    let label = text(model.label)
        .size(BUTTON_LABEL_SIZE)
        .font(FONT_SANS_SEMIBOLD)
        .line_height(Pixels(BUTTON_ICON_SIZE));
    let watch_button = button(
        container(
            Row::new()
                .push(icon)
                .push(label)
                .spacing(BUTTON_GAP)
                .align_y(Center),
        )
        .center_x(Fill),
    )
    .width(Fill)
    .height(BUTTON_HEIGHT)
    .padding(BUTTON_PADDING)
    .style(palette::button::primary)
    .on_press_maybe(watch);

    let mut actions = Column::new().push(watch_button).width(Fill);
    if model.protip {
        actions = actions.push(
            container(crate::screens::login::centred(
                text(t(PROTIP))
                    .size(PROTIP_SIZE)
                    .line_height(PROTIP_LINE_HEIGHT)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_primary_muted),
                    }),
            ))
            .padding(Padding {
                top: PROTIP_MARGIN,
                ..Padding::ZERO
            }),
        );
    }
    let action_row = container(actions)
        .width(Fill)
        .padding(ACTION_PADDING)
        .style(|_theme: &Theme| container::Style {
            background: Some(VOICE_SURFACE_3.into()),
            ..container::Style::default()
        });

    container(column![preview, action_row])
        .width(CARD_WIDTH)
        .clip(true)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            text_color: Some(theme.colors().text_primary),
            border: border::rounded(CARD_RADIUS),
            // `--shadow-lg`'s first layer: `0 4px 8px rgba(0, 0, 0, 0.15)`.
            shadow: Shadow {
                color: palette::shadow(0.15),
                offset: Vector::new(0.0, 4.0),
                blur_radius: 8.0,
            },
            ..container::Style::default()
        })
        .into()
}

/// `base` with the open card over it, beside its row. Always a stack of two, so the base
/// keeps its widget state when the card opens and closes.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    state: &'a State,
    app: &App,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let layer: Element<'a, M> = match &state.open {
        Some(open) => {
            let model = card_model(app, &open.key, state.frames.as_ref());
            let away = wrap(Message::CardAway(open.key.clone()));
            let entered = wrap(Message::CardEntered);
            let hovered: Element<'a, M> = IcedElement::new(Hover {
                content: card(&model, state.frames.as_ref()).map(wrap),
                timer: HoverTimer::new(Duration::ZERO, CLOSE_DELAY),
                on_open: Box::new(move |_| entered.clone()),
                on_away: away,
                on_press: None,
            });
            IcedElement::new(Beside {
                content: hovered,
                anchor: open.anchor,
                place,
            })
        }
        None => space().into(),
    };
    stack![base, layer].width(Fill).height(Fill).into()
}

/// Where the card goes for a row at `anchor` in a window of `window`: `right` of the row,
/// centred on it, 16 px away (`offset(16)`), flipped to the left when it does not fit
/// (`flip()`), shifted to stay 8 px inside the window (`shift({padding: 8})`).
#[must_use]
pub fn place(anchor: Rectangle, size: Size, window: Size) -> Point {
    let right = anchor.x + anchor.width + OFFSET;
    let left = anchor.x - OFFSET - size.width;
    let x = if right + size.width > window.width - SHIFT_PADDING && left >= SHIFT_PADDING {
        left
    } else {
        right
    };
    let y = anchor.y + (anchor.height - size.height) / 2.0;
    let clamp = |value: f32, low: f32, high: f32| value.min(high).max(low);
    Point::new(
        clamp(x, SHIFT_PADDING, window.width - SHIFT_PADDING - size.width),
        clamp(
            y,
            SHIFT_PADDING,
            window.height - SHIFT_PADDING - size.height,
        ),
    )
}

// --- Widgets ----------------------------------------------------------------------------

/// Content with a hover delay: publishes `on_open` with its bounds (window coordinates)
/// once the cursor has rested on it, `on_away` once the cursor has been away after that,
/// and `on_press` on a left press over it (without taking the press).
struct Hover<'a, M> {
    content: Element<'a, M>,
    timer: HoverTimer,
    on_open: Box<dyn Fn(Rectangle) -> M + 'a>,
    on_away: M,
    on_press: Option<M>,
}

/// The widget's memory: its timer, and the window position minus the position iced
/// reports (a scrolled list's offset), from the last pointer move.
struct HoverState {
    timer: HoverTimer,
    offset: Vector,
}

impl<M: Clone> Widget<M, Theme, iced::Renderer> for Hover<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<HoverState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(HoverState {
            timer: self.timer,
            offset: Vector::ZERO,
        })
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

        let bounds = layout.bounds();
        let state: &mut HoverState = tree.state.downcast_mut();
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event
            && let Some(local) = cursor.position()
        {
            state.offset = *position - local;
        }
        let now = match event {
            Event::Window(window::Event::RedrawRequested(at)) => Some(*at),
            Event::Mouse(_) => Some(Instant::now()),
            _ => None,
        };
        if let Some(now) = now {
            let (change, wake) = state.timer.step(cursor.is_over(bounds), now);
            match change {
                Some(HoverChange::Opened) => shell.publish((self.on_open)(bounds + state.offset)),
                Some(HoverChange::Away) => shell.publish(self.on_away.clone()),
                None => {}
            }
            if let Some(wake) = wake {
                shell.request_redraw_at(wake);
            }
        }

        if !shell.is_event_captured()
            && let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event
            && cursor.is_over(bounds)
            && let Some(press) = &self.on_press
        {
            shell.publish(press.clone());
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

/// `content` with a hover delay (the row's and the card's): publishes `on_open` with its
/// bounds in window coordinates once the cursor has rested on it for `open_delay`, and
/// `on_away` once the cursor has then been away for `close_delay`. Clicks go to the content.
/// The stream spectators' slot and popout use it too (Daily use 38).
pub fn hover_target<'a, M: Clone + 'a>(
    content: Element<'a, M>,
    open_delay: Duration,
    close_delay: Duration,
    on_open: impl Fn(Rectangle) -> M + 'a,
    on_away: M,
) -> Element<'a, M> {
    IcedElement::new(Hover {
        content,
        timer: HoverTimer::new(open_delay, close_delay),
        on_open: Box::new(on_open),
        on_away,
        on_press: None,
    })
}

/// A layer the size of the screen with `content` at `place(anchor, content size, screen
/// size)`; it takes the cursor and presses only where the content is.
pub fn placed<'a, M: 'a>(
    content: Element<'a, M>,
    anchor: Rectangle,
    place: fn(Rectangle, Size, Size) -> Point,
) -> Element<'a, M> {
    IcedElement::new(Beside {
        content,
        anchor,
        place,
    })
}

/// Lays its content out at `place` (the card's: [`place`]) within the bounds it is given
/// (the whole screen), and takes the cursor only where the content is.
struct Beside<'a, M> {
    content: Element<'a, M>,
    anchor: Rectangle,
    place: fn(Rectangle, Size, Size) -> Point,
}

impl<M> Widget<M, Theme, iced::Renderer> for Beside<'_, M> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let bounds = limits.width(Fill).height(Fill).max();
        let node = self.content.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &layout::Limits::new(Size::ZERO, bounds),
        );
        let position = (self.place)(self.anchor, node.size(), bounds);
        layout::Node::with_children(bounds, vec![node.move_to(position)])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child) = layout.children().next() {
            self.content
                .as_widget_mut()
                .operate(&mut tree.children[0], child, renderer, operation);
        }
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
        if let Some(child) = layout.children().next() {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                child,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
            // The card is opaque: a press on it goes no further down.
            if !shell.is_event_captured()
                && let Event::Mouse(mouse::Event::ButtonPressed(_)) = event
                && cursor.is_over(child.bounds())
            {
                shell.capture_event();
            }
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
        let Some(child) = layout.children().next() else {
            return mouse::Interaction::None;
        };
        if !cursor.is_over(child.bounds()) {
            return mouse::Interaction::None;
        }
        // Over the card, whatever its own parts say: what is under it must not see the
        // cursor (the stack lets the layers below see it only when this is `None`).
        match self.content.as_widget().mouse_interaction(
            &tree.children[0],
            child,
            cursor,
            viewport,
            renderer,
        ) {
            mouse::Interaction::None => mouse::Interaction::Idle,
            interaction => interaction,
        }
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
        if let Some(child) = layout.children().next() {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child,
                cursor,
                viewport,
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        let child = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            child,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use fluxer_proto::Snowflake;

    use super::*;

    fn key(connection: &str) -> StreamKey {
        StreamKey::new(Some(Snowflake(1)), Some(Snowflake(2)), connection)
    }

    #[test]
    fn hover_opens_after_200ms_and_closes_150ms_after_leaving() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut timer = HoverTimer::new(OPEN_DELAY, CLOSE_DELAY);
        assert_eq!(timer.step(false, t0), (None, None));
        assert_eq!(timer.step(true, t0), (None, Some(ms(200))));
        assert_eq!(timer.step(true, ms(199)), (None, Some(ms(200))));
        assert_eq!(timer.step(true, ms(200)), (Some(HoverChange::Opened), None));
        assert_eq!(timer.step(true, ms(400)), (None, None));
        assert_eq!(timer.step(false, ms(500)), (None, Some(ms(650))));
        // Back within the delay: still open, nothing reported.
        assert_eq!(timer.step(true, ms(600)), (None, None));
        assert_eq!(timer.step(false, ms(700)), (None, Some(ms(850))));
        assert_eq!(timer.step(false, ms(849)), (None, Some(ms(850))));
        assert_eq!(timer.step(false, ms(850)), (Some(HoverChange::Away), None));
        assert_eq!(timer.step(false, ms(900)), (None, None));

        // Passing by: entering and leaving within the open delay reports nothing.
        let mut timer = HoverTimer::new(OPEN_DELAY, CLOSE_DELAY);
        assert_eq!(timer.step(true, t0), (None, Some(ms(200))));
        assert_eq!(timer.step(false, ms(100)), (None, None));
        assert_eq!(timer.step(false, ms(1000)), (None, None));

        // Without an open delay (the card): reported at once.
        let mut timer = HoverTimer::new(Duration::ZERO, CLOSE_DELAY);
        assert_eq!(timer.step(true, t0), (Some(HoverChange::Opened), None));
    }

    #[test]
    fn double_click_is_two_presses_within_300ms_on_one_row() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let (ada, bob) = (key("ada"), key("bob"));
        let mut clicks = DoubleClick::default();
        assert!(!clicks.press(&ada, t0));
        assert!(clicks.press(&ada, ms(299)));
        // The third press starts over.
        assert!(!clicks.press(&ada, ms(350)));
        assert!(!clicks.press(&ada, ms(650)), "300 ms is too late");
        assert!(!clicks.press(&bob, ms(700)), "another row");
        assert!(clicks.press(&bob, ms(800)));

        // The second press on the popout the first one opened.
        let mut clicks = DoubleClick::default();
        assert_eq!(clicks.elsewhere(t0), None);
        assert!(!clicks.press(&ada, t0));
        assert_eq!(clicks.elsewhere(ms(120)), Some(ada.clone()));
        assert_eq!(clicks.elsewhere(ms(130)), None, "used up");
        assert!(!clicks.press(&ada, ms(200)));
        assert_eq!(clicks.elsewhere(ms(500)), None, "too late");
    }

    #[test]
    fn card_opens_once_and_closes_when_the_cursor_has_left_both() {
        let mut state = State::default();
        let anchor = Rectangle::new(Point::new(80.0, 200.0), Size::new(300.0, 28.0));
        let open = Message::Open {
            key: key("ada"),
            anchor,
        };
        let actions = update(&mut state, open.clone());
        assert!(
            matches!(actions.as_slice(), [UserAction::RequestStreamPreview(k)] if *k == key("ada"))
        );
        assert!(
            update(&mut state, open).is_empty(),
            "asked once per opening"
        );
        // Another row's leaving changes nothing.
        update(&mut state, Message::RowAway(key("bob")));
        assert_eq!(state.open_key(), Some(&key("ada")));
        update(&mut state, Message::CardEntered);
        update(&mut state, Message::RowAway(key("ada")));
        assert_eq!(state.open_key(), Some(&key("ada")));
        update(&mut state, Message::CardAway(key("ada")));
        assert_eq!(state.open_key(), None);

        // Watching from the card closes it.
        update(
            &mut state,
            Message::Open {
                key: key("ada"),
                anchor,
            },
        );
        let actions = update(&mut state, Message::Watch(key("ada")));
        // It watches and opens the stream's channel (#613).
        assert!(
            matches!(
                actions.as_slice(),
                [
                    UserAction::WatchStream(k),
                    UserAction::SelectGuild(Some(Snowflake(1))),
                    UserAction::SelectChannel(Snowflake(2)),
                ] if *k == key("ada")
            ),
            "{actions:?}"
        );
        assert_eq!(state.open_key(), None);
    }

    #[test]
    fn card_sits_right_of_the_row_or_flips() {
        let window = Size::new(1280.0, 720.0);
        let size = Size::new(CARD_WIDTH, 200.0);
        let row = Rectangle::new(Point::new(96.0, 300.0), Size::new(280.0, 28.0));
        assert_eq!(place(row, size, window), Point::new(392.0, 214.0));
        // Near the top: shifted down to the padding.
        let top = Rectangle::new(Point::new(96.0, 10.0), Size::new(280.0, 28.0));
        assert_eq!(place(top, size, window).y, SHIFT_PADDING);
        // No room on the right: on the left.
        let far = Rectangle::new(Point::new(1000.0, 300.0), Size::new(200.0, 28.0));
        assert_eq!(place(far, size, window).x, 1000.0 - OFFSET - CARD_WIDTH);
    }
}

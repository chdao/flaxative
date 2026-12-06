//! Spike (Desktop shell Task 1, #793): an `iced::daemon` with one window that hides and shows,
//! closes and reopens keeping its state, runs with no window while a subscription still
//! delivers messages, opens with saved placement, reports moves, resizes and maximise changes,
//! and hands its raw window handle out through `window::run`.
//!
//! Throw-away code: nothing in the product uses it. Its findings are in the crate README,
//! section "Window lifecycle"; `tests/daemon_lifecycle.rs` drives [`Spike::step`] without a
//! display.
//!
//! ```text
//! cargo run -p flaxative-ui --example daemon_lifecycle
//! ```
//!
//! Environment (all optional):
//!
//! - `SPIKE_SCRIPT=full` runs the scripted sequence below and exits; `hidden` starts with no
//!   window, shows it after 3 s and then runs `full`; `real-close` only shows the window
//!   again 6 s after start and exits at 9 s, for a close request sent from outside
//!   (`swaymsg kill`, the title bar's button).
//! - `SPIKE_START_HIDDEN=1` opens no window at start (the "start minimised" case).
//! - `SPIKE_SAVED=WxH[+X+Y][,max]` is the saved placement, e.g. `900x600+40+50,max`.
//! - `SPIKE_ON_CLOSE=quit` makes a close request end the daemon instead of hiding.
//!
//! The `full` script, in seconds after the window first opened: 2 focus the text field and
//! scroll the list to 300 px, 3 probe the focus and maximise, 4 unmaximise, 5 a close request (the same path as the
//! title bar's button), 8 show again (the counts of frames and seconds while hidden are
//! logged), 10 probe the focus again, 11 exit. Every step and window event is printed with
//! the milliseconds since start.

use std::time::{Duration, Instant};

use iced::futures::Stream;
use iced::widget::operation::{self, AbsoluteOffset};
use iced::widget::{button, column, row, scrollable, text, text_input};
use iced::window;
use iced::window::raw_window_handle::RawWindowHandle;
use iced::{Element, Point, Size, Subscription, Task};

/// The scrollable whose offset the spike keeps across a reopen.
pub const SCROLL_ID: &str = "spike-scroll";
/// The text field whose focus the spike probes before and after a reopen.
pub const INPUT_ID: &str = "spike-input";

/// The windowing system the window runs on: it decides what "hide" does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    X11,
    Wayland,
}

impl Platform {
    /// The guess before the window exists: winit takes Wayland when `WAYLAND_DISPLAY` is set.
    /// The raw window handle corrects it once the window is open ([`Message::Handle`]).
    pub fn guess() -> Self {
        if cfg!(windows) {
            Platform::Windows
        } else if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty()) {
            Platform::Wayland
        } else {
            Platform::X11
        }
    }

    /// Whether `window::set_mode(Hidden)` hides the window. On Wayland winit's `set_visible`
    /// is empty, so hiding is closing the window and showing is opening a new one.
    pub fn can_hide(self) -> bool {
        self != Platform::Wayland
    }
}

/// Where and how large the window is, as it would be saved and restored.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// The size while not maximised (logical pixels).
    pub size: Size,
    /// The top-left corner; `None` where the platform reports none (Wayland).
    pub position: Option<Point>,
    pub maximized: bool,
}

impl Default for Placement {
    fn default() -> Self {
        Placement {
            size: Size::new(1000.0, 700.0),
            position: None,
            maximized: false,
        }
    }
}

impl Placement {
    /// The window settings that open a window at this placement. A close request never ends
    /// anything on its own: the daemon decides (`exit_on_close_request: false`).
    pub fn settings(self, visible: bool) -> window::Settings {
        window::Settings {
            size: self.size,
            position: self
                .position
                .map_or(window::Position::Default, window::Position::Specific),
            maximized: self.maximized,
            visible,
            exit_on_close_request: false,
            ..window::Settings::default()
        }
    }

    /// Parses `WxH[+X+Y][,max]`.
    pub fn parse(value: &str) -> Option<Self> {
        let (geometry, maximized) = match value.strip_suffix(",max") {
            Some(geometry) => (geometry, true),
            None => (value, false),
        };
        let mut parts = geometry.split('+');
        let (w, h) = parts.next()?.split_once('x')?;
        let size = Size::new(w.parse().ok()?, h.parse().ok()?);
        let position = match (parts.next(), parts.next()) {
            (Some(x), Some(y)) => Some(Point::new(x.parse().ok()?, y.parse().ok()?)),
            _ => None,
        };
        Some(Placement {
            size,
            position,
            maximized,
        })
    }
}

/// What a close request does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnClose {
    /// Hide the window (close it on Wayland) and keep running: "close to tray".
    Hide,
    /// End the daemon.
    Quit,
}

/// A scripted sequence for the runs by hand, see the module documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Script {
    None,
    Full,
    Hidden,
    RealClose,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub platform: Platform,
    pub saved: Placement,
    pub start_hidden: bool,
    pub on_close: OnClose,
    pub script: Script,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            platform: Platform::guess(),
            saved: Placement::default(),
            start_hidden: false,
            on_close: OnClose::Hide,
            script: Script::None,
        }
    }
}

impl Config {
    pub fn from_env() -> Self {
        let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let script = match var("SPIKE_SCRIPT").as_deref() {
            Some("full") => Script::Full,
            Some("hidden") => Script::Hidden,
            Some("real-close") => Script::RealClose,
            _ => Script::None,
        };
        Config {
            platform: Platform::guess(),
            saved: var("SPIKE_SAVED")
                .and_then(|value| Placement::parse(&value))
                .unwrap_or_default(),
            start_hidden: var("SPIKE_START_HIDDEN").is_some() || script == Script::Hidden,
            on_close: if var("SPIKE_ON_CLOSE").as_deref() == Some("quit") {
                OnClose::Quit
            } else {
                OnClose::Hide
            },
            script,
        }
    }
}

/// What the daemon asks of the window system; [`perform`] turns each into an iced `Task`.
/// Kept as data so the tests can see the decisions without a display.
#[derive(Debug, Clone, PartialEq)]
pub enum WindowOp {
    Open(Placement),
    SetMode(window::Id, window::Mode),
    Close(window::Id),
    Focus(window::Id),
    Maximize(window::Id, bool),
    QueryMaximized(window::Id),
    QueryPosition(window::Id),
    ReadHandle(window::Id),
    RestoreScroll(AbsoluteOffset),
    FocusInput,
    ProbeFocus,
    Exit,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Every window event but redraws (`window::events()`).
    Window(window::Id, window::Event),
    /// The answer to `window::is_maximized`, asked after each resize: iced has no maximise
    /// event.
    Maximized(window::Id, bool),
    /// The answer to `window::position` (winit's outer position), asked after each move.
    Position(window::Id, Option<Point>),
    /// The kind of raw window handle `window::run` saw.
    Handle(window::Id, &'static str),
    /// Whether the text field has the focus (`operation::is_focused`).
    Focused(bool),
    /// One `window::frames()` tick.
    Frame,
    /// One second of the daemon's own clock: a subscription that runs with or without a
    /// window.
    Second,
    Increment,
    Draft(String),
    Scrolled(AbsoluteOffset),
    ToggleAnimation,
    Show,
    Hide,
    Quit,
}

/// The daemon's state: everything here survives a closed window.
#[derive(Debug)]
pub struct Spike {
    pub config: Config,
    pub platform: Platform,
    /// The open window, hidden or not.
    pub window: Option<window::Id>,
    /// A window was asked for and has not reported `Opened` yet.
    pub opening: bool,
    /// The window is open but hidden with `set_mode(Hidden)`.
    pub hidden: bool,
    /// The window asked to close (hide on Wayland) that has not reported `Closed` yet. It is
    /// still [`Spike::window`] until then, but neither shown nor focusable.
    pub closing: Option<window::Id>,
    /// A show arrived while [`Spike::closing`]: open a new window once `Closed` comes.
    pub reopen_after_close: bool,
    /// The placement to restore, kept current from the window's events.
    pub placement: Placement,
    /// The last size reported, until `is_maximized` says whether it is the normal size.
    pub pending_size: Option<Size>,
    pub counter: u64,
    pub draft: String,
    pub scroll: AbsoluteOffset,
    pub animate: bool,
    pub seconds: u64,
    pub frames: u64,
    /// Frames and seconds counted while no window was shown (hidden or closed).
    pub frames_unseen: u64,
    pub seconds_unseen: u64,
    /// The seconds since the window first opened (the script's clock).
    pub since_open: Option<u64>,
    pub exiting: bool,
    /// The window's widget tree is new and has not reported its scroll offset yet.
    pub fresh_tree: bool,
    pub log: Vec<String>,
    started: Instant,
    show_requested: Option<Instant>,
}

impl Spike {
    /// The daemon's start: a window at the saved placement, or none when starting hidden.
    pub fn new(config: Config) -> (Self, Vec<WindowOp>) {
        let mut spike = Spike {
            platform: config.platform,
            placement: config.saved,
            window: None,
            opening: false,
            hidden: false,
            closing: None,
            reopen_after_close: false,
            pending_size: None,
            counter: 0,
            draft: String::new(),
            scroll: AbsoluteOffset::default(),
            animate: config.script != Script::None,
            seconds: 0,
            frames: 0,
            frames_unseen: 0,
            seconds_unseen: 0,
            since_open: None,
            exiting: false,
            fresh_tree: false,
            log: Vec::new(),
            started: Instant::now(),
            show_requested: None,
            config,
        };
        spike.note(format!(
            "boot: platform guess {:?}, saved {:?}, start hidden {}",
            spike.platform, spike.placement, spike.config.start_hidden
        ));
        let ops = if spike.config.start_hidden {
            Vec::new()
        } else {
            spike.opening = true;
            vec![WindowOp::Open(spike.placement)]
        };
        (spike, ops)
    }

    pub fn boot(config: Config) -> (Self, Task<Message>) {
        let (spike, ops) = Spike::new(config);
        (spike, Task::batch(ops.into_iter().map(perform)))
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        Task::batch(self.step(message).into_iter().map(perform))
    }

    /// Whether a window is on screen.
    pub fn shown(&self) -> bool {
        self.window.is_some() && !self.hidden && self.closing.is_none()
    }

    /// The decisions of [`Spike::update`], without iced's tasks.
    pub fn step(&mut self, message: Message) -> Vec<WindowOp> {
        match message {
            Message::Window(id, event) => self.window_event(id, event),
            Message::Maximized(id, maximized) => {
                if self.window != Some(id) {
                    return Vec::new();
                }
                if self.placement.maximized != maximized {
                    self.note(format!("maximized: {maximized}"));
                }
                self.placement.maximized = maximized;
                if let Some(size) = self.pending_size.take()
                    && !maximized
                {
                    self.placement.size = size;
                }
                Vec::new()
            }
            Message::Position(id, position) => {
                if self.window == Some(id) {
                    self.note(format!("window::position: {position:?}"));
                }
                Vec::new()
            }
            Message::Handle(id, kind) => {
                // The answer can come after its window closed: only the open window's handle
                // says what the platform is.
                if self.window != Some(id) {
                    self.note(format!("raw window handle of stale {id:?} ignored: {kind}"));
                    return Vec::new();
                }
                self.note(format!("raw window handle of {id:?}: {kind}"));
                match kind {
                    "Wayland" => self.platform = Platform::Wayland,
                    "Xlib" | "Xcb" => self.platform = Platform::X11,
                    "Win32" => self.platform = Platform::Windows,
                    _ => {}
                }
                Vec::new()
            }
            Message::Focused(focused) => {
                self.note(format!("text field focused: {focused}"));
                Vec::new()
            }
            Message::Frame => {
                self.frames += 1;
                if !self.shown() {
                    self.frames_unseen += 1;
                }
                Vec::new()
            }
            Message::Second => self.second(),
            Message::Increment => {
                self.counter += 1;
                Vec::new()
            }
            Message::Draft(draft) => {
                self.draft = draft;
                Vec::new()
            }
            Message::Scrolled(offset) => {
                // A new window's scrollable reports its offset 0 before `Opened` arrives:
                // taken, it would overwrite the offset to restore.
                if self.opening {
                    self.note(format!("scroll report while opening ignored: {}", offset.y));
                    return Vec::new();
                }
                if offset != self.scroll || self.fresh_tree {
                    self.note(format!("scrolled to {}", offset.y));
                }
                self.fresh_tree = false;
                self.scroll = offset;
                Vec::new()
            }
            Message::ToggleAnimation => {
                self.animate = !self.animate;
                Vec::new()
            }
            Message::Show => self.show(),
            Message::Hide => self.hide(),
            Message::Quit => {
                self.note("quit".to_owned());
                self.exiting = true;
                vec![WindowOp::Exit]
            }
        }
    }

    fn window_event(&mut self, id: window::Id, event: window::Event) -> Vec<WindowOp> {
        match event {
            window::Event::Opened { position, size } => {
                let took = self
                    .show_requested
                    .take()
                    .map(|at| format!(" ({} ms after the request)", at.elapsed().as_millis()))
                    .unwrap_or_default();
                self.note(format!(
                    "opened {id:?}: size {size:?}, position {position:?}{took}"
                ));
                self.window = Some(id);
                self.opening = false;
                self.fresh_tree = true;
                self.hidden = false;
                if position.is_some() {
                    self.placement.position = position;
                }
                if self.since_open.is_none() {
                    self.since_open = Some(0);
                }
                let mut ops = vec![
                    WindowOp::ReadHandle(id),
                    WindowOp::QueryMaximized(id),
                    WindowOp::RestoreScroll(self.scroll),
                ];
                // X11 window managers ignore `Settings::maximized` (winit asks while the
                // window is still unmapped), so it is asked again once the window is there.
                if self.placement.maximized {
                    ops.push(WindowOp::Maximize(id, true));
                }
                ops
            }
            _ if self.window != Some(id) => Vec::new(),
            window::Event::Closed => {
                self.note(format!("closed {id:?}"));
                self.window = None;
                self.hidden = false;
                let reopen = self.closing.take() == Some(id) && self.reopen_after_close;
                self.reopen_after_close = false;
                if reopen {
                    self.note("reopen: show arrived while closing".to_owned());
                    self.opening = true;
                    vec![WindowOp::Open(self.placement)]
                } else {
                    Vec::new()
                }
            }
            window::Event::CloseRequested => {
                self.note(format!("close requested: {:?}", self.config.on_close));
                match self.config.on_close {
                    OnClose::Hide => self.hide(),
                    OnClose::Quit => self.step(Message::Quit),
                }
            }
            window::Event::Moved(position) => {
                self.note(format!("moved: {position:?}"));
                self.placement.position = Some(position);
                vec![WindowOp::QueryPosition(id)]
            }
            window::Event::Resized(size) => {
                self.note(format!("resized: {size:?}"));
                self.pending_size = Some(size);
                vec![WindowOp::QueryMaximized(id)]
            }
            window::Event::Focused => {
                self.note("focused".to_owned());
                Vec::new()
            }
            window::Event::Unfocused => {
                self.note("unfocused".to_owned());
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Hides the shown window: `set_mode(Hidden)` where it hides, `close` on Wayland.
    fn hide(&mut self) -> Vec<WindowOp> {
        if self.closing.is_some() {
            // Already going away; a show asked meanwhile is cancelled.
            self.reopen_after_close = false;
            return Vec::new();
        }
        let Some(id) = self.window.filter(|_| !self.hidden) else {
            return Vec::new();
        };
        self.frames_unseen = 0;
        self.seconds_unseen = 0;
        if self.platform.can_hide() {
            self.note("hide: set_mode(Hidden)".to_owned());
            self.hidden = true;
            vec![WindowOp::SetMode(id, window::Mode::Hidden)]
        } else {
            self.note("hide: close (Wayland)".to_owned());
            self.closing = Some(id);
            vec![WindowOp::Close(id)]
        }
    }

    /// Shows the window again: `set_mode(Windowed)` and focus for a hidden one, a new window
    /// at the kept placement when there is none.
    fn show(&mut self) -> Vec<WindowOp> {
        self.note(format!(
            "show: unseen for {} s, {} frames meanwhile",
            self.seconds_unseen, self.frames_unseen
        ));
        self.show_requested = Some(Instant::now());
        match self.window {
            // Closing (Wayland hide): focusing it would do nothing and nothing would reopen
            // it, so the new window opens once `Closed` arrives.
            Some(_) if self.closing.is_some() => {
                self.reopen_after_close = true;
                Vec::new()
            }
            Some(id) if self.hidden => {
                self.hidden = false;
                vec![
                    WindowOp::SetMode(id, window::Mode::Windowed),
                    WindowOp::Focus(id),
                ]
            }
            Some(id) => vec![WindowOp::Focus(id)],
            None if self.opening => Vec::new(),
            None => {
                self.opening = true;
                vec![WindowOp::Open(self.placement)]
            }
        }
    }

    fn second(&mut self) -> Vec<WindowOp> {
        self.seconds += 1;
        if !self.shown() {
            self.seconds_unseen += 1;
        }
        if self.config.script == Script::None {
            return Vec::new();
        }
        if self.config.script == Script::Hidden && self.since_open.is_none() {
            if self.seconds == 3 {
                self.note(format!(
                    "no window for 3 s: {} seconds ticked, {} frames",
                    self.seconds, self.frames
                ));
                return self.show();
            }
            return Vec::new();
        }
        let Some(since) = self.since_open.as_mut() else {
            return Vec::new();
        };
        *since += 1;
        let since = *since;
        if self.config.script == Script::RealClose {
            return match since {
                6 => self.show(),
                9 => self.step(Message::Quit),
                _ => Vec::new(),
            };
        }
        let id = self.window;
        match (since, id) {
            (2, Some(_)) => vec![
                WindowOp::FocusInput,
                WindowOp::RestoreScroll(AbsoluteOffset { x: 0.0, y: 300.0 }),
            ],
            (3, Some(id)) => vec![WindowOp::ProbeFocus, WindowOp::Maximize(id, true)],
            (4, Some(id)) => vec![WindowOp::Maximize(id, false)],
            (5, Some(id)) => self.window_event(id, window::Event::CloseRequested),
            (8, _) => self.show(),
            (10, Some(_)) => vec![WindowOp::ProbeFocus],
            (11, _) => {
                self.note(format!(
                    "end: counter {}, draft {:?}, placement {:?}, {} frames in all",
                    self.counter, self.draft, self.placement, self.frames
                ));
                self.step(Message::Quit)
            }
            _ => Vec::new(),
        }
    }

    pub fn view(&self, _window: window::Id) -> Element<'_, Message> {
        let rows = column((0..100).map(|n| text(format!("Row {n}")).into())).spacing(4);
        column![
            text(format!(
                "{:?}, counter {}, {} s, {} frames ({} unseen)",
                self.platform, self.counter, self.seconds, self.frames, self.frames_unseen
            )),
            row![
                button("+1").on_press(Message::Increment),
                button("Hide").on_press(Message::Hide),
                button("Animate").on_press(Message::ToggleAnimation),
                button("Quit").on_press(Message::Quit),
            ]
            .spacing(8),
            text_input("Draft", &self.draft)
                .id(INPUT_ID)
                .on_input(Message::Draft),
            scrollable(rows)
                .id(SCROLL_ID)
                .on_scroll(|viewport| Message::Scrolled(viewport.absolute_offset())),
        ]
        .spacing(8)
        .padding(16)
        .into()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            window::events().filter_map(window_message),
            Subscription::run(seconds),
            if self.animate {
                window::frames().map(|_| Message::Frame)
            } else {
                Subscription::none()
            },
        ])
    }

    fn note(&mut self, line: String) {
        let line = format!("[{:>6} ms] {line}", self.started.elapsed().as_millis());
        if self.config.script != Script::None {
            println!("{line}");
        }
        self.log.push(line);
    }
}

/// Window events as messages; redraws are left to `window::frames()` (a message per redraw
/// would keep the window redrawing).
fn window_message((id, event): (window::Id, window::Event)) -> Option<Message> {
    match event {
        window::Event::RedrawRequested(_) => None,
        event => Some(Message::Window(id, event)),
    }
}

/// One [`Message::Second`] a second, from a thread: the executor (`thread-pool`) has no timer.
fn seconds() -> impl Stream<Item = Message> {
    let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
    let _ = std::thread::Builder::new()
        .name("spike-seconds".to_owned())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                if sender.unbounded_send(Message::Second).is_err() {
                    break;
                }
            }
        });
    receiver
}

/// The iced task for one decision.
pub fn perform(op: WindowOp) -> Task<Message> {
    match op {
        WindowOp::Open(placement) => window::open(placement.settings(true)).1.discard(),
        WindowOp::SetMode(id, mode) => window::set_mode(id, mode),
        WindowOp::Close(id) => window::close(id),
        WindowOp::Focus(id) => window::gain_focus(id),
        WindowOp::Maximize(id, maximized) => window::maximize(id, maximized),
        WindowOp::QueryMaximized(id) => {
            window::is_maximized(id).map(move |maximized| Message::Maximized(id, maximized))
        }
        WindowOp::QueryPosition(id) => {
            window::position(id).map(move |position| Message::Position(id, position))
        }
        WindowOp::ReadHandle(id) => {
            window::run(id, handle_kind).map(move |kind| Message::Handle(id, kind))
        }
        WindowOp::RestoreScroll(offset) => operation::scroll_to(SCROLL_ID, offset),
        WindowOp::FocusInput => operation::focus(INPUT_ID),
        WindowOp::ProbeFocus => operation::is_focused(INPUT_ID).map(Message::Focused),
        WindowOp::Exit => iced::exit(),
    }
}

/// The kind of the window's raw handle: what `flaxative-platform` would get through a
/// `WindowHost` (badge, activation).
fn handle_kind(window: &dyn window::Window) -> &'static str {
    match window.window_handle().map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Wayland(_)) => "Wayland",
        Ok(RawWindowHandle::Xlib(_)) => "Xlib",
        Ok(RawWindowHandle::Xcb(_)) => "Xcb",
        Ok(RawWindowHandle::Win32(_)) => "Win32",
        Ok(_) => "other",
        Err(_) => "unavailable",
    }
}

pub fn main() -> iced::Result {
    let config = Config::from_env();
    iced::daemon(
        move || Spike::boot(config.clone()),
        Spike::update,
        Spike::view,
    )
    .title(|_: &Spike, _: window::Id| "Daemon lifecycle spike".to_owned())
    .subscription(Spike::subscription)
    .run()
}

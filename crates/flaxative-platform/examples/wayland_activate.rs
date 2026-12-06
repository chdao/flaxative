//! Spike (Desktop shell Task 4, #796): raising the client's own Wayland window with an
//! `xdg_activation_v1` token, from outside winit.
//!
//! winit 0.30 cannot focus a Wayland window (`focus_window` is empty, so iced's
//! `window::gain_focus` does nothing) and iced passes no activation token to a window. This
//! example binds `xdg_activation_v1` on a second event queue of the `wl_display` that
//! `window::run` hands out (`raw-window-handle`'s Wayland display and surface) and calls
//! `activate(token, surface)` on the window's own `wl_surface`. Findings: the crate README,
//! section "Wayland activation".
//!
//! Throw-away code: nothing in the product uses it (Task 30 builds `activation::activate` from
//! it). Wayland only; elsewhere it prints a line and exits.
//!
//! ```text
//! cargo run -p flaxative-platform --example wayland_activate            # first launch: serves
//! cargo run -p flaxative-platform --example wayland_activate            # second launch: raises it
//! cargo run -p flaxative-platform --example wayland_activate -- cover   # a covering "launcher"
//! cargo run -p flaxative-platform --example wayland_activate -- send attention|open|minimize|quit
//! ```
//!
//! - **First launch** opens the window "Activation spike" and listens on a Unix socket
//!   (`$XDG_RUNTIME_DIR/flaxative-activation-spike-$WAYLAND_DISPLAY.sock`, or `SPIKE_SOCKET`).
//! - **A second launch** finds the socket, sends `activate` with its `XDG_ACTIVATION_TOKEN`
//!   (or none) and exits, as the client's single-instance channel will. The first instance
//!   calls `xdg_activation_v1.activate(token, surface)` on its window; without a token it asks
//!   for attention instead (`window::request_user_attention`, the plan's fallback).
//! - **`cover`** opens a window "Cover" that takes the focus, then plays a launcher: it asks the
//!   compositor for a token for its own surface and starts the example again with
//!   `XDG_ACTIVATION_TOKEN` set. `SPIKE_TOKEN` picks the token: `fresh` (default), `none`,
//!   `bogus` (a string the compositor never issued), `superseded` (a second token was asked
//!   after it), `late` (used 10 s after it was issued), `skip` (no second launch: the cover only
//!   takes the focus, for `send`). `SPIKE_REOPEN=1` makes the first
//!   instance close its window and open a new one before raising it (a Wayland "hide" is a
//!   close, Task 1), `SPIKE_MINIMIZE=1` minimises it first.
//! - **`send <command>`** sends one command to the first instance: `attention`, `open` (a new
//!   window, no token), `minimize`, `quit`.
//!
//! Tokens are never printed, only their length.

#[cfg(target_os = "linux")]
fn main() -> iced::Result {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    println!("wayland_activate: Wayland only");
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use iced::futures::Stream;
    use iced::widget::{column, text};
    use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};
    use iced::{Element, Size, Subscription, Task, window};

    /// The environment variable a launcher sets for the program it starts.
    const TOKEN_VAR: &str = "XDG_ACTIVATION_TOKEN";

    pub fn main() -> iced::Result {
        let args: Vec<String> = std::env::args().skip(1).collect();
        match args.first().map(String::as_str) {
            Some("send") => {
                let command = args.get(1).cloned().unwrap_or_default();
                send(&command)
                    .map_err(|error| eprintln!("send: {error}"))
                    .ok();
                Ok(())
            }
            Some("cover") => run(Role::Cover),
            _ => {
                let token = std::env::var(TOKEN_VAR)
                    .ok()
                    .filter(|token| !token.is_empty());
                let line = match token {
                    Some(token) => format!("activate {token}"),
                    None => "activate".to_owned(),
                };
                if send(&line).is_ok() {
                    println!("second launch: handed over to the first instance");
                    return Ok(());
                }
                run(Role::Serve)
            }
        }
    }

    fn socket_path() -> PathBuf {
        if let Some(path) = std::env::var_os("SPIKE_SOCKET") {
            return path.into();
        }
        let runtime =
            std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let display = std::env::var("WAYLAND_DISPLAY")
            .unwrap_or_default()
            .replace('/', "_");
        runtime.join(format!("flaxative-activation-spike-{display}.sock"))
    }

    fn send(line: &str) -> std::io::Result<()> {
        let mut stream = UnixStream::connect(socket_path())?;
        stream.write_all(line.as_bytes())?;
        stream.write_all(b"\n")
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Role {
        Serve,
        Cover,
    }

    /// A command from the socket. `Debug` never shows a token.
    #[derive(Clone)]
    enum Command {
        Activate(Option<String>),
        Attention,
        Open,
        Minimize,
        Quit,
    }

    impl std::fmt::Debug for Command {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Command::Activate(Some(token)) => {
                    write!(f, "Activate(token, {} chars)", token.len())
                }
                Command::Activate(None) => f.write_str("Activate(no token)"),
                Command::Attention => f.write_str("Attention"),
                Command::Open => f.write_str("Open"),
                Command::Minimize => f.write_str("Minimize"),
                Command::Quit => f.write_str("Quit"),
            }
        }
    }

    impl Command {
        fn parse(line: &str) -> Option<Self> {
            let mut words = line.split_whitespace();
            Some(match words.next()? {
                "activate" => Command::Activate(words.next().map(str::to_owned)),
                "attention" => Command::Attention,
                "open" => Command::Open,
                "minimize" => Command::Minimize,
                "quit" => Command::Quit,
                _ => return None,
            })
        }
    }

    #[derive(Debug, Clone)]
    enum Message {
        Window(window::Id, window::Event),
        Command(Command),
        /// The cover's step: ask for a token and launch.
        Launch,
        /// The answer of a `window::run` call.
        Ran(String),
        /// A token the cover asked for (`None`: refused or unsupported).
        Token(Option<String>),
    }

    struct Spike {
        role: Role,
        window: Option<window::Id>,
        started: Instant,
        /// A token to apply to the next window that opens (the reopen case).
        pending: Option<String>,
        /// The cover's first token, kept for `SPIKE_TOKEN=superseded`.
        first_token: Option<String>,
    }

    fn settings(title_size: Size) -> window::Settings {
        window::Settings {
            size: title_size,
            exit_on_close_request: true,
            ..window::Settings::default()
        }
    }

    impl Spike {
        fn boot(role: Role) -> (Self, Task<Message>) {
            let (id, open) = window::open(settings(Size::new(480.0, 240.0)));
            let spike = Spike {
                role,
                window: Some(id),
                started: Instant::now(),
                pending: None,
                first_token: None,
            };
            spike.note(&format!("{role:?}: window opened"));
            (spike, open.discard())
        }

        fn note(&self, line: &str) {
            println!("[{:>6} ms] {line}", self.started.elapsed().as_millis());
        }

        fn update(&mut self, message: Message) -> Task<Message> {
            match message {
                Message::Window(id, event) => self.window_event(id, event),
                Message::Command(command) => self.command(command),
                Message::Launch => {
                    let Some(id) = self.window else {
                        return Task::none();
                    };
                    window::run(id, |window| {
                        with_wayland(window, request_token).ok().flatten()
                    })
                    .map(Message::Token)
                }
                Message::Token(token) => self.launch(token),
                Message::Ran(line) => {
                    self.note(&line);
                    Task::none()
                }
            }
        }

        fn window_event(&mut self, id: window::Id, event: window::Event) -> Task<Message> {
            match event {
                window::Event::Opened { .. } => {
                    self.note("window event: Opened");
                    if let Some(token) = self.pending.take() {
                        return activate_task(id, token);
                    }
                    if self.role == Role::Cover {
                        return delayed(Duration::from_millis(1500), Message::Launch);
                    }
                }
                window::Event::Focused => self.note("window event: Focused"),
                window::Event::Unfocused => self.note("window event: Unfocused"),
                window::Event::Closed => {
                    self.note("window event: Closed");
                    if self.window == Some(id) {
                        self.window = None;
                        if self.pending.is_none() {
                            return iced::exit();
                        }
                        let (new, open) = window::open(settings(Size::new(480.0, 240.0)));
                        self.window = Some(new);
                        return open.discard();
                    }
                }
                _ => {}
            }
            Task::none()
        }

        fn command(&mut self, command: Command) -> Task<Message> {
            self.note(&format!("command: {command:?}"));
            let Some(id) = self.window else {
                return Task::none();
            };
            match command {
                Command::Activate(Some(token)) => {
                    if std::env::var_os("SPIKE_REOPEN").is_some() {
                        // A Wayland "hide" is a close; "show" opens a new window, which gets the
                        // token once it exists (`Opened`).
                        self.pending = Some(token);
                        return window::close(id);
                    }
                    activate_task(id, token)
                }
                Command::Activate(None) => {
                    window::request_user_attention(id, Some(window::UserAttention::Informational))
                }
                Command::Attention => {
                    window::request_user_attention(id, Some(window::UserAttention::Critical))
                }
                Command::Open => {
                    let (new, open) = window::open(settings(Size::new(420.0, 200.0)));
                    self.window = Some(new);
                    Task::batch([window::close(id), open.discard()])
                }
                Command::Minimize => window::minimize(id, true),
                Command::Quit => iced::exit(),
            }
        }

        /// The cover starts the example again as a launcher would.
        fn launch(&mut self, token: Option<String>) -> Task<Message> {
            let mode = std::env::var("SPIKE_TOKEN").unwrap_or_else(|_| "fresh".to_owned());
            self.note(&format!(
                "cover: token {} ({mode})",
                token
                    .as_ref()
                    .map_or("refused".to_owned(), |t| format!("{} chars", t.len()))
            ));
            if mode == "superseded" && self.first_token.is_none() {
                self.first_token = token;
                return Task::done(Message::Launch);
            }
            let token = match mode.as_str() {
                "none" => None,
                "bogus" => Some("bogus-token".to_owned()),
                "superseded" => self.first_token.take(),
                _ => token,
            };
            if mode == "skip" {
                return Task::none();
            }
            let wait = if mode == "late" {
                Duration::from_secs(10)
            } else {
                Duration::ZERO
            };
            let Ok(program) = std::env::current_exe() else {
                return Task::none();
            };
            let _ = std::thread::Builder::new()
                .name("spike-launch".to_owned())
                .spawn(move || {
                    if std::env::var_os("SPIKE_MINIMIZE").is_some() && send("minimize").is_ok() {
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    std::thread::sleep(wait);
                    let mut command = std::process::Command::new(program);
                    command.env_remove(TOKEN_VAR);
                    if let Some(token) = token {
                        command.env(TOKEN_VAR, token);
                    }
                    match command.status() {
                        Ok(status) => println!("cover: second launch exited: {status}"),
                        Err(error) => println!("cover: second launch failed: {error}"),
                    }
                });
            Task::none()
        }

        fn view(&self, _: window::Id) -> Element<'_, Message> {
            column![
                text(match self.role {
                    Role::Serve => "Activation spike",
                    Role::Cover => "Cover",
                })
                .size(28),
                text("Desktop shell Task 4: xdg_activation_v1 from outside winit"),
            ]
            .spacing(8)
            .padding(16)
            .into()
        }

        fn title(&self, _: window::Id) -> String {
            match self.role {
                Role::Serve => "Activation spike".to_owned(),
                Role::Cover => "Cover".to_owned(),
            }
        }

        fn subscription(&self) -> Subscription<Message> {
            let events = window::events().filter_map(|(id, event)| match event {
                window::Event::RedrawRequested(_) => None,
                event => Some(Message::Window(id, event)),
            });
            match self.role {
                Role::Serve => Subscription::batch([events, Subscription::run(commands)]),
                Role::Cover => events,
            }
        }
    }

    fn run(role: Role) -> iced::Result {
        iced::daemon(move || Spike::boot(role), Spike::update, Spike::view)
            .title(Spike::title)
            .subscription(Spike::subscription)
            .run()
    }

    fn activate_task(id: window::Id, token: String) -> Task<Message> {
        window::run(id, move |window| {
            match with_wayland(window, |wayland| activate(wayland, &token)) {
                Ok(Ok(())) => "activate sent".to_owned(),
                Ok(Err(error)) | Err(error) => format!("activate failed: {error}"),
            }
        })
        .map(Message::Ran)
    }

    fn delayed(wait: Duration, message: Message) -> Task<Message> {
        Task::future(async move {
            let (sender, receiver) = iced::futures::channel::oneshot::channel();
            let _ = std::thread::spawn(move || {
                std::thread::sleep(wait);
                let _ = sender.send(());
            });
            let _ = receiver.await;
            message
        })
    }

    /// Socket lines as messages, from a thread (the executor has no reactor for Unix sockets).
    fn commands() -> impl Stream<Item = Message> {
        let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
        let path = socket_path();
        let _ = std::fs::remove_file(&path);
        match UnixListener::bind(&path) {
            Ok(listener) => {
                println!("serve: listening on {}", path.display());
                let _ = std::thread::Builder::new()
                    .name("spike-socket".to_owned())
                    .spawn(move || {
                        for stream in listener.incoming().flatten() {
                            let mut line = String::new();
                            if BufReader::new(stream).read_line(&mut line).is_err() {
                                continue;
                            }
                            if let Some(command) = Command::parse(&line)
                                && sender.unbounded_send(Message::Command(command)).is_err()
                            {
                                break;
                            }
                        }
                    });
            }
            Err(error) => println!("serve: cannot listen on {}: {error}", path.display()),
        }
        receiver
    }

    /// What `window::run` gives on Wayland: the `wl_display` and the window's `wl_surface`.
    struct WaylandHandles {
        display: *mut std::ffi::c_void,
        surface: *mut std::ffi::c_void,
    }

    fn with_wayland<T>(
        window: &dyn window::Window,
        f: impl FnOnce(&WaylandHandles) -> T,
    ) -> Result<T, String> {
        let display = window.display_handle().map_err(|error| error.to_string())?;
        let surface = window.window_handle().map_err(|error| error.to_string())?;
        match (display.as_raw(), surface.as_raw()) {
            (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) => {
                Ok(f(&WaylandHandles {
                    display: display.display.as_ptr(),
                    surface: surface.surface.as_ptr(),
                }))
            }
            _ => Err("not a Wayland window".to_owned()),
        }
    }

    fn activate(handles: &WaylandHandles, token: &str) -> Result<(), String> {
        // SAFETY: both pointers come from the live window `window::run` is called with, and the
        // binding is dropped before that call returns.
        let binding = unsafe { wayland::Binding::new(handles.display, handles.surface) }?;
        binding.activate(token)
    }

    fn request_token(handles: &WaylandHandles) -> Option<String> {
        // SAFETY: as in `activate`.
        let mut binding =
            unsafe { wayland::Binding::new(handles.display, handles.surface) }.ok()?;
        binding.request_token("flaxative-activation-spike")
    }

    /// `xdg_activation_v1` on a queue of our own over winit's `wl_display`.
    mod wayland {
        use wayland_client::backend::{Backend, ObjectId};
        use wayland_client::globals::{GlobalListContents, registry_queue_init};
        use wayland_client::protocol::wl_registry::WlRegistry;
        use wayland_client::protocol::wl_surface::WlSurface;
        use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
        use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{
            self, XdgActivationTokenV1,
        };
        use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

        #[derive(Default)]
        pub struct State {
            token: Option<String>,
        }

        pub struct Binding {
            connection: Connection,
            queue: EventQueue<State>,
            activation: XdgActivationV1,
            surface: WlSurface,
        }

        impl Binding {
            /// # Safety
            ///
            /// `display` is a live `wl_display` and `surface` a live `wl_surface` on it, both
            /// for as long as the binding lives.
            pub unsafe fn new(
                display: *mut std::ffi::c_void,
                surface: *mut std::ffi::c_void,
            ) -> Result<Self, String> {
                // SAFETY: the caller's contract; a foreign display is never closed by us.
                let backend = unsafe { Backend::from_foreign_display(display.cast()) };
                let connection = Connection::from_backend(backend);
                let (globals, queue) = registry_queue_init::<State>(&connection)
                    .map_err(|error| format!("registry: {error}"))?;
                let activation: XdgActivationV1 = globals
                    .bind(&queue.handle(), 1..=1, ())
                    .map_err(|error| format!("xdg_activation_v1: {error}"))?;
                // SAFETY: the caller's contract; the id checks the proxy's interface.
                let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.cast()) }
                    .map_err(|_| "not a wl_surface".to_owned())?;
                let surface = WlSurface::from_id(&connection, id)
                    .map_err(|_| "unknown wl_surface".to_owned())?;
                Ok(Binding {
                    connection,
                    queue,
                    activation,
                    surface,
                })
            }

            pub fn activate(&self, token: &str) -> Result<(), String> {
                self.activation.activate(token.to_owned(), &self.surface);
                self.connection.flush().map_err(|error| error.to_string())
            }

            /// A token for our own surface, as a launcher asks for one (no input serial: the
            /// spike has no input event to quote).
            pub fn request_token(&mut self, app_id: &str) -> Option<String> {
                let mut state = State::default();
                let token = self
                    .activation
                    .get_activation_token(&self.queue.handle(), ());
                token.set_surface(&self.surface);
                token.set_app_id(app_id.to_owned());
                token.commit();
                while state.token.is_none() {
                    self.queue.blocking_dispatch(&mut state).ok()?;
                }
                token.destroy();
                state.token
            }
        }

        impl Drop for Binding {
            fn drop(&mut self) {
                self.activation.destroy();
                let _ = self.connection.flush();
            }
        }

        impl Dispatch<WlRegistry, GlobalListContents> for State {
            fn event(
                _: &mut Self,
                _: &WlRegistry,
                _: <WlRegistry as Proxy>::Event,
                _: &GlobalListContents,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<XdgActivationV1, ()> for State {
            fn event(
                _: &mut Self,
                _: &XdgActivationV1,
                _: <XdgActivationV1 as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<XdgActivationTokenV1, ()> for State {
            fn event(
                state: &mut Self,
                _: &XdgActivationTokenV1,
                event: xdg_activation_token_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let xdg_activation_token_v1::Event::Done { token } = event {
                    state.token = Some(token);
                }
            }
        }
    }
}

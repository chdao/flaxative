//! Global shortcuts' part of the effect runtime (Desktop shell plan, Task 34; spec §8.3,
//! §12): it finds out about the desktop, runs the back end the store asks for and hands what
//! the back end reports to the store.
//!
//! - The environment ([`detect_env`]): the OS, the session (X11, Wayland, a Wayland session
//!   with the client on XWayland), the desktop (`XDG_CURRENT_DESKTOP`, `KDE_SESSION_VERSION`,
//!   `HYPRLAND_INSTANCE_SIGNATURE`, as `D/LinuxSession.ts`), whether a keyboard under
//!   `/dev/input` can be read, with `--input-hook` applied. It reaches the store as
//!   `ShellEvent::Environment` once the settings are loaded; `flaxative_core::shell::system_shortcuts`
//!   decides from it which back end runs and when. The portal is not probed here: the portal
//!   back end opens it and reports what it found (`PortalUpdate::Opened` or `OpenFailed`).
//! - The back end: the store's `ShortcutsCommand`s are carried out on one thread of their own,
//!   in order, against the back end [`ShortcutsPlatform::backends`] makes for the kind asked
//!   for (`flaxative_platform::shortcuts::system_backend`; a `FakeBackend` in tests). A back end
//!   that cannot be made or does not start is reported (`BackendStatus::Failed`): there is no
//!   fallback, the shortcuts keep working while the window is focused.
//! - What the back end reports: raw inputs become `ShellEvent::ShortcutInput` (core's matcher),
//!   the portal's events `ShellEvent::Shortcut`, its status `ShellEvent::Backend`, the portal's
//!   news `ShellEvent::Portal`, the session's lock and suspend `ShellEvent::Session`.
//! - The recorder's capture session (`D/GlobalShortcutsEngine.ts:343-361`): while the store has
//!   the back end capture, the inputs are also given to a [`CaptureRecorder`], which turns
//!   them into one combo as the original's `KeybindRecorder.tsx` does; that one combo is
//!   forwarded (`KeybindAction::Captured`; Escape is `CancelRecord`) and the session is
//!   closed. A session still open after [`CAPTURE_LIMIT`] is cancelled.
//! - Direct input wanted but no keyboard readable (`D/GlobalShortcutsEngine.ts:625-651`):
//!   `/dev/input` is looked at again every [`REPROBE_EVERY`] until a keyboard can be read, and
//!   the store is told.
//!
//! **No key is logged** (spec §12): what is logged here is the back end's kind and status;
//! inputs, combos and triggers print `…`.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use flaxative_core::shell::{
    BackendKind, Desktop, Env, InputHookMode, KeyCombo, KeybindAction, Os, SessionType,
    ShellAction, ShellEvent, ShortcutAction, ShortcutInput, ShortcutsCommand,
};
use flaxative_core::{CoreEvent, Machine, UserAction};
use flaxative_platform::shortcuts::{BackendError, BackendOutput, ShortcutBackend, ShortcutSink};
use tokio::task::JoinHandle;

use crate::audio_rt::Sink;

/// How long the recorder's capture session lasts (`GLOBAL_SHORTCUT_CAPTURE_TIMEOUT_MS`).
pub const CAPTURE_LIMIT: Duration = Duration::from_secs(60);

/// How often `/dev/input` is looked at while direct input is wanted and no keyboard can be read
/// (the original re-probes 500 ms after the directory changed, `INPUT_DEVICE_REPROBE_DELAY_MS`).
pub const REPROBE_EVERY: Duration = Duration::from_millis(500);

/// How long the shutdown waits for the back end to let go of the input.
const STOP_LIMIT: Duration = Duration::from_secs(3);

/// Makes the back end of a kind, not started; `None` for a kind this system does not have.
pub type BackendFactory =
    Arc<dyn Fn(BackendKind) -> Option<Box<dyn ShortcutBackend>> + Send + Sync>;

/// Whether a keyboard under `/dev/input` can be read. Blocks.
pub type KeyboardProbe = Arc<dyn Fn() -> bool + Send + Sync>;

/// What the shortcuts runtime uses of the system, injected so tests use fakes
/// ([`Runtime::with_shortcuts`](crate::Runtime::with_shortcuts)).
pub struct ShortcutsPlatform {
    /// The desktop as found (`--input-hook` is applied by the runtime); `None`: nothing is
    /// told to the store, so no back end is ever asked for.
    pub env: Option<Env>,
    pub backends: BackendFactory,
    pub keyboard_readable: KeyboardProbe,
    /// How long a capture session lasts ([`CAPTURE_LIMIT`]).
    pub capture_limit: Duration,
    /// How often `/dev/input` is looked at again ([`REPROBE_EVERY`]).
    pub reprobe_every: Duration,
}

impl fmt::Debug for ShortcutsPlatform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShortcutsPlatform")
            .field("env", &self.env)
            .field("capture_limit", &self.capture_limit)
            .finish_non_exhaustive()
    }
}

impl ShortcutsPlatform {
    /// What a launch with `config` gets: [`Self::system`], or with `--devserver`
    /// [`Self::inert`], so a fixture run never grabs a shortcut or reads the input of the
    /// session it runs in.
    #[must_use]
    pub fn for_config(config: &crate::config::Config) -> Self {
        if config.devserver.is_some() {
            Self::inert()
        } else {
            Self::system()
        }
    }

    /// This system's: the desktop of this process ([`detect_env`]) and the back ends of
    /// `flaxative-platform`.
    #[must_use]
    pub fn system() -> Self {
        Self {
            env: Some(detect_env()),
            backends: Arc::new(flaxative_platform::shortcuts::system_backend),
            keyboard_readable: Arc::new(flaxative_platform::shortcuts::evdev::keyboard_readable),
            capture_limit: CAPTURE_LIMIT,
            reprobe_every: REPROBE_EVERY,
        }
    }

    /// Nothing: the store is told no environment, so it asks for no back end, and none could
    /// be made. What a runtime without
    /// [`Runtime::with_shortcuts`](crate::Runtime::with_shortcuts) uses, so tests and headless
    /// runs never read the input of the desktop they run on.
    #[must_use]
    pub fn inert() -> Self {
        Self {
            env: None,
            backends: Arc::new(|_| None),
            keyboard_readable: Arc::new(|| false),
            capture_limit: CAPTURE_LIMIT,
            reprobe_every: REPROBE_EVERY,
        }
    }
}

// ---------------------------------------------------------------------------------------
// The environment
// ---------------------------------------------------------------------------------------

/// The desktop this process runs on, with `--input-hook` not given ([`InputHookMode::Auto`]),
/// direct input off (the store applies the setting) and the portal not looked at.
#[must_use]
pub fn detect_env() -> Env {
    #[cfg(windows)]
    {
        Env::windows()
    }
    #[cfg(not(windows))]
    {
        let var = |name: &str| std::env::var(name).ok();
        let socket = flaxative_platform::shortcuts::xrecord::wayland_socket_path(
            std::env::var_os("WAYLAND_DISPLAY").as_deref(),
            std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        )
        .is_some_and(|path| path.exists());
        linux_env(
            &var,
            socket,
            flaxative_platform::shortcuts::evdev::keyboard_readable(),
        )
    }
}

/// A Linux session's environment from its variables (`var`), whether the Wayland socket
/// exists and whether a keyboard can be read.
#[must_use]
pub fn linux_env(
    var: &dyn Fn(&str) -> Option<String>,
    wayland_socket: bool,
    keyboard_readable: bool,
) -> Env {
    let mut env = Env::linux(
        session_type(
            var("XDG_SESSION_TYPE").as_deref(),
            var("DISPLAY").as_deref(),
            wayland_socket,
        ),
        desktop(
            var("XDG_CURRENT_DESKTOP").as_deref(),
            var("KDE_SESSION_VERSION").as_deref(),
            var("HYPRLAND_INSTANCE_SIGNATURE").as_deref(),
        ),
    );
    env.keyboard_readable = keyboard_readable;
    env
}

/// The session (`detectLinuxSessionType`), and whether the client itself is on Wayland: it
/// is when the Wayland socket exists (the window then uses it); a Wayland session whose socket
/// this process cannot reach but with an X display is [`SessionType::XWayland`]. An unknown
/// session is taken as X11, as the original's back-end choice does.
#[must_use]
pub fn session_type(
    xdg_session_type: Option<&str>,
    display: Option<&str>,
    wayland_socket: bool,
) -> SessionType {
    let kind = xdg_session_type.map(|value| value.trim().to_ascii_lowercase());
    let has_display = display.is_some_and(|value| !value.trim().is_empty());
    match kind.as_deref() {
        Some("x11") => SessionType::X11,
        _ if wayland_socket => SessionType::Wayland,
        Some("wayland") if has_display => SessionType::XWayland,
        Some("wayland") => SessionType::Wayland,
        _ => SessionType::X11,
    }
}

/// The desktop (`detectLinuxDesktop`; the KDE major from `KDE_SESSION_VERSION`, 0 when it
/// does not say).
#[must_use]
pub fn desktop(
    current_desktop: Option<&str>,
    kde_session_version: Option<&str>,
    hyprland_signature: Option<&str>,
) -> Desktop {
    let tokens: Vec<String> = current_desktop
        .unwrap_or_default()
        .split(':')
        .map(|token| token.trim().to_ascii_lowercase())
        .collect();
    let has = |name: &str| tokens.iter().any(|token| token == name);
    if has("kde") {
        let major = kde_session_version
            .and_then(|version| version.trim().parse().ok())
            .unwrap_or(0);
        return Desktop::Kde { major };
    }
    if has("hyprland") || hyprland_signature.is_some_and(|value| !value.trim().is_empty()) {
        return Desktop::Hyprland;
    }
    if has("gnome") {
        return Desktop::Gnome;
    }
    Desktop::Other
}

/// Whether direct input is wanted (`wantsInputDeviceWatch`): `--input-hook evdev`, or, with
/// `--input-hook` not given, the stored mode `evdev` or the direct-input switch.
fn direct_input_wanted(env: &Env, machine: &Machine) -> bool {
    let stored = machine.settings.as_ref().map(|settings| &settings.shell);
    match env.input_hook {
        InputHookMode::Off | InputHookMode::Native => false,
        InputHookMode::Evdev => true,
        InputHookMode::Auto => stored.is_some_and(|shell| match shell.input_hook {
            InputHookMode::Off | InputHookMode::Native => false,
            InputHookMode::Evdev => true,
            InputHookMode::Auto => shell.direct_input,
        }),
    }
}

// ---------------------------------------------------------------------------------------
// The recorder's capture
// ---------------------------------------------------------------------------------------

/// What a capture session recorded.
#[derive(Clone, PartialEq, Eq)]
pub enum Recorded {
    /// The combo (made global: it was captured system-wide).
    Combo(KeyCombo),
    /// Escape: the recorder is cancelled.
    Cancelled,
}

impl fmt::Debug for Recorded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Combo(_) => f.write_str("Combo(…)"),
            Self::Cancelled => f.write_str("Cancelled"),
        }
    }
}

/// The modifier keys by DOM code (`MODIFIER_CODES`).
const MODIFIER_CODES: [&str; 8] = [
    "ShiftLeft",
    "ShiftRight",
    "ControlLeft",
    "ControlRight",
    "AltLeft",
    "AltRight",
    "MetaLeft",
    "MetaRight",
];

/// The two sides of each modifier (`MODIFIER_BOTH_SIDES_PAIRS`).
const BOTH_SIDES: [(&str, &str); 4] = [
    ("ShiftLeft", "ShiftRight"),
    ("ControlLeft", "ControlRight"),
    ("AltLeft", "AltRight"),
    ("MetaLeft", "MetaRight"),
];

/// The mouse buttons only a hook can record (`CAPTURE_ONLY_MOUSE_BUTTONS`): 1 from native
/// capture, 3 back, 4 forward.
const CAPTURE_MOUSE_BUTTONS: [u8; 3] = [1, 3, 4];

/// The key name of a code (`keyForGlobalCode`): a letter (upper case with Shift), a digit,
/// a punctuation character or a modifier's name, else the code itself.
fn key_for_code(code: &str, shift: bool) -> String {
    if let Some(letter) = code.strip_prefix("Key")
        && letter.len() == 1
        && letter.bytes().all(|byte| byte.is_ascii_uppercase())
    {
        return if shift {
            letter.to_owned()
        } else {
            letter.to_ascii_lowercase()
        };
    }
    if let Some(digit) = code.strip_prefix("Digit")
        && digit.len() == 1
        && digit.bytes().all(|byte| byte.is_ascii_digit())
    {
        return digit.to_owned();
    }
    let key = match code {
        "Space" => " ",
        "Minus" => "-",
        "Equal" => "=",
        "Comma" => ",",
        "Period" => ".",
        "Semicolon" => ";",
        "Quote" => "'",
        "Slash" => "/",
        "Backslash" => "\\",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Backquote" => "`",
        "ControlLeft" | "ControlRight" => "Control",
        "ShiftLeft" | "ShiftRight" => "Shift",
        "AltLeft" | "AltRight" => "Alt",
        "MetaLeft" | "MetaRight" => "Meta",
        other => other,
    };
    key.to_owned()
}

/// Turns a capture session's inputs into one combo, as the original's recorder does with the
/// hook's capture events (`KeybindRecorder.tsx`, `handleCaptureEvent` and `handleGlobalKey`):
/// Escape cancels; a modifier pressed is remembered; a key pressed is the combo, with the
/// modifiers the event or the held modifier keys show; modifiers alone are the combo when the
/// last of them is let go (both sides of one modifier make a "both sides" combo); a mouse
/// button 1, 3 or 4 is the combo. After the combo (or the cancel) it takes nothing more.
/// Its `Debug` prints no key.
#[derive(Default)]
pub struct CaptureRecorder {
    held: BTreeSet<String>,
    seen: BTreeSet<String>,
    last_modifier: Option<KeyCombo>,
    saw_key: bool,
    done: bool,
}

impl fmt::Debug for CaptureRecorder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CaptureRecorder")
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

impl CaptureRecorder {
    /// One input of the session; `Some` once it recorded the combo or was cancelled.
    pub fn feed(&mut self, input: &ShortcutInput) -> Option<Recorded> {
        if self.done {
            return None;
        }
        let recorded = match input.mouse_button {
            Some(button) => (input.pressed && CAPTURE_MOUSE_BUTTONS.contains(&button)).then(|| {
                Recorded::Combo(KeyCombo {
                    mouse_button: Some(button),
                    ..Self::modifiers_of(input)
                })
            }),
            None => self.key(input),
        };
        if recorded.is_some() {
            self.done = true;
        }
        recorded
    }

    /// A combo with the input's modifiers and nothing else, global.
    fn modifiers_of(input: &ShortcutInput) -> KeyCombo {
        KeyCombo {
            ctrl: input.modifiers.ctrl,
            alt: input.modifiers.alt,
            shift: input.modifiers.shift,
            meta: input.modifiers.meta,
            global: true,
            ..KeyCombo::default()
        }
    }

    fn key(&mut self, input: &ShortcutInput) -> Option<Recorded> {
        let code = input.code.as_deref().filter(|code| !code.is_empty())?;
        let key = match &input.layout_key {
            Some(key) if key.chars().count() == 1 => key.clone(),
            _ => key_for_code(code, input.modifiers.shift),
        };
        let mut combo = KeyCombo {
            code: Some(code.to_owned()),
            key,
            ..Self::modifiers_of(input)
        };
        let modifier = MODIFIER_CODES.contains(&code);
        if input.pressed {
            if combo.key == "Escape" {
                return Some(Recorded::Cancelled);
            }
            if modifier {
                // A browser's event shows the modifier being pressed; a hook's may not.
                set_modifier(&mut combo, code);
                self.held.insert(code.to_owned());
                self.seen.insert(code.to_owned());
                self.last_modifier = Some(KeyCombo {
                    modifier_only: true,
                    ..combo
                });
                return None;
            }
            for held in &self.held {
                set_modifier(&mut combo, held);
            }
            self.saw_key = true;
            return Some(Recorded::Combo(combo));
        }
        if !modifier || self.saw_key {
            return None;
        }
        self.held.remove(code);
        if !self.held.is_empty() {
            return None;
        }
        let combo = self.last_modifier.take().unwrap_or(KeyCombo {
            modifier_only: true,
            ..combo
        });
        Some(Recorded::Combo(self.modifier_release(combo)))
    }

    /// `commitModifierRelease`: one modifier whose two sides were both pressed is "both
    /// sides" of it.
    fn modifier_release(&self, combo: KeyCombo) -> KeyCombo {
        let flags = [combo.ctrl, combo.alt, combo.shift, combo.meta]
            .into_iter()
            .filter(|flag| *flag)
            .count();
        if flags == 1
            && let Some((left, _)) = BOTH_SIDES
                .into_iter()
                .find(|(left, right)| self.seen.contains(*left) && self.seen.contains(*right))
        {
            return KeyCombo {
                code: Some(left.to_owned()),
                both_sides: true,
                ..combo
            };
        }
        combo
    }
}

/// Sets the flag of the modifier key `code` in `combo`.
fn set_modifier(combo: &mut KeyCombo, code: &str) {
    match code {
        "ControlLeft" | "ControlRight" => combo.ctrl = true,
        "AltLeft" | "AltRight" => combo.alt = true,
        "ShiftLeft" | "ShiftRight" => combo.shift = true,
        "MetaLeft" | "MetaRight" => combo.meta = true,
        _ => {}
    }
}

/// The capture session, shared by the runtime and the back end's sink.
#[derive(Debug, Default)]
struct Capture {
    /// Counts sessions, so the limit of an earlier one closes nothing.
    session: u64,
    open: bool,
    recorder: CaptureRecorder,
}

fn lock(capture: &Mutex<Capture>) -> MutexGuard<'_, Capture> {
    // Nothing is left half-written by a panic while it is held.
    capture.lock().unwrap_or_else(PoisonError::into_inner)
}

fn keybind(action: KeybindAction) -> CoreEvent {
    CoreEvent::User(UserAction::Shell(ShellAction::Keybind(action)))
}

/// What the store is told of one back-end output: the input itself (core's matcher, which
/// only releases while the recorder is open) and, while a capture session is open, the combo
/// it completed.
fn route(output: BackendOutput, capture: &Mutex<Capture>) -> Vec<CoreEvent> {
    let shell = |event| CoreEvent::Shell(event);
    match output {
        BackendOutput::Input(input) => {
            let recorded = {
                let mut capture = lock(capture);
                if capture.open {
                    let recorded = capture.recorder.feed(&input);
                    if recorded.is_some() {
                        capture.open = false;
                    }
                    recorded
                } else {
                    None
                }
            };
            let mut events = vec![shell(ShellEvent::ShortcutInput(input))];
            match recorded {
                Some(Recorded::Combo(combo)) => {
                    tracing::debug!("the recorder's capture took a shortcut");
                    events.push(keybind(KeybindAction::Captured(combo)));
                }
                Some(Recorded::Cancelled) => {
                    tracing::debug!("the recorder's capture was cancelled");
                    events.push(keybind(KeybindAction::CancelRecord));
                }
                None => {}
            }
            events
        }
        BackendOutput::Event(event) => vec![shell(ShellEvent::Shortcut(event))],
        BackendOutput::Status(status) => {
            tracing::info!(?status, "global shortcuts");
            vec![shell(ShellEvent::Backend(status))]
        }
        BackendOutput::Portal(update) => update
            .into_shell()
            .map(|update| shell(ShellEvent::Portal(update)))
            .into_iter()
            .collect(),
        BackendOutput::Session(event) => {
            tracing::info!(?event, "the session changed: global shortcuts let go");
            vec![shell(ShellEvent::Session(event))]
        }
    }
}

// ---------------------------------------------------------------------------------------
// The runtime's part
// ---------------------------------------------------------------------------------------

/// The shortcuts' part of the effect runtime (the executor holds it).
pub(crate) struct ShortcutsRuntime {
    /// The back end's thread's queue: the store's commands, done in order.
    work: Option<std::sync::mpsc::Sender<ShortcutsCommand>>,
    thread: Option<std::thread::JoinHandle<()>>,
    capture: Arc<Mutex<Capture>>,
    capture_limit: Duration,
    keyboard_readable: KeyboardProbe,
    reprobe_every: Duration,
    reprobe: Option<JoinHandle<()>>,
    sink: Sink,
}

impl ShortcutsRuntime {
    /// Starts the back end's thread and tells the store the environment (with `input_hook`,
    /// `--input-hook`, applied). Everything reaches the store through `sink`.
    pub(crate) fn start(
        platform: ShortcutsPlatform,
        input_hook: InputHookMode,
        sink: &Sink,
    ) -> Self {
        let ShortcutsPlatform {
            env,
            backends,
            keyboard_readable,
            capture_limit,
            reprobe_every,
        } = platform;
        let capture = Arc::new(Mutex::new(Capture::default()));
        let backend_sink = {
            let sink = Arc::clone(sink);
            let capture = Arc::clone(&capture);
            ShortcutSink::new(move |output| {
                for event in route(output, &capture) {
                    sink(event);
                }
            })
        };
        let (work, queue) = std::sync::mpsc::channel();
        let thread = {
            let sink = Arc::clone(sink);
            std::thread::Builder::new()
                .name("shortcuts".to_owned())
                .spawn(move || backend_thread(&queue, &backends, &backend_sink, &sink))
        };
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(error) => {
                tracing::warn!(%error, "cannot start the global shortcuts' thread");
                None
            }
        };
        if let Some(mut env) = env {
            env.input_hook = input_hook;
            tracing::info!(
                os = ?env.os,
                session = ?env.session,
                desktop = ?env.desktop,
                input_hook = input_hook.as_str(),
                keyboard_readable = env.keyboard_readable,
                "global shortcuts: the desktop"
            );
            sink(CoreEvent::Shell(ShellEvent::Environment(env)));
        }
        Self {
            work: Some(work),
            thread,
            capture,
            capture_limit,
            keyboard_readable,
            reprobe_every,
            reprobe: None,
            sink: Arc::clone(sink),
        }
    }

    /// Carries out `command`.
    pub(crate) fn execute(&mut self, command: ShortcutsCommand) {
        match &command {
            ShortcutsCommand::Capture(true) => self.open_capture(),
            ShortcutsCommand::Capture(false)
            | ShortcutsCommand::Stop
            | ShortcutsCommand::Start(_) => lock(&self.capture).open = false,
            ShortcutsCommand::SetBindings(_)
            | ShortcutsCommand::PortalBind
            | ShortcutsCommand::PortalConfigure => {}
        }
        if let Some(work) = &self.work
            && work.send(command).is_err()
        {
            tracing::debug!("the global shortcuts' thread has stopped");
        }
    }

    /// A capture session begins: the next combo the back end sees is the recorder's; after
    /// the limit the recorder is cancelled.
    fn open_capture(&self) {
        let session = {
            let mut capture = lock(&self.capture);
            capture.session += 1;
            capture.open = true;
            capture.recorder = CaptureRecorder::default();
            capture.session
        };
        let capture = Arc::clone(&self.capture);
        let sink = Arc::clone(&self.sink);
        let limit = self.capture_limit;
        tokio::spawn(async move {
            tokio::time::sleep(limit).await;
            let expired = {
                let mut capture = lock(&capture);
                let expired = capture.session == session && capture.open;
                if expired {
                    capture.open = false;
                }
                expired
            };
            if expired {
                tracing::debug!("the recorder's capture timed out");
                sink(keybind(KeybindAction::CancelRecord));
            }
        });
    }

    /// Follows the store after every event: `/dev/input` is looked at again while direct input
    /// is wanted and no keyboard could be read.
    pub(crate) fn follow(&mut self, machine: &Machine) {
        let wanted = machine.shell.system_shortcuts.env.filter(|env| {
            matches!(env.os, Os::Linux)
                && !env.keyboard_readable
                && direct_input_wanted(env, machine)
        });
        match (wanted, &self.reprobe) {
            (Some(env), None) => {
                let probe = Arc::clone(&self.keyboard_readable);
                let sink = Arc::clone(&self.sink);
                let every = self.reprobe_every;
                self.reprobe = Some(tokio::spawn(reprobe(env, probe, every, sink)));
            }
            (None, Some(_)) => {
                if let Some(task) = self.reprobe.take() {
                    task.abort();
                }
            }
            _ => {}
        }
    }

    /// The shutdown: the back end is stopped (it lets go of the input and releases what it
    /// held), waiting at most a few seconds for it.
    pub(crate) async fn shutdown(&mut self) {
        if let Some(task) = self.reprobe.take() {
            task.abort();
        }
        lock(&self.capture).open = false;
        // The thread stops the back end when its queue closes.
        self.work = None;
        if let Some(thread) = self.thread.take() {
            let joined = tokio::task::spawn_blocking(move || thread.join());
            if tokio::time::timeout(STOP_LIMIT, joined).await.is_err() {
                tracing::warn!("the global shortcuts' back end is slow to stop; not waiting");
            }
        }
    }
}

/// Looks at `/dev/input` every `every` until a keyboard can be read, then tells the store.
async fn reprobe(env: Env, probe: KeyboardProbe, every: Duration, sink: Sink) {
    loop {
        tokio::time::sleep(every).await;
        let probe = Arc::clone(&probe);
        let Ok(readable) = tokio::task::spawn_blocking(move || probe()).await else {
            return;
        };
        if readable {
            tracing::info!("a keyboard can be read now: direct input is available");
            sink(CoreEvent::Shell(ShellEvent::Environment(Env {
                keyboard_readable: true,
                ..env
            })));
            return;
        }
    }
}

/// The back end's thread: makes, starts, tells and stops the back end as the store asks, and
/// stops it when the queue closes.
fn backend_thread(
    queue: &std::sync::mpsc::Receiver<ShortcutsCommand>,
    backends: &BackendFactory,
    backend_sink: &ShortcutSink,
    sink: &Sink,
) {
    let mut backend: Option<Box<dyn ShortcutBackend>> = None;
    let mut bindings: Vec<(ShortcutAction, KeyCombo)> = Vec::new();
    while let Ok(command) = queue.recv() {
        match command {
            ShortcutsCommand::Start(kind) => {
                start(&mut backend, kind, &bindings, backends, backend_sink, sink);
            }
            ShortcutsCommand::Stop => {
                if let Some(mut running) = backend.take() {
                    let kind = running.kind();
                    running.stop();
                    tracing::info!(?kind, "global shortcuts stopped");
                }
            }
            ShortcutsCommand::SetBindings(list) => {
                bindings = list;
                if let Some(running) = &mut backend {
                    running.set_bindings(&bindings);
                }
            }
            ShortcutsCommand::PortalBind => {
                if let Some(running) = &mut backend {
                    running.portal_bind();
                }
            }
            ShortcutsCommand::PortalConfigure => {
                if let Some(running) = &mut backend {
                    running.portal_configure();
                }
            }
            ShortcutsCommand::Capture(on) => {
                if let Some(running) = &mut backend {
                    running.capture(on);
                }
            }
        }
    }
    if let Some(mut running) = backend.take() {
        running.stop();
    }
}

/// `Start(kind)`: the running back end of that kind is started again (the portal reopens its
/// session); another kind is stopped and the new one made and started. A failure is reported.
fn start(
    backend: &mut Option<Box<dyn ShortcutBackend>>,
    kind: BackendKind,
    bindings: &[(ShortcutAction, KeyCombo)],
    backends: &BackendFactory,
    backend_sink: &ShortcutSink,
    sink: &Sink,
) {
    let failed = |error: BackendError| {
        tracing::warn!(?kind, %error, "global shortcuts cannot start");
        sink(CoreEvent::Shell(ShellEvent::Backend(error.status(kind))));
    };
    if let Some(running) = backend.as_mut()
        && running.kind() == kind
    {
        if let Err(error) = running.start(backend_sink.clone()) {
            *backend = None;
            failed(error);
        }
        return;
    }
    if let Some(mut running) = backend.take() {
        running.stop();
    }
    let Some(mut made) = backends(kind) else {
        failed(BackendError::Unsupported);
        return;
    };
    made.set_bindings(bindings);
    match made.start(backend_sink.clone()) {
        Ok(()) => {
            tracing::info!(?kind, "global shortcuts started");
            *backend = Some(made);
        }
        Err(error) => failed(error),
    }
}

#[cfg(test)]
mod tests {
    use flaxative_core::shell::Modifiers;

    use super::*;

    #[test]
    fn a_devserver_run_grabs_no_shortcut() {
        let config = crate::config::Config {
            devserver: Some("default".to_owned()),
            ..crate::config::Config::default()
        };
        let platform = ShortcutsPlatform::for_config(&config);
        assert!(platform.env.is_none(), "the desktop was looked at");
        assert!(!(platform.keyboard_readable)(), "the keyboard was probed");
    }

    fn input(
        code: &str,
        layout: Option<&str>,
        modifiers: Modifiers,
        pressed: bool,
    ) -> ShortcutInput {
        ShortcutInput {
            code: Some(code.to_owned()),
            layout_key: layout.map(str::to_owned),
            raw_code: 0,
            mouse_button: None,
            modifiers,
            unflagged_modifiers: Vec::new(),
            pressed,
        }
    }

    fn mods(ctrl: bool, alt: bool, shift: bool, meta: bool) -> Modifiers {
        Modifiers {
            ctrl,
            alt,
            shift,
            meta,
        }
    }

    const NONE: Modifiers = Modifiers {
        ctrl: false,
        alt: false,
        shift: false,
        meta: false,
    };

    fn combo_of(recorded: Option<Recorded>) -> KeyCombo {
        match recorded {
            Some(Recorded::Combo(combo)) => combo,
            other => panic!("expected a combo, got {other:?}"),
        }
    }

    #[test]
    fn key_with_held_modifiers_is_the_combo() {
        let mut recorder = CaptureRecorder::default();
        assert_eq!(recorder.feed(&input("ControlLeft", None, NONE, true)), None);
        assert_eq!(
            recorder.feed(&input(
                "ShiftLeft",
                None,
                mods(true, false, false, false),
                true
            )),
            None
        );
        // The hook's event lost the flags: the held keys give them.
        let combo = combo_of(recorder.feed(&input("KeyM", None, NONE, true)));
        assert_eq!(combo.code.as_deref(), Some("KeyM"));
        assert_eq!(combo.key, "m");
        assert!(combo.ctrl && combo.shift && !combo.alt && !combo.meta);
        assert!(combo.global && !combo.modifier_only);
        // One combo only.
        assert_eq!(recorder.feed(&input("KeyN", None, NONE, true)), None);
    }

    #[test]
    fn layout_key_is_kept_and_shift_upper_cases() {
        let mut recorder = CaptureRecorder::default();
        let combo = combo_of(recorder.feed(&input("KeyQ", Some("a"), NONE, true)));
        assert_eq!(
            (combo.code.as_deref(), combo.key.as_str()),
            (Some("KeyQ"), "a")
        );
        let mut recorder = CaptureRecorder::default();
        let combo =
            combo_of(recorder.feed(&input("KeyQ", None, mods(false, false, true, false), true)));
        assert_eq!(combo.key, "Q");
        assert_eq!(key_for_code("Digit7", false), "7");
        assert_eq!(key_for_code("Slash", false), "/");
        assert_eq!(key_for_code("F13", false), "F13");
    }

    #[test]
    fn escape_cancels() {
        let mut recorder = CaptureRecorder::default();
        assert_eq!(
            recorder.feed(&input("Escape", None, NONE, true)),
            Some(Recorded::Cancelled)
        );
        assert_eq!(recorder.feed(&input("KeyA", None, NONE, true)), None);
    }

    #[test]
    fn modifier_alone_is_committed_on_release() {
        let mut recorder = CaptureRecorder::default();
        assert_eq!(recorder.feed(&input("AltLeft", None, NONE, true)), None);
        let combo = combo_of(recorder.feed(&input("AltLeft", None, NONE, false)));
        assert!(combo.modifier_only && combo.alt && !combo.both_sides);
        assert_eq!(combo.code.as_deref(), Some("AltLeft"));
    }

    #[test]
    fn both_sides_of_one_modifier() {
        let mut recorder = CaptureRecorder::default();
        let shift = mods(false, false, true, false);
        assert_eq!(recorder.feed(&input("ShiftLeft", None, NONE, true)), None);
        assert_eq!(recorder.feed(&input("ShiftRight", None, shift, true)), None);
        assert_eq!(recorder.feed(&input("ShiftLeft", None, shift, false)), None);
        let combo = combo_of(recorder.feed(&input("ShiftRight", None, shift, false)));
        assert!(combo.modifier_only && combo.both_sides && combo.shift);
        assert_eq!(combo.code.as_deref(), Some("ShiftLeft"));
    }

    #[test]
    fn mouse_buttons_3_and_4_only() {
        let mouse = |button, pressed| ShortcutInput {
            code: None,
            layout_key: None,
            raw_code: 0,
            mouse_button: Some(button),
            modifiers: NONE,
            unflagged_modifiers: Vec::new(),
            pressed,
        };
        let mut recorder = CaptureRecorder::default();
        assert_eq!(recorder.feed(&mouse(0, true)), None);
        assert_eq!(recorder.feed(&mouse(4, false)), None);
        let combo = combo_of(recorder.feed(&mouse(4, true)));
        assert_eq!(combo.mouse_button, Some(4));
        assert!(combo.key.is_empty() && combo.global);
    }

    #[test]
    fn recorded_debug_prints_no_key() {
        let combo = KeyCombo {
            code: Some("KeyZ".to_owned()),
            key: "z".to_owned(),
            ..KeyCombo::default()
        };
        let printed = format!("{:?}", Recorded::Combo(combo));
        assert!(!printed.contains("KeyZ") && !printed.contains('z'));
        let mut recorder = CaptureRecorder::default();
        recorder.feed(&input("KeyZ", Some("z"), NONE, true));
        assert!(!format!("{recorder:?}").contains("KeyZ"));
    }

    #[test]
    fn sessions_and_desktops() {
        assert_eq!(
            session_type(Some("x11"), Some(":0"), true),
            SessionType::X11
        );
        assert_eq!(
            session_type(Some("wayland"), Some(":0"), true),
            SessionType::Wayland
        );
        assert_eq!(
            session_type(Some("wayland"), Some(":0"), false),
            SessionType::XWayland
        );
        assert_eq!(
            session_type(Some("wayland"), None, false),
            SessionType::Wayland
        );
        assert_eq!(session_type(None, None, true), SessionType::Wayland);
        assert_eq!(session_type(None, Some(":1"), false), SessionType::X11);
        assert_eq!(session_type(Some("tty"), None, false), SessionType::X11);

        assert_eq!(
            desktop(Some("KDE"), Some("6"), None),
            Desktop::Kde { major: 6 }
        );
        assert_eq!(
            desktop(Some("KDE"), Some("5 "), None),
            Desktop::Kde { major: 5 }
        );
        assert_eq!(desktop(Some("KDE"), None, None), Desktop::Kde { major: 0 });
        assert_eq!(desktop(Some("ubuntu:GNOME"), None, None), Desktop::Gnome);
        assert_eq!(desktop(Some("Hyprland"), None, None), Desktop::Hyprland);
        assert_eq!(desktop(None, None, Some("abc")), Desktop::Hyprland);
        assert_eq!(desktop(Some("sway"), None, None), Desktop::Other);
    }

    #[test]
    fn linux_env_from_variables() {
        let vars = |name: &str| match name {
            "XDG_SESSION_TYPE" => Some("wayland".to_owned()),
            "XDG_CURRENT_DESKTOP" => Some("KDE".to_owned()),
            "KDE_SESSION_VERSION" => Some("6".to_owned()),
            _ => None,
        };
        let env = linux_env(&vars, true, true);
        assert_eq!(env.os, Os::Linux);
        assert_eq!(env.session, SessionType::Wayland);
        assert_eq!(env.desktop, Desktop::Kde { major: 6 });
        assert!(env.keyboard_readable && !env.direct_input);
        assert_eq!(env.input_hook, InputHookMode::Auto);
    }

    #[test]
    fn route_maps_every_output() {
        use flaxative_core::shell::{BackendStatus, SessionEvent, ShortcutEvent};

        let capture = Mutex::new(Capture::default());
        let event = ShortcutEvent {
            action: ShortcutAction::ToggleMute,
            pressed: true,
        };
        assert!(matches!(
            route(BackendOutput::Event(event), &capture).as_slice(),
            [CoreEvent::Shell(ShellEvent::Shortcut(got))] if *got == event
        ));
        assert!(matches!(
            route(BackendOutput::Status(BackendStatus::Stopped), &capture).as_slice(),
            [CoreEvent::Shell(ShellEvent::Backend(
                BackendStatus::Stopped
            ))]
        ));
        assert!(matches!(
            route(BackendOutput::Session(SessionEvent::Suspending), &capture).as_slice(),
            [CoreEvent::Shell(ShellEvent::Session(
                SessionEvent::Suspending
            ))]
        ));
        // Not capturing: the input goes to the matcher only.
        assert!(matches!(
            route(
                BackendOutput::Input(input("KeyA", None, NONE, true)),
                &capture
            )
            .as_slice(),
            [CoreEvent::Shell(ShellEvent::ShortcutInput(_))]
        ));
        // Capturing: and the one combo to the recorder.
        lock(&capture).open = true;
        assert!(matches!(
            route(
                BackendOutput::Input(input("KeyA", None, NONE, true)),
                &capture
            )
            .as_slice(),
            [
                CoreEvent::Shell(ShellEvent::ShortcutInput(_)),
                CoreEvent::User(UserAction::Shell(ShellAction::Keybind(
                    KeybindAction::Captured(_)
                ))),
            ]
        ));
        assert!(!lock(&capture).open);
    }
}

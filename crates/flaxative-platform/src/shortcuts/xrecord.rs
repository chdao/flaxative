// SPDX-License-Identifier: AGPL-3.0-or-later
//! Global shortcuts on X11 through the RECORD extension (spec §8.3): observe every client's
//! key and button events, swallow nothing.
//!
//! Ported from the original (AGPL-3.0-or-later, like this client), fork commit ba98441b4:
//! `fluxer_desktop/native/linux-input-hook/src/hook.rs` (the record context, the worker, the
//! decoding, the releases when the stream ends), `env.rs` (pure X11 sessions only),
//! `keymap.rs` (the keysym names), `modifiers.rs` and `mouse.rs`; the translation into the
//! matcher's input is `keyCodeIdentity` / `translateNativeHookEvent` of
//! `fluxer_desktop/src/main/GlobalShortcutsNative.ts` (`x11KeycodeToDomCode`, the key name as
//! the layout's key, `AltRight` as the modifier X11 does not flag).
//!
//! Two connections: the control one creates the record context over all clients for
//! `KeyPress`…`ButtonRelease`, the data one runs the blocking `RecordEnableContext` on a
//! worker thread. `start` waits at most [`START_TIMEOUT`] for the stream's start. The keyboard
//! mapping is read again on a keyboard `MappingNotify`. When the stream ends (stopped, or the
//! server went away), every key and button still held is released, then `Status(Stopped)` is
//! sent once. Refused (`Unsupported`) unless the session is pure X11: under XWayland the
//! record would see only X11 clients' input.
//!
//! The parsing ([`parse_record_data`]), the session check ([`display_server_from`]) and the
//! held-input bookkeeping ([`HeldInputs`]) are pure and tested on every OS; the connection
//! part exists on Linux and the BSDs. Nothing here logs a key: errors are logged by what
//! failed, never with event data.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use flaxative_core::shell::{Modifiers, ShortcutInput};

use super::ShortcutBackend;
use super::keys;

/// How long `start` waits for the record stream to begin (`START_TIMEOUT`).
pub const START_TIMEOUT: Duration = Duration::from_secs(2);

/// X11's device events, the range the record context asks for.
const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;

/// The size of one event in the record data (`xEvent`).
const EVENT_SIZE: usize = 32;

/// The event's `state` field, at this offset of the 32 bytes (`XKeyButtonProto::state`).
const STATE_OFFSET: usize = 28;

/// The modifier masks of the event's `state` (`modifiers.rs`).
const SHIFT_MASK: u16 = 1 << 0;
const CONTROL_MASK: u16 = 1 << 2;
const MOD1_MASK: u16 = 1 << 3;
const MOD4_MASK: u16 = 1 << 6;

/// The modifier key X11 does not show in the event's flags (`X11_UNFLAGGED_MODIFIER_CODES`):
/// `AltRight` is `ISO_Level3_Shift` on many layouts.
const UNFLAGGED_MODIFIER_CODES: [&str; 1] = ["AltRight"];

// ---------------------------------------------------------------------------------------
// The session
// ---------------------------------------------------------------------------------------

/// What kind of display server the session runs (`env.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DisplayServer {
    X11,
    Wayland,
    /// Wayland with an X server for X11 clients: XRecord would see only theirs.
    WaylandWithXwayland,
    Unknown,
}

impl DisplayServer {
    /// Only a pure X11 session records every application's input (`supports_global_xrecord`).
    #[must_use]
    pub const fn supports_global_xrecord(self) -> bool {
        matches!(self, Self::X11)
    }

    /// The session this process runs in, from `XDG_SESSION_TYPE`, `DISPLAY` and whether the
    /// Wayland socket exists (`detect_display_server`).
    #[must_use]
    pub fn detect() -> Self {
        let socket = wayland_socket_path(
            std::env::var_os("WAYLAND_DISPLAY").as_deref(),
            std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        );
        display_server_from(
            std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
            std::env::var("DISPLAY").ok().as_deref(),
            socket.is_some_and(|path| path.exists()),
        )
    }
}

/// The Wayland socket `WAYLAND_DISPLAY` names: absolute, or in `XDG_RUNTIME_DIR`
/// (`wayland_socket_path`).
#[must_use]
pub fn wayland_socket_path(
    wayland_display: Option<&OsStr>,
    xdg_runtime_dir: Option<&OsStr>,
) -> Option<PathBuf> {
    let display = Path::new(wayland_display.filter(|value| !value.is_empty())?);
    if display.is_absolute() {
        return Some(display.to_path_buf());
    }
    let runtime_dir = xdg_runtime_dir.filter(|value| !value.is_empty())?;
    Some(Path::new(runtime_dir).join(display))
}

/// The session from `XDG_SESSION_TYPE`, `DISPLAY` and whether a Wayland socket exists
/// (`detect_from`): `x11` is X11 whatever else is set.
#[must_use]
pub fn display_server_from(
    xdg_session_type: Option<&str>,
    display: Option<&str>,
    wayland_socket_exists: bool,
) -> DisplayServer {
    let has_x11 = display.is_some_and(|value| !value.is_empty());
    let is_wayland = match xdg_session_type {
        Some("x11") => return DisplayServer::X11,
        Some("wayland") => true,
        _ => wayland_socket_exists,
    };
    match (is_wayland, has_x11) {
        (true, true) => DisplayServer::WaylandWithXwayland,
        (true, false) => DisplayServer::Wayland,
        (false, true) => DisplayServer::X11,
        (false, false) => DisplayServer::Unknown,
    }
}

// ---------------------------------------------------------------------------------------
// The keymap and the keysym names
// ---------------------------------------------------------------------------------------

/// The first keysym of every keycode, as `GetKeyboardMapping` answered (`KeysymCache`). Its
/// `Debug` prints `Keymap(…)`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Keymap {
    min_keycode: u8,
    syms: Vec<u32>,
}

impl Keymap {
    /// The keymap of a `GetKeyboardMapping` reply for keycodes from `min_keycode` on, with
    /// `keysyms_per_keycode` keysyms each; only the first (unshifted) one is kept.
    #[must_use]
    pub fn new(min_keycode: u8, keysyms_per_keycode: u8, keysyms: &[u32]) -> Self {
        let per = usize::from(keysyms_per_keycode);
        let syms = if per == 0 {
            Vec::new()
        } else {
            keysyms.chunks_exact(per).map(|chunk| chunk[0]).collect()
        };
        Self { min_keycode, syms }
    }

    /// The keysym of `keycode`; 0 (`NoSymbol`) when it has none.
    #[must_use]
    pub fn keysym(&self, keycode: u8) -> u32 {
        keycode
            .checked_sub(self.min_keycode)
            .and_then(|index| self.syms.get(usize::from(index)))
            .copied()
            .unwrap_or(0)
    }
}

impl fmt::Debug for Keymap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Keymap(…)")
    }
}

/// The key name of a keysym (`KEYSYM_TABLE` of `keymap.rs`), which the matcher reads as the
/// layout's key.
#[must_use]
pub fn keysym_name(keysym: u32) -> Option<&'static str> {
    KEYSYM_TABLE
        .iter()
        .find(|(sym, _)| *sym == keysym)
        .map(|(_, name)| *name)
}

// ---------------------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------------------

/// The modifiers of an event's `state` (`modifiers::from_state`).
fn modifiers_of(state: u16) -> Modifiers {
    Modifiers {
        ctrl: state & CONTROL_MASK != 0,
        alt: state & MOD1_MASK != 0,
        shift: state & SHIFT_MASK != 0,
        meta: state & MOD4_MASK != 0,
    }
}

fn unflagged_modifiers() -> Vec<String> {
    UNFLAGGED_MODIFIER_CODES
        .iter()
        .map(|code| (*code).to_owned())
        .collect()
}

/// A key's input: its DOM `code` by keycode, the keysym's name as the layout's key, the
/// keycode as what the release is matched on.
fn key_input(keycode: u8, keymap: &Keymap, modifiers: Modifiers, pressed: bool) -> ShortcutInput {
    ShortcutInput {
        code: keys::x11_to_dom(u32::from(keycode)).map(str::to_owned),
        layout_key: keysym_name(keymap.keysym(keycode)).map(str::to_owned),
        raw_code: u32::from(keycode),
        mouse_button: None,
        modifiers,
        unflagged_modifiers: unflagged_modifiers(),
        pressed,
    }
}

/// A mouse button's input, in the browser's numbering.
fn button_input(button: u8, modifiers: Modifiers, pressed: bool) -> ShortcutInput {
    ShortcutInput {
        code: None,
        layout_key: None,
        raw_code: 0,
        mouse_button: Some(button),
        modifiers,
        unflagged_modifiers: unflagged_modifiers(),
        pressed,
    }
}

/// One event of the data: how many bytes it takes (0 to stop) and its input, if it is one
/// (`decode_one`).
fn decode_one(data: &[u8], keymap: &Keymap) -> (usize, Option<ShortcutInput>) {
    let Some(&kind) = data.first() else {
        return (0, None);
    };
    match kind {
        KEY_PRESS | KEY_RELEASE | BUTTON_PRESS | BUTTON_RELEASE => {
            let Some(event) = data.get(..EVENT_SIZE) else {
                return (0, None);
            };
            let detail = event[1];
            let state = u16::from_ne_bytes([event[STATE_OFFSET], event[STATE_OFFSET + 1]]);
            let modifiers = modifiers_of(state);
            let input = match kind {
                KEY_PRESS => Some(key_input(detail, keymap, modifiers, true)),
                KEY_RELEASE => Some(key_input(detail, keymap, modifiers, false)),
                _ => keys::x11_mouse_button(u32::from(detail))
                    .map(|button| button_input(button, modifiers, kind == BUTTON_PRESS)),
            };
            (EVENT_SIZE, input)
        }
        // An error or a reply carries its extra length in 4-byte units at offset 4.
        0 => {
            let Some(length) = data.get(4..8) else {
                return (0, None);
            };
            let length = u32::from_ne_bytes([length[0], length[1], length[2], length[3]]);
            let consumed = usize::try_from(length)
                .ok()
                .and_then(|length| length.checked_mul(4))
                .and_then(|extra| extra.checked_add(EVENT_SIZE))
                .unwrap_or(0);
            (consumed, None)
        }
        _ => (EVENT_SIZE, None),
    }
}

/// The inputs in the data of one `RecordEnableContext` reply from the server, in order: key
/// presses and releases, and button presses and releases of the buttons the matcher knows
/// (not the wheel). Anything else is skipped; data that does not parse ends it.
#[must_use]
pub fn parse_record_data(data: &[u8], keymap: &Keymap) -> Vec<ShortcutInput> {
    let mut inputs = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        let (consumed, input) = decode_one(rest, keymap);
        inputs.extend(input);
        if consumed == 0 || consumed > rest.len() {
            break;
        }
        rest = &rest[consumed..];
    }
    inputs
}

// ---------------------------------------------------------------------------------------
// Held inputs
// ---------------------------------------------------------------------------------------

/// The keys and buttons pressed and not yet released (`HeldInputs`), released when the stream
/// ends. Its `Debug` prints `HeldInputs(…)`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct HeldInputs {
    keys: BTreeSet<u8>,
    buttons: BTreeSet<u8>,
}

impl HeldInputs {
    /// Notes one input.
    pub fn track(&mut self, input: &ShortcutInput) {
        if let Some(button) = input.mouse_button {
            if input.pressed {
                self.buttons.insert(button);
            } else {
                self.buttons.remove(&button);
            }
            return;
        }
        let Ok(keycode) = u8::try_from(input.raw_code) else {
            return;
        };
        if input.pressed {
            self.keys.insert(keycode);
        } else {
            self.keys.remove(&keycode);
        }
    }

    /// A release, without modifiers, of every key and then every button held; nothing is
    /// held afterwards.
    pub fn take_releases(&mut self, keymap: &Keymap) -> Vec<ShortcutInput> {
        let modifiers = Modifiers::default();
        let keys = std::mem::take(&mut self.keys)
            .into_iter()
            .map(|keycode| key_input(keycode, keymap, modifiers, false));
        let buttons = std::mem::take(&mut self.buttons)
            .into_iter()
            .map(|button| button_input(button, modifiers, false));
        keys.chain(buttons).collect()
    }
}

impl fmt::Debug for HeldInputs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HeldInputs(…)")
    }
}

// ---------------------------------------------------------------------------------------
// The back end
// ---------------------------------------------------------------------------------------

/// The XRecord back end of this OS for [`super::system_backend`]: on Linux and the BSDs, not
/// started; elsewhere none.
#[must_use]
pub fn system() -> Option<Box<dyn ShortcutBackend>> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Some(Box::new(XRecordBackend::new()))
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        None
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
pub use record::XRecordBackend;

#[cfg(all(unix, not(target_os = "macos")))]
mod record {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread::{self, JoinHandle};

    use flaxative_core::shell::{BackendKind, BackendStatus, KeyCombo, ShortcutAction};
    use x11rb::connection::{Connection as _, RequestConnection as _};
    use x11rb::errors::ReplyError;
    use x11rb::protocol::Event;
    use x11rb::protocol::record::{self, ConnectionExt as _, ExtRange, Range, Range8, Range16};
    use x11rb::protocol::xproto::{ConnectionExt as _, Mapping};
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

    use super::{
        BUTTON_RELEASE, DisplayServer, HeldInputs, KEY_PRESS, Keymap, START_TIMEOUT,
        parse_record_data,
    };
    use crate::shortcuts::{BackendError, BackendOutput, ShortcutBackend, ShortcutSink};

    /// `RecordEnableContext` reply categories (`RECORD_FROM_SERVER`, `RECORD_START_OF_DATA`).
    const RECORD_FROM_SERVER: u8 = 0;
    const RECORD_START_OF_DATA: u8 = 4;

    /// Global shortcuts through XRecord. Its `Debug` prints no key.
    #[derive(Debug)]
    pub struct XRecordBackend {
        session: DisplayServer,
        /// The display to open; `None` is `DISPLAY`.
        display: Option<String>,
        active: Option<Active>,
    }

    /// A running record: the control connection, the context, the worker.
    #[derive(Debug)]
    struct Active {
        ctrl: Arc<RustConnection>,
        context: record::Context,
        worker: Option<JoinHandle<()>>,
        shared: Arc<Shared>,
    }

    /// What the back end and its worker share.
    #[derive(Debug)]
    struct Shared {
        sink: ShortcutSink,
        /// Set by `stop`: the stream's end is not a loss.
        stopping: AtomicBool,
        /// `Status(Stopped)` was sent.
        reported: AtomicBool,
    }

    impl Shared {
        /// Sends `Status(Stopped)` the first time only.
        fn report_stopped(&self) {
            if !self.reported.swap(true, Ordering::AcqRel) {
                self.sink
                    .send(BackendOutput::Status(BackendStatus::Stopped));
            }
        }
    }

    impl Default for XRecordBackend {
        fn default() -> Self {
            Self::new()
        }
    }

    impl XRecordBackend {
        /// The back end for this session, on `DISPLAY`.
        #[must_use]
        pub fn new() -> Self {
            Self::with_session(DisplayServer::detect(), None)
        }

        /// The back end as if the session were `session`, on `display` (`None`: `DISPLAY`).
        /// Tests use it to record on a private `Xvfb`.
        #[must_use]
        pub fn with_session(session: DisplayServer, display: Option<String>) -> Self {
            Self {
                session,
                display,
                active: None,
            }
        }

        fn connect(&self) -> Result<RustConnection, BackendError> {
            x11rb::connect(self.display.as_deref())
                .map(|(connection, _)| connection)
                .map_err(|error| {
                    tracing::warn!(%error, "XRecord shortcuts: no X display");
                    BackendError::StartFailed
                })
        }
    }

    /// Logs why the start failed (never with event data) and gives `StartFailed`.
    fn start_failed(step: &'static str, error: &dyn std::fmt::Display) -> BackendError {
        tracing::warn!(step, %error, "XRecord shortcuts could not start");
        BackendError::StartFailed
    }

    /// The record context's range: device events from `KeyPress` to `ButtonRelease`.
    fn device_range() -> Range {
        let empty = Range8 { first: 0, last: 0 };
        let empty_ext = ExtRange {
            major: empty,
            minor: Range16 { first: 0, last: 0 },
        };
        Range {
            core_requests: empty,
            core_replies: empty,
            ext_requests: empty_ext,
            ext_replies: empty_ext,
            delivered_events: empty,
            device_events: Range8 {
                first: KEY_PRESS,
                last: BUTTON_RELEASE,
            },
            errors: empty,
            client_started: false,
            client_died: false,
        }
    }

    /// The keyboard mapping of the server.
    fn fetch_keymap(connection: &RustConnection) -> Result<Keymap, ReplyError> {
        let setup = connection.setup();
        let min_keycode = setup.min_keycode;
        let count = setup
            .max_keycode
            .saturating_sub(min_keycode)
            .saturating_add(1);
        let reply = connection
            .get_keyboard_mapping(min_keycode, count)?
            .reply()?;
        Ok(Keymap::new(
            min_keycode,
            reply.keysyms_per_keycode,
            &reply.keysyms,
        ))
    }

    impl ShortcutBackend for XRecordBackend {
        fn kind(&self) -> BackendKind {
            BackendKind::XRecord
        }

        fn start(&mut self, sink: ShortcutSink) -> Result<(), BackendError> {
            if self.active.is_some() {
                return Ok(());
            }
            if !self.session.supports_global_xrecord() {
                return Err(BackendError::Unsupported);
            }
            let ctrl = self.connect()?;
            let data = self.connect()?;
            let has_record = ctrl
                .extension_information(record::X11_EXTENSION_NAME)
                .map_err(|error| start_failed("QueryExtension", &error))?
                .is_some();
            if !has_record {
                tracing::warn!("XRecord shortcuts: the X server has no RECORD extension");
                return Err(BackendError::StartFailed);
            }
            ctrl.record_query_version(
                u16::try_from(record::X11_XML_VERSION.0).unwrap_or(1),
                u16::try_from(record::X11_XML_VERSION.1).unwrap_or(13),
            )
            .map_err(|error| start_failed("RecordQueryVersion", &error))?
            .reply()
            .map_err(|error| start_failed("RecordQueryVersion", &error))?;
            let keymap =
                fetch_keymap(&ctrl).map_err(|error| start_failed("GetKeyboardMapping", &error))?;
            let context = ctrl
                .generate_id()
                .map_err(|error| start_failed("GenerateId", &error))?;
            ctrl.record_create_context(
                context,
                0,
                &[record::CS::ALL_CLIENTS.into()],
                &[device_range()],
            )
            .map_err(|error| start_failed("RecordCreateContext", &error))?
            .check()
            .map_err(|error| start_failed("RecordCreateContext", &error))?;

            let ctrl = Arc::new(ctrl);
            let shared = Arc::new(Shared {
                sink,
                stopping: AtomicBool::new(false),
                reported: AtomicBool::new(false),
            });
            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let (go_tx, go_rx) = mpsc::sync_channel(1);
            let worker = Worker {
                ctrl: Arc::clone(&ctrl),
                context,
                keymap,
                shared: Arc::clone(&shared),
                held: HeldInputs::default(),
            };
            let spawned = thread::Builder::new()
                .name("flaxative-xrecord".to_owned())
                .spawn(move || worker.run(&data, &ready_tx, &go_rx));
            let worker = match spawned {
                Ok(worker) => worker,
                Err(error) => {
                    let _ = ctrl.record_free_context(context);
                    let _ = ctrl.flush();
                    return Err(start_failed("thread spawn", &error));
                }
            };
            match ready_rx.recv_timeout(START_TIMEOUT) {
                Ok(true) => {
                    shared
                        .sink
                        .send(BackendOutput::Status(BackendStatus::Started(
                            BackendKind::XRecord,
                        )));
                    // The worker waits for this before it sends anything.
                    let _ = go_tx.send(());
                    self.active = Some(Active {
                        ctrl,
                        context,
                        worker: Some(worker),
                        shared,
                    });
                    Ok(())
                }
                outcome => {
                    if outcome.is_err() {
                        tracing::warn!(
                            "XRecord shortcuts: the record stream did not start in time"
                        );
                    }
                    // Nothing was sent; the worker, told nothing, ends without sending. It is
                    // not joined: a server that never answered could hold it.
                    shared.stopping.store(true, Ordering::Release);
                    shared.reported.store(true, Ordering::Release);
                    drop(go_tx);
                    let _ = ctrl.record_disable_context(context);
                    let _ = ctrl.record_free_context(context);
                    let _ = ctrl.flush();
                    Err(BackendError::StartFailed)
                }
            }
        }

        fn set_bindings(&mut self, _bindings: &[(ShortcutAction, KeyCombo)]) {
            // Raw inputs go to core's matcher; the bindings are the portal's business.
        }

        fn capture(&mut self, _on: bool) {
            // Every input is reported anyway; the runtime gives the recorder its one.
        }

        fn stop(&mut self) {
            let Some(mut active) = self.active.take() else {
                return;
            };
            active.shared.stopping.store(true, Ordering::Release);
            // Disabling ends the stream (`RecordEnableContext` answers end-of-data), which
            // lets the worker release what is held and return.
            let _ = active.ctrl.record_disable_context(active.context);
            let _ = active.ctrl.sync();
            if let Some(worker) = active.worker.take() {
                let _ = worker.join();
            }
            let _ = active.ctrl.record_free_context(active.context);
            let _ = active.ctrl.sync();
            active.shared.report_stopped();
        }
    }

    impl Drop for XRecordBackend {
        fn drop(&mut self) {
            self.stop();
        }
    }

    /// The worker thread's state (`Worker`).
    struct Worker {
        ctrl: Arc<RustConnection>,
        context: record::Context,
        keymap: Keymap,
        shared: Arc<Shared>,
        held: HeldInputs,
    }

    impl Worker {
        /// Runs the record stream until it ends. `ready` gets `true` once the stream started
        /// (`false`, or nothing, if it did not); nothing is sent before `go` says the start was
        /// accepted.
        fn run(
            mut self,
            data: &RustConnection,
            ready: &mpsc::SyncSender<bool>,
            go: &mpsc::Receiver<()>,
        ) {
            let Ok(cookie) = data.record_enable_context(self.context) else {
                let _ = ready.send(false);
                return;
            };
            let mut started = false;
            for reply in cookie {
                if started && self.shared.stopping.load(Ordering::Acquire) {
                    break;
                }
                let reply = match reply {
                    Ok(reply) => reply,
                    Err(_) if !started => {
                        let _ = ready.send(false);
                        return;
                    }
                    Err(ReplyError::ConnectionError(_)) => break,
                    Err(ReplyError::X11Error(_)) => continue,
                };
                if reply.category == RECORD_START_OF_DATA && !started {
                    if ready.send(true).is_err() || go.recv().is_err() {
                        // The start gave up waiting: end without a word.
                        return;
                    }
                    started = true;
                    continue;
                }
                if !started || reply.client_swapped || reply.category != RECORD_FROM_SERVER {
                    continue;
                }
                self.refresh_keymap_on_mapping_change(data);
                for input in parse_record_data(&reply.data, &self.keymap) {
                    self.held.track(&input);
                    self.shared.sink.send(BackendOutput::Input(input));
                }
            }
            if !started {
                let _ = ready.send(false);
                return;
            }
            // The stream ended, stopped or lost: release what is held, then say so once.
            for input in self.held.take_releases(&self.keymap) {
                self.shared.sink.send(BackendOutput::Input(input));
            }
            self.shared.report_stopped();
        }

        /// Reads the keyboard mapping again when the data connection saw a keyboard
        /// `MappingNotify` (`refresh_keysyms_on_mapping_change`).
        fn refresh_keymap_on_mapping_change(&mut self, data: &RustConnection) {
            let mut keyboard_changed = false;
            while let Ok(Some(event)) = data.poll_for_event() {
                if let Event::MappingNotify(notify) = event
                    && notify.request == Mapping::KEYBOARD
                {
                    keyboard_changed = true;
                }
            }
            if !keyboard_changed {
                return;
            }
            if let Ok(keymap) = fetch_keymap(&self.ctrl) {
                self.keymap = keymap;
            }
            while let Ok(Some(_)) = self.ctrl.poll_for_event() {}
        }
    }
}

/// The keysym names of the original (`KEYSYM_TABLE` of `keymap.rs`, in its order).
const KEYSYM_TABLE: &[(u32, &str)] = &[
    (0xff1b, "Escape"),
    (0xffbe, "F1"),
    (0xffbf, "F2"),
    (0xffc0, "F3"),
    (0xffc1, "F4"),
    (0xffc2, "F5"),
    (0xffc3, "F6"),
    (0xffc4, "F7"),
    (0xffc5, "F8"),
    (0xffc6, "F9"),
    (0xffc7, "F10"),
    (0xffc8, "F11"),
    (0xffc9, "F12"),
    (0xffca, "F13"),
    (0xffcb, "F14"),
    (0xffcc, "F15"),
    (0xffcd, "F16"),
    (0xffce, "F17"),
    (0xffcf, "F18"),
    (0xffd0, "F19"),
    (0xffd1, "F20"),
    (0xffd2, "F21"),
    (0xffd3, "F22"),
    (0xffd4, "F23"),
    (0xffd5, "F24"),
    (0xff61, "PrintScreen"),
    (0xff14, "ScrollLock"),
    (0xff13, "Pause"),
    (0xff7f, "NumLock"),
    (0xff67, "ContextMenu"),
    (0x0060, "Backquote"),
    (0x007e, "Backquote"),
    (0x0031, "1"),
    (0x0032, "2"),
    (0x0033, "3"),
    (0x0034, "4"),
    (0x0035, "5"),
    (0x0036, "6"),
    (0x0037, "7"),
    (0x0038, "8"),
    (0x0039, "9"),
    (0x0030, "0"),
    (0x002d, "Minus"),
    (0x003d, "Equal"),
    (0xff08, "Backspace"),
    (0xff09, "Tab"),
    (0x0071, "Q"),
    (0x0077, "W"),
    (0x0065, "E"),
    (0x0072, "R"),
    (0x0074, "T"),
    (0x0079, "Y"),
    (0x0075, "U"),
    (0x0069, "I"),
    (0x006f, "O"),
    (0x0070, "P"),
    (0x005b, "BracketLeft"),
    (0x005d, "BracketRight"),
    (0x005c, "Backslash"),
    (0xffe5, "CapsLock"),
    (0x0061, "A"),
    (0x0073, "S"),
    (0x0064, "D"),
    (0x0066, "F"),
    (0x0067, "G"),
    (0x0068, "H"),
    (0x006a, "J"),
    (0x006b, "K"),
    (0x006c, "L"),
    (0x003b, "Semicolon"),
    (0x0027, "Quote"),
    (0xff0d, "Enter"),
    (0xffe1, "ShiftLeft"),
    (0x007a, "Z"),
    (0x0078, "X"),
    (0x0063, "C"),
    (0x0076, "V"),
    (0x0062, "B"),
    (0x006e, "N"),
    (0x006d, "M"),
    (0x002c, "Comma"),
    (0x002e, "Period"),
    (0x002f, "Slash"),
    (0xffe2, "ShiftRight"),
    (0xffe3, "ControlLeft"),
    (0xffeb, "MetaLeft"),
    (0xffe9, "AltLeft"),
    (0x0020, "Space"),
    (0xffea, "AltRight"),
    (0xffec, "MetaRight"),
    (0xffe4, "ControlRight"),
    (0xff80, "Space"),
    (0xff89, "Tab"),
    (0xff8d, "NumpadEnter"),
    (0xffbd, "NumpadEqual"),
    (0xffaa, "NumpadMultiply"),
    (0xffab, "NumpadAdd"),
    (0xffac, "NumpadComma"),
    (0xffad, "NumpadSubtract"),
    (0xffae, "NumpadDecimal"),
    (0xffaf, "NumpadDivide"),
    (0xffb0, "Numpad0"),
    (0xffb1, "Numpad1"),
    (0xffb2, "Numpad2"),
    (0xffb3, "Numpad3"),
    (0xffb4, "Numpad4"),
    (0xffb5, "Numpad5"),
    (0xffb6, "Numpad6"),
    (0xffb7, "Numpad7"),
    (0xffb8, "Numpad8"),
    (0xffb9, "Numpad9"),
    (0xff51, "ArrowLeft"),
    (0xff52, "ArrowUp"),
    (0xff53, "ArrowRight"),
    (0xff54, "ArrowDown"),
    (0xff63, "Insert"),
    (0xffff, "Delete"),
    (0xff50, "Home"),
    (0xff57, "End"),
    (0xff55, "PageUp"),
    (0xff56, "PageDown"),
    (0x1008_ff12, "AudioVolumeMute"),
    (0x1008_ff11, "AudioVolumeDown"),
    (0x1008_ff13, "AudioVolumeUp"),
    (0x1008_ff17, "MediaTrackNext"),
    (0x1008_ff16, "MediaTrackPrevious"),
    (0x1008_ff15, "MediaStop"),
    (0x1008_ff14, "MediaPlayPause"),
    (0x1008_ff26, "BrowserBack"),
    (0x1008_ff27, "BrowserForward"),
    (0x1008_ff29, "BrowserRefresh"),
    (0x1008_ff28, "BrowserStop"),
    (0x1008_ff1b, "BrowserSearch"),
    (0x1008_ff30, "BrowserFavorites"),
    (0x1008_ff18, "BrowserHome"),
    (0x1008_ff19, "LaunchMail"),
    (0x1008_ff32, "LaunchMediaPlayer"),
    (0x1008_ff41, "LaunchApp1"),
    (0x1008_ff42, "LaunchApp2"),
    (0x1008_ff2a, "Power"),
    (0x1008_ff2f, "Sleep"),
    (0x1008_ff2b, "WakeUp"),
    (0xff23, "Convert"),
    (0xff22, "NonConvert"),
    (0xff2d, "KanaMode"),
    (0xff31, "Lang1"),
    (0xff34, "Lang2"),
];

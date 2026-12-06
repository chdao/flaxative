//! Global shortcuts by direct input (spec §8.3 "Direct input", §12): the keyboards and mice
//! of the seat read from `/dev/input/event*`, for the desktops without a shortcuts portal
//! (Sway, COSMIC) and a dependable push-to-talk on KDE. Opt-in ("Use direct input device
//! access"); the client never asks for the permission: it works only when the user can
//! already read the devices.
//!
//! Ported from the original (AGPL-3.0-or-later, like this client), fork commit ba98441b4:
//! `fluxer_desktop/native/linux-evdev/src/linux.rs` (the reader) and `src/logind.rs` (the
//! session gate), and the evdev case of `translateNativeHookEvent` in
//! `fluxer_desktop/src/main/GlobalShortcutsNative.ts`. Differences: no napi, hot-plug by
//! inotify on the input folder only (no udev dependency; a removed device is noticed by its
//! read failing), the seat read from udev's database file when there is one, and a stop
//! that releases what is held (the [`ShortcutBackend`] contract).
//!
//! What it does:
//! - Opens every `event*` node of the seat **read-only and non-blocking, never grabbing**:
//!   other programs see every key as before. A node it may not read yet (`EACCES` right after
//!   it appeared, before udev set its permissions) is tried again after
//!   [`PERMISSION_RETRY_DELAY`].
//! - Ignores auto-repeat; on `SYN_DROPPED` skips to the next `SYN_REPORT` and resyncs the
//!   device's held keys from its key state, releasing what was let go meanwhile.
//! - Takes the modifiers from the keys held on any device (Ctrl on the keyboard, the side
//!   button on the mouse).
//! - Delivers only while the logind session is `Active`, and releases everything held when it
//!   stops being so (a locked session or another seat's typing is not read). Without logind,
//!   no gating, as the original.
//!
//! The event stream → [`ShortcutInput`] state machine, [`EvdevState`], is pure and tested on
//! every OS; the reader around it is Linux only. Nothing here logs, traces or puts in an
//! error a key code: the only log lines are about logind.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;
use std::time::Duration;

use flaxative_core::shell::{Modifiers, ShortcutInput};

use super::ShortcutBackend;
use super::keys;

/// evdev's `EV_SYN`.
pub const EV_SYN: u16 = 0x00;
/// evdev's `EV_KEY`.
pub const EV_KEY: u16 = 0x01;
/// evdev's `SYN_REPORT`.
pub const SYN_REPORT: u16 = 0;
/// evdev's `SYN_DROPPED`.
pub const SYN_DROPPED: u16 = 3;

/// The value of a key event that is the keyboard's auto-repeat.
const REPEAT: i32 = 2;
/// The value of a key press.
const PRESS: i32 = 1;

/// How long a device that refused to open after it appeared waits before the next try
/// (`PERMISSION_RETRY_DELAY`): udev sets its permissions just after creating it.
pub const PERMISSION_RETRY_DELAY: Duration = Duration::from_millis(500);

/// The key codes a device must all have to count as a keyboard (`FULL_KEYBOARD_KEY_CODES`:
/// Escape, the digits, the top letter row and its neighbours).
pub const FULL_KEYBOARD_KEY_CODES: Range<u16> = 1..32;

/// `KEY_ESC..BTN_0`: the keyboard's keys.
const KEYBOARD_KEY_CODES: Range<u16> = 0x001..0x100;
/// `KEY_OK..BTN_TRIGGER_HAPPY1`: the extended keys (media, launchers, `F13`–`F24` live
/// below; these are the keys after the buttons).
const EXTENDED_KEY_CODES: Range<u16> = 0x160..0x2c0;

/// evdev codes of the modifiers, left and right (`keymap.rs`).
const LEFT_CTRL: u16 = 29;
const RIGHT_CTRL: u16 = 97;
const LEFT_SHIFT: u16 = 42;
const RIGHT_SHIFT: u16 = 54;
const LEFT_ALT: u16 = 56;
const RIGHT_ALT: u16 = 100;
const LEFT_META: u16 = 125;
const RIGHT_META: u16 = 126;

/// The retry delays of the logind watch after it lost the session (`RETRY_DELAYS`).
pub const LOGIND_RETRY_DELAYS: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(30),
];

/// The delay before the logind watch's next try after `failures` failed ones (the last delay
/// repeats).
#[must_use]
pub fn logind_retry_delay(failures: usize) -> Duration {
    LOGIND_RETRY_DELAYS[failures.min(LOGIND_RETRY_DELAYS.len() - 1)]
}

/// Whether an evdev key code is one the back end reports (`is_routable_key_code`): a key of
/// the keyboard, an extended key, or a mouse button.
#[must_use]
pub fn is_routable_key_code(code: u16) -> bool {
    KEYBOARD_KEY_CODES.contains(&code)
        || EXTENDED_KEY_CODES.contains(&code)
        || keys::evdev_mouse_button(code).is_some()
}

/// Whether a device with these key codes is a keyboard (`is_full_keyboard_key_set`): it has
/// every code of [`FULL_KEYBOARD_KEY_CODES`].
pub fn is_full_keyboard(supports: impl Fn(u16) -> bool) -> bool {
    FULL_KEYBOARD_KEY_CODES.into_iter().all(supports)
}

/// The seat of an input device by udev's database record (`/run/udev/data/c<major>:<minor>`):
/// its `ID_SEAT`, `seat0` when it has none (`read_seat_from_device`).
#[must_use]
pub fn udev_seat(record: &str) -> &str {
    record
        .lines()
        .find_map(|line| line.strip_prefix("E:ID_SEAT="))
        .filter(|seat| !seat.is_empty())
        .unwrap_or("seat0")
}

/// Whether a device belongs to `seat`: its udev record says so, or there is no record
/// (`SeatFilter::includes`: unknown devices are included).
#[must_use]
pub fn on_seat(record: Option<&str>, seat: &str) -> bool {
    seat.is_empty() || record.is_none_or(|record| udev_seat(record) == seat)
}

/// One `input_event` as a device reports it. Its `Debug` prints `RawEvent(…)`: it is a key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct RawEvent {
    /// `EV_*`.
    pub kind: u16,
    /// The key or `SYN_*` code.
    pub code: u16,
    /// 0 released, 1 pressed, 2 repeated.
    pub value: i32,
}

impl RawEvent {
    /// A key event of `code`: pressed (`value` 1), released (0) or repeated (2).
    #[must_use]
    pub const fn key(code: u16, value: i32) -> Self {
        Self {
            kind: EV_KEY,
            code,
            value,
        }
    }

    /// A `SYN_*` event.
    #[must_use]
    pub const fn syn(code: u16) -> Self {
        Self {
            kind: EV_SYN,
            code,
            value: 0,
        }
    }
}

impl fmt::Debug for RawEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RawEvent(…)")
    }
}

/// A device the reader opened, as the state machine knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(pub u64);

/// What the state machine keeps of one device. Its `Debug` prints no key.
#[derive(Clone, Default, PartialEq, Eq)]
struct DeviceState {
    /// The routable codes held on it.
    held: BTreeSet<u16>,
    /// Between a `SYN_DROPPED` and the next `SYN_REPORT`: events are skipped.
    dropped: bool,
}

/// The pure part of the direct-input back end (`Reader` without its I/O): the devices' held
/// keys, the session gate, and the [`ShortcutInput`]s an event stream makes. Its `Debug`
/// prints how many devices and held keys, never which.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct EvdevState {
    devices: BTreeMap<DeviceId, DeviceState>,
    /// The logind session is active: inputs are delivered.
    delivering: bool,
}

impl fmt::Debug for EvdevState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EvdevState")
            .field("devices", &self.devices.len())
            .field(
                "held",
                &self.devices.values().map(|d| d.held.len()).sum::<usize>(),
            )
            .field("delivering", &self.delivering)
            .finish()
    }
}

impl EvdevState {
    /// No device, not delivering until the session is known to be active.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether inputs are delivered (the session is active).
    #[must_use]
    pub const fn delivering(&self) -> bool {
        self.delivering
    }

    /// A device was opened.
    pub fn add_device(&mut self, device: DeviceId) {
        self.devices.entry(device).or_default();
    }

    /// A device was closed or removed: the releases of what it held and no other device
    /// holds (`close_device_by_fd`).
    pub fn remove_device(&mut self, device: DeviceId) -> Vec<ShortcutInput> {
        match self.devices.remove(&device) {
            Some(state) => self.release_codes(state.held),
            None => Vec::new(),
        }
    }

    /// The session became active or not (`apply_session_gate`): when it stops being active,
    /// the releases of everything held; nothing is delivered until it is active again.
    pub fn set_active(&mut self, active: bool) -> Vec<ShortcutInput> {
        let releases = if self.delivering && !active {
            self.release_all()
        } else {
            Vec::new()
        };
        self.delivering = active;
        releases
    }

    /// The releases of everything held, which is forgotten (`release_all`).
    pub fn release_all(&mut self) -> Vec<ShortcutInput> {
        let mut held = BTreeSet::new();
        for device in self.devices.values_mut() {
            held.append(&mut device.held);
        }
        self.release_codes(held)
    }

    /// What `events`, read from `device` in one go, make (`drain_device`). `key_state` reads
    /// the device's keys held now, for the resync after a `SYN_DROPPED` (`None`: it could not
    /// be read, everything the device held is released). While the session is not active the
    /// events are dropped.
    pub fn feed(
        &mut self,
        device: DeviceId,
        events: &[RawEvent],
        key_state: &mut dyn FnMut() -> Option<Vec<u16>>,
    ) -> Vec<ShortcutInput> {
        enum Decoded {
            Key(u16, i32),
            Resync,
        }
        let Some(state) = self.devices.get_mut(&device) else {
            return Vec::new();
        };
        let mut decoded = Vec::new();
        for event in events {
            match (event.kind, event.code) {
                (EV_SYN, SYN_DROPPED) => state.dropped = true,
                (EV_SYN, SYN_REPORT) if state.dropped => {
                    state.dropped = false;
                    decoded.push(Decoded::Resync);
                }
                _ if state.dropped => {}
                (EV_KEY, code) => decoded.push(Decoded::Key(code, event.value)),
                _ => {}
            }
        }
        if !self.delivering {
            return Vec::new();
        }
        let mut inputs = Vec::new();
        for item in decoded {
            match item {
                Decoded::Key(_, REPEAT) => {}
                Decoded::Key(code, value) => {
                    inputs.extend(self.translate(device, code, value == PRESS));
                }
                Decoded::Resync => inputs.extend(self.resync(device, key_state())),
            }
        }
        inputs
    }

    /// The device's held keys replaced by what it holds now (`resync_device`): the releases
    /// of what it no longer holds.
    fn resync(&mut self, device: DeviceId, down: Option<Vec<u16>>) -> Vec<ShortcutInput> {
        let Some(state) = self.devices.get_mut(&device) else {
            return Vec::new();
        };
        let released = match down {
            Some(down) => {
                let down: BTreeSet<u16> = down
                    .into_iter()
                    .filter(|code| is_routable_key_code(*code))
                    .collect();
                let released = state.held.difference(&down).copied().collect();
                state.held = down;
                released
            }
            None => std::mem::take(&mut state.held),
        };
        self.release_codes(released)
    }

    /// One press or release (`translate_event`).
    fn translate(&mut self, device: DeviceId, code: u16, pressed: bool) -> Option<ShortcutInput> {
        if !is_routable_key_code(code) {
            return None;
        }
        if let Some(state) = self.devices.get_mut(&device) {
            if pressed {
                state.held.insert(code);
            } else {
                state.held.remove(&code);
            }
        }
        self.input(code, pressed)
    }

    /// The releases of `codes` that no device still holds (`release_codes`), in code order.
    fn release_codes(&self, codes: BTreeSet<u16>) -> Vec<ShortcutInput> {
        codes
            .into_iter()
            .filter(|code| !self.is_held(*code))
            .filter_map(|code| self.input(code, false))
            .collect()
    }

    fn is_held(&self, code: u16) -> bool {
        self.devices
            .values()
            .any(|device| device.held.contains(&code))
    }

    fn modifiers(&self) -> Modifiers {
        Modifiers {
            ctrl: self.is_held(LEFT_CTRL) || self.is_held(RIGHT_CTRL),
            alt: self.is_held(LEFT_ALT) || self.is_held(RIGHT_ALT),
            shift: self.is_held(LEFT_SHIFT) || self.is_held(RIGHT_SHIFT),
            meta: self.is_held(LEFT_META) || self.is_held(RIGHT_META),
        }
    }

    /// The input of `code` with the modifiers held now (`native_event`, then the evdev case
    /// of `translateNativeHookEvent`): a mouse button by its browser number, a key by its DOM
    /// `code` and its evdev code as raw code; a key without a DOM `code` is none. evdev knows
    /// no layout: there is no layout key, the matcher goes by `code`.
    fn input(&self, code: u16, pressed: bool) -> Option<ShortcutInput> {
        let modifiers = self.modifiers();
        if let Some(button) = keys::evdev_mouse_button(code) {
            return Some(ShortcutInput {
                code: None,
                layout_key: None,
                raw_code: 0,
                mouse_button: Some(button),
                modifiers,
                unflagged_modifiers: Vec::new(),
                pressed,
            });
        }
        let dom = keys::evdev_to_dom(code)?;
        Some(ShortcutInput {
            code: Some(dom.to_owned()),
            layout_key: None,
            raw_code: u32::from(code),
            mouse_button: None,
            modifiers,
            unflagged_modifiers: Vec::new(),
            pressed,
        })
    }
}

/// Whether a keyboard of the seat can be read (`isKeyboardReadable`): what decides, with the
/// direct-input switch, that this back end is the one (spec §8.3, step 3). Always `false`
/// but on Linux.
#[must_use]
pub fn keyboard_readable() -> bool {
    #[cfg(target_os = "linux")]
    {
        linux::keyboard_readable_in(std::path::Path::new(linux::DEV_INPUT_DIR))
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// The direct-input back end of this OS, not started: Linux only.
#[must_use]
pub fn system() -> Option<Box<dyn ShortcutBackend>> {
    #[cfg(target_os = "linux")]
    {
        Some(Box::new(EvdevBackend::new()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
pub use linux::{
    DEV_INPUT_DIR, EvdevBackend, EvdevOptions, SessionGating, SessionWatch, keyboard_readable_in,
};

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::ffi::OsStr;
    use std::io;
    use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};
    use std::pin::pin;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Condvar, Mutex, PoisonError};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use ::evdev::KeyCode;
    use ::evdev::raw_stream::RawDevice;
    use flaxative_core::shell::{BackendKind, BackendStatus, KeyCombo, ShortcutAction};
    use futures_util::StreamExt;
    use futures_util::future::{Either, select};
    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
    use nix::sys::eventfd::{EfdFlags, EventFd};
    use nix::sys::inotify::{AddWatchFlags, InitFlags, Inotify};
    use zbus::Connection;
    use zbus::OwnedObjectPath;
    use zbus::Proxy;

    use super::{
        DeviceId, EvdevState, PERMISSION_RETRY_DELAY, RawEvent, is_full_keyboard,
        is_routable_key_code, logind_retry_delay, on_seat,
    };
    use crate::shortcuts::{BackendError, BackendOutput, ShortcutBackend, ShortcutSink};

    /// Where the input devices are.
    pub const DEV_INPUT_DIR: &str = "/dev/input";
    const EVENT_NODE_PREFIX: &str = "event";
    const UDEV_DATA_DIR: &str = "/run/udev/data";

    const LOGIND_DESTINATION: &str = "org.freedesktop.login1";
    const LOGIND_PATH: &str = "/org/freedesktop/login1";
    const MANAGER_INTERFACE: &str = "org.freedesktop.login1.Manager";
    const SESSION_INTERFACE: &str = "org.freedesktop.login1.Session";
    const USER_INTERFACE: &str = "org.freedesktop.login1.User";

    /// Which logind decides when input is delivered.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum SessionGating {
        /// The system bus's, for the session `XDG_SESSION_ID` (or this process's).
        SystemBus,
        /// The logind on the bus at `address` (tests), for `session_id` or this process's.
        Bus {
            address: String,
            session_id: Option<String>,
        },
        /// None: always delivered (tests of the reader).
        Off,
    }

    /// Where the back end reads and what gates it.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct EvdevOptions {
        /// The folder of the `event*` nodes: `/dev/input`.
        pub input_dir: PathBuf,
        /// The seat whose devices are read: `XDG_SEAT`, else `seat0`.
        pub seat: String,
        pub gating: SessionGating,
    }

    impl Default for EvdevOptions {
        fn default() -> Self {
            Self {
                input_dir: PathBuf::from(DEV_INPUT_DIR),
                seat: std::env::var("XDG_SEAT")
                    .ok()
                    .filter(|seat| !seat.is_empty())
                    .unwrap_or_else(|| "seat0".to_owned()),
                gating: SessionGating::SystemBus,
            }
        }
    }

    /// Whether a keyboard in `dir` can be read (`isKeyboardReadable`).
    #[must_use]
    pub fn keyboard_readable_in(dir: &Path) -> bool {
        let seat = EvdevOptions::default().seat;
        event_node_paths(dir, &seat)
            .iter()
            .any(|path| open_read_only(path).is_ok_and(|device| device_is_full_keyboard(&device)))
    }

    /// The `event*` nodes of `dir` on `seat`.
    fn event_node_paths(dir: &Path, seat: &str) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with(EVENT_NODE_PREFIX))
            })
            .map(|entry| entry.path())
            .filter(|path| path_on_seat(path, seat))
            .collect();
        paths.sort();
        paths
    }

    /// Whether the node at `path` is on `seat`, by udev's record of its device number.
    fn path_on_seat(path: &Path, seat: &str) -> bool {
        let Ok(metadata) = std::fs::metadata(path) else {
            return true;
        };
        let rdev = metadata.rdev();
        let record = std::fs::read_to_string(Path::new(UDEV_DATA_DIR).join(format!(
            "c{}:{}",
            nix::sys::stat::major(rdev),
            nix::sys::stat::minor(rdev)
        )))
        .ok();
        on_seat(record.as_deref(), seat)
    }

    fn open_read_only(path: &Path) -> io::Result<RawDevice> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(
                nix::fcntl::OFlag::O_NONBLOCK.bits() | nix::fcntl::OFlag::O_CLOEXEC.bits(),
            )
            .open(path)?;
        RawDevice::from_fd(OwnedFd::from(file))
    }

    fn device_has_routable_input(device: &RawDevice) -> bool {
        device
            .supported_keys()
            .is_some_and(|keys| keys.iter().any(|key| is_routable_key_code(key.code())))
    }

    fn device_is_full_keyboard(device: &RawDevice) -> bool {
        device
            .supported_keys()
            .is_some_and(|keys| is_full_keyboard(|code| keys.contains(KeyCode::new(code))))
    }

    /// What the reader, the logind watch and the back end share.
    struct Shared {
        /// Stop asked.
        stop: AtomicBool,
        /// The logind session is active.
        active: AtomicBool,
        /// `Status(Stopped)` was sent.
        stopped_sent: AtomicBool,
        /// Wakes the reader (a stop, a session change).
        wake: EventFd,
        sink: ShortcutSink,
    }

    impl Shared {
        fn wake(&self) {
            // A full counter already wakes the reader.
            let _ = self.wake.write(1);
        }

        fn set_active(&self, active: bool) {
            if self.active.swap(active, Ordering::AcqRel) != active {
                self.wake();
            }
        }

        fn send_stopped(&self) {
            if !self.stopped_sent.swap(true, Ordering::AcqRel) {
                self.sink
                    .send(BackendOutput::Status(BackendStatus::Stopped));
            }
        }
    }

    struct Opened {
        device: RawDevice,
        path: PathBuf,
        id: DeviceId,
    }

    /// What opening the devices found.
    #[derive(Default)]
    struct OpenReport {
        full_keyboard: bool,
        denied: bool,
    }

    /// The reader thread's state (`Reader`).
    struct Reader {
        dir: PathBuf,
        seat: String,
        devices: HashMap<RawFd, Opened>,
        state: EvdevState,
        retries: Vec<(PathBuf, Instant)>,
        next_id: u64,
        shared: Arc<Shared>,
    }

    impl Reader {
        fn new(options: &EvdevOptions, shared: Arc<Shared>) -> Self {
            Self {
                dir: options.input_dir.clone(),
                seat: options.seat.clone(),
                devices: HashMap::new(),
                state: EvdevState::new(),
                retries: Vec::new(),
                next_id: 0,
                shared,
            }
        }

        fn send(&self, inputs: Vec<flaxative_core::shell::ShortcutInput>) {
            for input in inputs {
                self.shared.sink.send(BackendOutput::Input(input));
            }
        }

        fn open_all(&mut self) -> OpenReport {
            let mut report = OpenReport::default();
            for path in event_node_paths(&self.dir, &self.seat) {
                match self.open_device(&path) {
                    Ok(true) => report.full_keyboard = true,
                    Ok(false) => {}
                    Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                        report.denied = true;
                    }
                    Err(_) => {}
                }
            }
            report
        }

        /// Opens `path` if it is new and has a routable input; `Ok(true)` when it is a
        /// keyboard.
        fn open_device(&mut self, path: &Path) -> io::Result<bool> {
            if self.devices.values().any(|opened| opened.path == path) {
                return Ok(false);
            }
            let device = open_read_only(path)?;
            if !device_has_routable_input(&device) {
                return Ok(false);
            }
            let keyboard = device_is_full_keyboard(&device);
            let id = DeviceId(self.next_id);
            self.next_id += 1;
            self.state.add_device(id);
            self.devices.insert(
                device.as_raw_fd(),
                Opened {
                    device,
                    path: path.to_path_buf(),
                    id,
                },
            );
            self.retries.retain(|(retry, _)| retry != path);
            Ok(keyboard)
        }

        fn open_hotplugged(&mut self, path: &Path) {
            if let Err(error) = self.open_device(path)
                && error.kind() == io::ErrorKind::PermissionDenied
                && !self.retries.iter().any(|(retry, _)| retry == path)
            {
                self.retries
                    .push((path.to_path_buf(), Instant::now() + PERMISSION_RETRY_DELAY));
            }
        }

        fn run_due_retries(&mut self) {
            let now = Instant::now();
            let (due, pending): (Vec<_>, Vec<_>) =
                self.retries.drain(..).partition(|(_, due)| *due <= now);
            self.retries = pending;
            for (path, _) in due {
                // A second refusal is final until the node changes again (inotify).
                let _ = self.open_device(&path);
            }
        }

        fn next_timeout(&self) -> PollTimeout {
            let now = Instant::now();
            self.retries
                .iter()
                .map(|(_, due)| due.saturating_duration_since(now))
                .min()
                .map_or(PollTimeout::NONE, |wait| {
                    // Rounded up, so a retry is never woken for a little early.
                    let millis = wait.as_millis().saturating_add(1);
                    PollTimeout::try_from(millis).unwrap_or(PollTimeout::MAX)
                })
        }

        fn close(&mut self, fd: RawFd) {
            if let Some(opened) = self.devices.remove(&fd) {
                let releases = self.state.remove_device(opened.id);
                drop(opened);
                self.send(releases);
            }
        }

        fn apply_gate(&mut self) {
            let active = self.shared.active.load(Ordering::Acquire);
            if active != self.state.delivering() {
                let releases = self.state.set_active(active);
                self.send(releases);
            }
        }

        fn drain_inotify(&mut self, inotify: &Inotify) {
            let mut paths: Vec<PathBuf> = Vec::new();
            while let Ok(events) = inotify.read_events() {
                if events.is_empty() {
                    break;
                }
                for event in events {
                    let Some(name) = event.name.as_deref().and_then(OsStr::to_str) else {
                        continue;
                    };
                    if !name.starts_with(EVENT_NODE_PREFIX) {
                        continue;
                    }
                    let path = self.dir.join(name);
                    if path_on_seat(&path, &self.seat) && !paths.contains(&path) {
                        paths.push(path);
                    }
                }
            }
            for path in paths {
                self.open_hotplugged(&path);
            }
        }

        fn drain_device(&mut self, fd: RawFd) {
            let Some(opened) = self.devices.get_mut(&fd) else {
                return;
            };
            let mut events = Vec::new();
            let mut dead = false;
            loop {
                match opened.device.fetch_events() {
                    Ok(batch) => {
                        let before = events.len();
                        events.extend(batch.map(|event| RawEvent {
                            kind: event.event_type().0,
                            code: event.code(),
                            value: event.value(),
                        }));
                        if events.len() == before {
                            break;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => {
                        dead = true;
                        break;
                    }
                }
            }
            let id = opened.id;
            let device = &opened.device;
            let inputs = self.state.feed(id, &events, &mut || {
                device
                    .get_key_state()
                    .ok()
                    .map(|state| state.iter().map(|key| key.code()).collect())
            });
            self.send(inputs);
            if dead {
                self.close(fd);
            }
        }

        /// The loop (`run`); returns when stopped or when polling fails.
        fn run(&mut self, inotify: Option<&Inotify>) {
            let interesting = PollFlags::POLLIN;
            let broken = PollFlags::POLLERR | PollFlags::POLLHUP | PollFlags::POLLNVAL;
            loop {
                if self.shared.stop.load(Ordering::Acquire) {
                    return;
                }
                self.apply_gate();
                let fds: Vec<RawFd> = self.devices.keys().copied().collect();
                let timeout = self.next_timeout();
                let (wake_ready, inotify_ready, device_flags) = {
                    let mut polled = vec![PollFd::new(self.shared.wake.as_fd(), interesting)];
                    if let Some(inotify) = inotify {
                        polled.push(PollFd::new(inotify.as_fd(), interesting));
                    }
                    for fd in &fds {
                        if let Some(opened) = self.devices.get(fd) {
                            polled.push(PollFd::new(opened.device.as_fd(), interesting));
                        }
                    }
                    match poll(&mut polled, timeout) {
                        Ok(_) => {}
                        Err(nix::errno::Errno::EINTR) => continue,
                        Err(_) => return,
                    }
                    let flags: Vec<PollFlags> = polled
                        .iter()
                        .map(|fd| fd.revents().unwrap_or(PollFlags::empty()))
                        .collect();
                    let skip = 1 + usize::from(inotify.is_some());
                    (
                        !flags[0].is_empty(),
                        inotify.is_some() && !flags[1].is_empty(),
                        flags[skip..].to_vec(),
                    )
                };
                if wake_ready {
                    // The counter is reset; the stop and the gate are read below.
                    let _ = self.shared.wake.read();
                    if self.shared.stop.load(Ordering::Acquire) {
                        return;
                    }
                }
                self.apply_gate();
                if inotify_ready && let Some(inotify) = inotify {
                    self.drain_inotify(inotify);
                }
                self.run_due_retries();
                for (fd, flags) in fds.into_iter().zip(device_flags) {
                    if flags.contains(PollFlags::POLLIN) {
                        self.drain_device(fd);
                    } else if flags.intersects(broken) {
                        self.close(fd);
                    }
                }
            }
        }
    }

    /// A running back end.
    struct Running {
        shared: Arc<Shared>,
        reader: Option<JoinHandle<()>>,
        watch: Option<SessionWatch>,
    }

    /// The direct-input back end ([`super`]).
    #[derive(Debug, Default)]
    pub struct EvdevBackend {
        options: EvdevOptions,
        running: Option<Running>,
    }

    impl std::fmt::Debug for Running {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Running")
        }
    }

    impl EvdevBackend {
        /// The seat's devices in `/dev/input`, gated on the system's logind.
        #[must_use]
        pub fn new() -> Self {
            Self::default()
        }

        /// A back end with other options (tests).
        #[must_use]
        pub fn with_options(options: EvdevOptions) -> Self {
            Self {
                options,
                running: None,
            }
        }
    }

    impl ShortcutBackend for EvdevBackend {
        fn kind(&self) -> BackendKind {
            BackendKind::Evdev
        }

        fn start(&mut self, sink: ShortcutSink) -> Result<(), BackendError> {
            if let Some(running) = &self.running {
                if running
                    .reader
                    .as_ref()
                    .is_some_and(|reader| !reader.is_finished())
                {
                    return Ok(());
                }
                // Lost (reported `Stopped` already): cleaned up, then started again.
                self.stop();
            }
            let wake =
                EventFd::from_value_and_flags(0, EfdFlags::EFD_CLOEXEC | EfdFlags::EFD_NONBLOCK)
                    .map_err(|_| BackendError::StartFailed)?;
            let shared = Arc::new(Shared {
                stop: AtomicBool::new(false),
                active: AtomicBool::new(self.options.gating == SessionGating::Off),
                stopped_sent: AtomicBool::new(false),
                wake,
                sink: sink.clone(),
            });
            let mut reader = Reader::new(&self.options, Arc::clone(&shared));
            let report = reader.open_all();
            if !report.full_keyboard {
                // No keyboard to read: `start-failed` in the original; refused access is
                // what the user can act on, so it is told apart.
                return Err(if report.denied {
                    BackendError::Permission
                } else {
                    BackendError::StartFailed
                });
            }
            let inotify = Inotify::init(InitFlags::IN_CLOEXEC | InitFlags::IN_NONBLOCK)
                .ok()
                .filter(|inotify| {
                    inotify
                        .add_watch(
                            &self.options.input_dir,
                            AddWatchFlags::IN_CREATE | AddWatchFlags::IN_ATTRIB,
                        )
                        .is_ok()
                });
            let watch = if self.options.gating == SessionGating::Off {
                None
            } else {
                let gate = Arc::clone(&shared);
                Some(
                    SessionWatch::spawn(self.options.gating.clone(), move |active| {
                        gate.set_active(active);
                    })
                    .map_err(|_| BackendError::StartFailed)?,
                )
            };
            let thread_shared = Arc::clone(&shared);
            let spawned = thread::Builder::new()
                .name("flaxative-evdev".to_owned())
                .spawn(move || {
                    reader.run(inotify.as_ref());
                    // Stopped or lost: nothing stays held.
                    let releases = reader.state.release_all();
                    reader.send(releases);
                    if !thread_shared.stop.load(Ordering::Acquire) {
                        thread_shared.send_stopped();
                    }
                });
            let reader = match spawned {
                Ok(handle) => handle,
                Err(_) => {
                    drop(watch);
                    return Err(BackendError::StartFailed);
                }
            };
            sink.send(BackendOutput::Status(BackendStatus::Started(
                BackendKind::Evdev,
            )));
            self.running = Some(Running {
                shared,
                reader: Some(reader),
                watch,
            });
            Ok(())
        }

        fn set_bindings(&mut self, _bindings: &[(ShortcutAction, KeyCombo)]) {
            // Raw inputs: core's matcher knows the bindings.
        }

        fn capture(&mut self, _on: bool) {
            // Every input is reported anyway; core hands the recorder its one.
        }

        fn stop(&mut self) {
            let Some(mut running) = self.running.take() else {
                return;
            };
            running.shared.stop.store(true, Ordering::Release);
            running.shared.wake();
            drop(running.watch.take());
            if let Some(reader) = running.reader.take() {
                // A panicked reader has nothing left to release.
                let _ = reader.join();
            }
            running.shared.send_stopped();
        }
    }

    impl Drop for EvdevBackend {
        fn drop(&mut self) {
            self.stop();
        }
    }

    /// The stop of a [`SessionWatch`]: a flag for the waits between tries and a notification
    /// for the watch running on its executor.
    #[derive(Default)]
    struct WatchStop {
        stopped: Mutex<bool>,
        changed: Condvar,
        notify: tokio::sync::Notify,
    }

    impl WatchStop {
        fn stop(&self) {
            *self.stopped.lock().unwrap_or_else(PoisonError::into_inner) = true;
            self.changed.notify_all();
            self.notify.notify_one();
        }

        fn is_stopped(&self) -> bool {
            *self.stopped.lock().unwrap_or_else(PoisonError::into_inner)
        }

        /// Waits `delay` or until stopped; `true` when stopped.
        fn wait(&self, delay: Duration) -> bool {
            let deadline = Instant::now() + delay;
            let mut stopped = self.stopped.lock().unwrap_or_else(PoisonError::into_inner);
            while !*stopped {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                stopped = self
                    .changed
                    .wait_timeout(stopped, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            *stopped
        }
    }

    /// Watches the logind session's `Active` property on a thread and reports each value
    /// (`SessionWatch`, `supervise`): when logind or the session cannot be found the first
    /// time, gating is off (`true` is reported once); a watch lost later is retried with
    /// [`super::LOGIND_RETRY_DELAYS`], the last value standing meanwhile. Stops when dropped.
    pub struct SessionWatch {
        stop: Arc<WatchStop>,
        thread: Option<JoinHandle<()>>,
    }

    impl std::fmt::Debug for SessionWatch {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("SessionWatch")
        }
    }

    impl SessionWatch {
        /// Starts watching; `on_change` is called from the watch's thread. With
        /// [`SessionGating::Off`] it reports `true` at once and runs nothing.
        ///
        /// # Errors
        ///
        /// The thread could not be started.
        pub fn spawn(
            gating: SessionGating,
            on_change: impl Fn(bool) + Send + 'static,
        ) -> io::Result<Self> {
            let stop = Arc::new(WatchStop::default());
            let (address, session_id) = match gating {
                SessionGating::Off => {
                    on_change(true);
                    return Ok(Self { stop, thread: None });
                }
                SessionGating::SystemBus => (
                    None,
                    std::env::var("XDG_SESSION_ID")
                        .ok()
                        .filter(|id| !id.is_empty()),
                ),
                SessionGating::Bus {
                    address,
                    session_id,
                } => (Some(address), session_id),
            };
            let thread_stop = Arc::clone(&stop);
            let thread = thread::Builder::new()
                .name("flaxative-evdev-logind".to_owned())
                .spawn(move || {
                    supervise(
                        address.as_deref(),
                        session_id.as_deref(),
                        &thread_stop,
                        &on_change,
                    );
                })?;
            Ok(Self {
                stop,
                thread: Some(thread),
            })
        }
    }

    impl Drop for SessionWatch {
        fn drop(&mut self) {
            self.stop.stop();
            if let Some(thread) = self.thread.take() {
                // A panicked watch has nothing to clean up.
                let _ = thread.join();
            }
        }
    }

    /// How one watch of the session ended (`WatchEnd`).
    enum WatchEnd {
        /// logind is not on the bus (or the bus is not there).
        Unreachable(zbus::Error),
        /// logind is there but this process has no session.
        NoSession(zbus::Error),
        /// The watch ran and was lost.
        Lost(Option<zbus::Error>),
    }

    fn supervise(
        address: Option<&str>,
        session_id: Option<&str>,
        stop: &WatchStop,
        on_change: &(dyn Fn(bool) + Send),
    ) {
        let mut ever_subscribed = false;
        let mut failures = 0usize;
        loop {
            if stop.is_stopped() {
                return;
            }
            let mut subscribed = false;
            let end = zbus::block_on(async {
                let watch = pin!(watch_session(
                    address,
                    session_id,
                    on_change,
                    &mut subscribed
                ));
                let stopped = pin!(stop.notify.notified());
                match select(watch, stopped).await {
                    Either::Left((end, _)) => Some(end),
                    Either::Right(_) => None,
                }
            });
            let Some(end) = end else {
                return;
            };
            if subscribed {
                ever_subscribed = true;
                failures = 0;
            }
            match &end {
                WatchEnd::Unreachable(error) if !ever_subscribed => {
                    tracing::info!(%error, "direct input: logind unreachable, session gating off");
                    on_change(true);
                    return;
                }
                WatchEnd::NoSession(error) if !ever_subscribed => {
                    tracing::info!(%error, "direct input: no logind session, session gating off");
                    on_change(true);
                    return;
                }
                WatchEnd::Unreachable(error)
                | WatchEnd::NoSession(error)
                | WatchEnd::Lost(Some(error))
                    if failures == 0 =>
                {
                    tracing::warn!(%error, "direct input: logind session watch lost, retrying");
                }
                _ => {}
            }
            if stop.wait(logind_retry_delay(failures)) {
                return;
            }
            failures = failures.saturating_add(1);
        }
    }

    fn is_unreachable_error(error: &zbus::Error) -> bool {
        match error {
            zbus::Error::MethodError(name, _, _) => matches!(
                name.as_str(),
                "org.freedesktop.DBus.Error.ServiceUnknown"
                    | "org.freedesktop.DBus.Error.NameHasNoOwner"
                    | "org.freedesktop.DBus.Error.AccessDenied"
                    | "org.freedesktop.DBus.Error.Disconnected"
            ),
            zbus::Error::InputOutput(_) | zbus::Error::Address(_) | zbus::Error::Handshake(_) => {
                true
            }
            _ => false,
        }
    }

    fn classify(error: zbus::Error) -> WatchEnd {
        if is_unreachable_error(&error) {
            WatchEnd::Unreachable(error)
        } else {
            WatchEnd::NoSession(error)
        }
    }

    async fn connect(address: Option<&str>) -> zbus::Result<Connection> {
        match address {
            Some(address) => zbus::connection::Builder::address(address).build().await,
            None => Connection::system().await,
        }
    }

    /// The user's graphical session (`display_session`).
    async fn display_session(
        connection: &Connection,
        manager: &Proxy<'_>,
    ) -> zbus::Result<OwnedObjectPath> {
        let user_path: OwnedObjectPath =
            manager.call("GetUserByPID", &(std::process::id(),)).await?;
        let user = Proxy::new(connection, LOGIND_DESTINATION, user_path, USER_INTERFACE).await?;
        let (id, path): (String, OwnedObjectPath) = user.get_property("Display").await?;
        if id.is_empty() || path.as_str() == "/" {
            return Err(zbus::Error::Failure(
                "user has no display session".to_owned(),
            ));
        }
        Ok(path)
    }

    /// The session's object (`resolve_session`): by id, by this process, or the user's
    /// graphical session.
    async fn resolve_session(
        connection: &Connection,
        manager: &Proxy<'_>,
        session_id: Option<&str>,
    ) -> Result<OwnedObjectPath, WatchEnd> {
        if let Some(id) = session_id {
            match manager
                .call::<_, _, OwnedObjectPath>("GetSession", &(id,))
                .await
            {
                Ok(path) => return Ok(path),
                Err(error) if is_unreachable_error(&error) => {
                    return Err(WatchEnd::Unreachable(error));
                }
                Err(_) => {}
            }
        }
        match manager
            .call::<_, _, OwnedObjectPath>("GetSessionByPID", &(std::process::id(),))
            .await
        {
            Ok(path) => return Ok(path),
            Err(error) if is_unreachable_error(&error) => {
                return Err(WatchEnd::Unreachable(error));
            }
            Err(_) => {}
        }
        display_session(connection, manager).await.map_err(classify)
    }

    /// Watches until the watch is lost (`watch_session`).
    async fn watch_session(
        address: Option<&str>,
        session_id: Option<&str>,
        on_change: &(dyn Fn(bool) + Send),
        subscribed: &mut bool,
    ) -> WatchEnd {
        let connection = match connect(address).await {
            Ok(connection) => connection,
            Err(error) => return WatchEnd::Unreachable(error),
        };
        let manager = match Proxy::new(
            &connection,
            LOGIND_DESTINATION,
            LOGIND_PATH,
            MANAGER_INTERFACE,
        )
        .await
        {
            Ok(manager) => manager,
            Err(error) => return classify(error),
        };
        let session_path = match resolve_session(&connection, &manager, session_id).await {
            Ok(path) => path,
            Err(end) => return end,
        };
        let session = match Proxy::new(
            &connection,
            LOGIND_DESTINATION,
            session_path,
            SESSION_INTERFACE,
        )
        .await
        {
            Ok(session) => session,
            Err(error) => return classify(error),
        };
        let mut owner_changes = match session.receive_owner_changed().await {
            Ok(stream) => stream,
            Err(error) => return classify(error),
        };
        let mut changes = session.receive_property_changed::<bool>("Active").await;
        match session.get_property::<bool>("Active").await {
            Ok(active) => on_change(active),
            Err(error) => return classify(error),
        }
        *subscribed = true;
        loop {
            let change = {
                let next_change = pin!(changes.next());
                let next_owner = pin!(owner_changes.next());
                match select(next_change, next_owner).await {
                    Either::Left((change, _)) => change,
                    // logind left or restarted: watch again.
                    Either::Right(_) => None,
                }
            };
            let Some(change) = change else {
                return WatchEnd::Lost(None);
            };
            match change.get().await {
                Ok(active) => on_change(active),
                Err(error) => return WatchEnd::Lost(Some(error)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delays_end_on_the_last() {
        assert_eq!(logind_retry_delay(0), Duration::from_secs(1));
        assert_eq!(logind_retry_delay(4), Duration::from_secs(30));
        assert_eq!(logind_retry_delay(400), Duration::from_secs(30));
    }

    #[test]
    fn routable_codes() {
        assert!(is_routable_key_code(1)); // Escape
        assert!(is_routable_key_code(0xb7)); // F13
        assert!(is_routable_key_code(keys::BTN_SIDE));
        assert!(is_routable_key_code(0x160)); // KEY_OK
        assert!(!is_routable_key_code(0)); // KEY_RESERVED
        assert!(!is_routable_key_code(0x100)); // BTN_0
        assert!(!is_routable_key_code(0x130)); // BTN_SOUTH (a gamepad)
        assert!(!is_routable_key_code(0x2c0)); // BTN_TRIGGER_HAPPY1
    }

    #[test]
    fn seats_from_udev_records() {
        assert_eq!(udev_seat("E:ID_INPUT=1\nE:ID_SEAT=seat1\n"), "seat1");
        assert_eq!(udev_seat("E:ID_INPUT=1\n"), "seat0");
        assert!(on_seat(None, "seat1"));
        assert!(on_seat(Some("E:ID_INPUT=1\n"), "seat0"));
        assert!(!on_seat(Some("E:ID_INPUT=1\n"), "seat1"));
        assert!(on_seat(Some("E:ID_SEAT=seat1\n"), "seat1"));
    }

    #[test]
    fn debug_prints_no_key() {
        assert_eq!(format!("{:?}", RawEvent::key(30, 1)), "RawEvent(…)");
        let mut state = EvdevState::new();
        state.add_device(DeviceId(0));
        let _ = state.set_active(true);
        let _ = state.feed(DeviceId(0), &[RawEvent::key(30, 1)], &mut || None);
        let printed = format!("{state:?}");
        assert!(!printed.contains("30"), "{printed}");
        assert!(printed.contains("held: 1"), "{printed}");
    }
}

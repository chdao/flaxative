//! Global shortcuts on Windows (Desktop shell spec §8.3, Task 26): low-level keyboard and
//! mouse hooks.
//!
//! Ported from the original (AGPL-3.0-or-later, like this client), fork commit ba98441b4:
//! `fluxer_desktop/native/windows-input-hook/src/{lib.rs,modifiers.rs,windows_mouse.rs}`
//! without napi, and the Windows arm of `keyCodeIdentity` and `translateNativeHookEvent` in
//! `fluxer_desktop/src/main/GlobalShortcutsNative.ts`.
//!
//! How it runs (Windows only, [`WindowsHookBackend`]):
//! - **The hook thread** installs `WH_KEYBOARD_LL` and `WH_MOUSE_LL` and runs their message
//!   loop. The two procedures copy the event (with the modifiers `GetKeyState` reports) into
//!   a bounded lock-free [`EventQueue`], wake the dispatch thread and call `CallNextHookEx`:
//!   they never block, allocate, log or swallow input. The thread also owns a hidden window
//!   registered for session notifications: a lock (`WTS_SESSION_LOCK`) and a suspend
//!   (`PBT_APMSUSPEND`) are queued the same way.
//! - **The dispatch thread** takes the queue, translates each event into a `ShortcutInput`
//!   ([`translate`]; the layout's key through `MapVirtualKeyExW` with the foreground
//!   window's layout, as the original), keeps the held set ([`HeldSet`]) and sends to the
//!   sink. Every second it runs the [`Watchdog`]: the pointer moved and no hook event came
//!   for 5 s means Windows dropped the hooks (it does so when a procedure is slow); it
//!   releases what was held and asks the hook thread to reinstall them. A full queue drops
//!   events and the next drain releases everything held, so a lost release never leaves
//!   push-to-talk open.
//! - One hook per process: a second back end's start fails. `stop()` ends the message loop,
//!   unhooks, joins both threads, releases what is held and reports `Stopped` once.
//!
//! The original turned `VK_PACKET` (characters sent by `SendInput` with `KEYEVENTF_UNICODE`:
//! on-screen keyboards, some macro tools) into keys; this port ignores them (plan, Task 26).
//!
//! Everything that can be decided without Win32 (the classification of hook messages, the
//! translation, the queue, the held set, the watchdog's decision, the session messages) is
//! here for every OS and tested on Linux. Nothing here logs a key: `RawKey`, `RawEvent` and
//! `HeldSet` print `…`.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use flaxative_core::shell::{Modifiers, SessionEvent, ShortcutInput};

use super::keys::{self, WindowsMouse};
use super::{BackendOutput, ShortcutBackend};

#[cfg(windows)]
pub use win32::WindowsHookBackend;

/// `WM_KEYDOWN`.
pub const WM_KEYDOWN: u32 = 0x0100;
/// `WM_KEYUP`.
pub const WM_KEYUP: u32 = 0x0101;
/// `WM_SYSKEYDOWN` (a key with Alt held, or F10).
pub const WM_SYSKEYDOWN: u32 = 0x0104;
/// `WM_SYSKEYUP`.
pub const WM_SYSKEYUP: u32 = 0x0105;
/// `KBDLLHOOKSTRUCT.flags`: the key is an extended one (`0xE0` prefix).
pub const LLKHF_EXTENDED: u32 = 0x01;
/// `VK_PACKET`: a character sent by `SendInput` with `KEYEVENTF_UNICODE`, not a key.
pub const VK_PACKET: u32 = 0xE7;
/// `WM_POWERBROADCAST`.
pub const WM_POWERBROADCAST: u32 = 0x0218;
/// `PBT_APMSUSPEND`: the system is suspending.
pub const PBT_APMSUSPEND: usize = 4;
/// `WM_WTSSESSION_CHANGE`.
pub const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
/// `WTS_SESSION_LOCK`.
pub const WTS_SESSION_LOCK: usize = 7;
/// `WTS_SESSION_UNLOCK`.
pub const WTS_SESSION_UNLOCK: usize = 8;
/// The watchdog's tick (`WATCHDOG_INTERVAL_MS`).
pub const WATCHDOG_INTERVAL_MS: u64 = 1000;
/// No hook event for this long while the pointer moved: Windows dropped the hooks
/// (`WATCHDOG_TIMEOUT_MS`).
pub const WATCHDOG_TIMEOUT_MS: u64 = 5000;
/// How many events the hook procedures can queue before the dispatch thread takes them.
pub const QUEUE_CAPACITY: usize = 256;

// ---------------------------------------------------------------------------------------
// What the hooks see
// ---------------------------------------------------------------------------------------

/// A key event as the keyboard hook copies it. Its `Debug` prints `RawKey(…)`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RawKey {
    /// The virtual key (`vkCode`).
    pub vk: u16,
    /// The scan code (`scanCode`), without the `0xE0` prefix.
    pub scan: u16,
    /// `LLKHF_EXTENDED`.
    pub extended: bool,
    pub pressed: bool,
    /// The modifiers held, the key itself included when it is one and goes down.
    pub modifiers: Modifiers,
}

impl fmt::Debug for RawKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RawKey(…)")
    }
}

/// What the hook thread queues for the dispatch thread. Its `Debug` prints no key or button.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RawEvent {
    /// A key went down or up.
    Key(RawKey),
    /// A mouse button (the browser's numbering) went down or up.
    Mouse {
        button: u8,
        pressed: bool,
        modifiers: Modifiers,
    },
    /// The session was locked or unlocked, or the system is suspending.
    Session(SessionEvent),
    /// The hook thread's message loop failed: the hooks are gone.
    Lost,
}

impl fmt::Debug for RawEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(_) => f.write_str("Key(…)"),
            Self::Mouse { .. } => f.write_str("Mouse(…)"),
            Self::Session(event) => f.debug_tuple("Session").field(event).finish(),
            Self::Lost => f.write_str("Lost"),
        }
    }
}

const TAG_KEY: u64 = 1;
const TAG_MOUSE: u64 = 2;
const TAG_SESSION: u64 = 3;
const TAG_LOST: u64 = 4;

const FLAG_PRESSED: u64 = 1;
const FLAG_EXTENDED: u64 = 1 << 1;
const FLAG_CTRL: u64 = 1 << 2;
const FLAG_ALT: u64 = 1 << 3;
const FLAG_SHIFT: u64 = 1 << 4;
const FLAG_META: u64 = 1 << 5;

const fn flag(on: bool, bit: u64) -> u64 {
    if on { bit } else { 0 }
}

const fn modifier_flags(modifiers: Modifiers) -> u64 {
    flag(modifiers.ctrl, FLAG_CTRL)
        | flag(modifiers.alt, FLAG_ALT)
        | flag(modifiers.shift, FLAG_SHIFT)
        | flag(modifiers.meta, FLAG_META)
}

const fn flags_modifiers(flags: u64) -> Modifiers {
    Modifiers {
        ctrl: flags & FLAG_CTRL != 0,
        alt: flags & FLAG_ALT != 0,
        shift: flags & FLAG_SHIFT != 0,
        meta: flags & FLAG_META != 0,
    }
}

/// The 16 bits of `word` at `shift`.
fn word16(word: u64, shift: u32) -> u16 {
    u16::try_from((word >> shift) & 0xFFFF).unwrap_or(0)
}

impl RawEvent {
    /// The event as one queue slot: tag (bits 56–63), flags (48–55), virtual key (32–47),
    /// scan code (16–31), button or session event (0–15). 0 is no event.
    #[must_use]
    pub fn encode(self) -> u64 {
        let (tag, flags, vk, scan, low) = match self {
            Self::Key(key) => (
                TAG_KEY,
                modifier_flags(key.modifiers)
                    | flag(key.pressed, FLAG_PRESSED)
                    | flag(key.extended, FLAG_EXTENDED),
                key.vk,
                key.scan,
                0,
            ),
            Self::Mouse {
                button,
                pressed,
                modifiers,
            } => (
                TAG_MOUSE,
                modifier_flags(modifiers) | flag(pressed, FLAG_PRESSED),
                0,
                0,
                u16::from(button),
            ),
            Self::Session(event) => (
                TAG_SESSION,
                0,
                0,
                0,
                match event {
                    SessionEvent::Locked => 0,
                    SessionEvent::Unlocked => 1,
                    SessionEvent::Suspending => 2,
                },
            ),
            Self::Lost => (TAG_LOST, 0, 0, 0, 0),
        };
        (tag << 56)
            | (flags << 48)
            | (u64::from(vk) << 32)
            | (u64::from(scan) << 16)
            | u64::from(low)
    }

    /// The event of a queue slot; `None` for a slot no event was written to.
    #[must_use]
    pub fn decode(word: u64) -> Option<Self> {
        let flags = (word >> 48) & 0xFF;
        let low = word16(word, 0);
        match word >> 56 {
            TAG_KEY => Some(Self::Key(RawKey {
                vk: word16(word, 32),
                scan: word16(word, 16),
                extended: flags & FLAG_EXTENDED != 0,
                pressed: flags & FLAG_PRESSED != 0,
                modifiers: flags_modifiers(flags),
            })),
            TAG_MOUSE => Some(Self::Mouse {
                button: u8::try_from(low).ok()?,
                pressed: flags & FLAG_PRESSED != 0,
                modifiers: flags_modifiers(flags),
            }),
            TAG_SESSION => Some(Self::Session(match low {
                0 => SessionEvent::Locked,
                1 => SessionEvent::Unlocked,
                2 => SessionEvent::Suspending,
                _ => return None,
            })),
            TAG_LOST => Some(Self::Lost),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------
// The queue
// ---------------------------------------------------------------------------------------

/// The bounded lock-free queue from the hook procedures (one producer: the hook thread) to
/// the dispatch thread (one consumer). Pushing never blocks or allocates; a full queue drops
/// the event and remembers that it did. Its `Debug` prints no event.
pub struct EventQueue {
    slots: [AtomicU64; QUEUE_CAPACITY],
    /// The next slot to read (the consumer's).
    head: AtomicUsize,
    /// The next slot to write (the producer's).
    tail: AtomicUsize,
    overflowed: AtomicBool,
}

impl EventQueue {
    /// An empty queue; `const`, so it can be the hook procedures' `static`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: [const { AtomicU64::new(0) }; QUEUE_CAPACITY],
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            overflowed: AtomicBool::new(false),
        }
    }

    /// Queues `event` (the producer's side only). `false`: the queue was full, the event
    /// is dropped and the next [`drain`](Self::drain) reports it.
    pub fn push(&self, event: RawEvent) -> bool {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) >= QUEUE_CAPACITY {
            self.overflowed.store(true, Ordering::Release);
            return false;
        }
        self.slots[tail % QUEUE_CAPACITY].store(event.encode(), Ordering::Relaxed);
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        true
    }

    /// Moves every queued event to `out`, in order (the consumer's side only). `true`:
    /// events were dropped since the last drain.
    pub fn drain(&self, out: &mut Vec<RawEvent>) -> bool {
        let mut head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        while head != tail {
            if let Some(event) =
                RawEvent::decode(self.slots[head % QUEUE_CAPACITY].load(Ordering::Relaxed))
            {
                out.push(event);
            }
            head = head.wrapping_add(1);
        }
        self.head.store(head, Ordering::Release);
        self.overflowed.swap(false, Ordering::AcqRel)
    }
}

impl fmt::Debug for EventQueue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventQueue")
            .field("head", &self.head)
            .field("tail", &self.tail)
            .field("overflowed", &self.overflowed)
            .finish_non_exhaustive()
    }
}

impl Default for EventQueue {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------------------
// Classification and translation
// ---------------------------------------------------------------------------------------

/// The modifiers from `GetKeyState` of Shift, Ctrl, Alt and both Windows keys: held when
/// the high bit is set (`modifiers::windows::from_sampled`).
#[must_use]
pub const fn modifiers_from_key_state(
    shift: i16,
    ctrl: i16,
    alt: i16,
    left_win: i16,
    right_win: i16,
) -> Modifiers {
    Modifiers {
        shift: shift < 0,
        ctrl: ctrl < 0,
        alt: alt < 0,
        meta: left_win < 0 || right_win < 0,
    }
}

/// The modifiers with the pressed key's own added (`modifiers::windows::with_pressed_key`):
/// `GetKeyState` does not count a key until its event has passed the hook.
#[must_use]
pub const fn with_pressed_key(modifiers: Modifiers, vk: u16) -> Modifiers {
    match vk {
        0x10 | 0xA0 | 0xA1 => Modifiers {
            shift: true,
            ..modifiers
        },
        0x11 | 0xA2 | 0xA3 => Modifiers {
            ctrl: true,
            ..modifiers
        },
        0x12 | 0xA4 | 0xA5 => Modifiers {
            alt: true,
            ..modifiers
        },
        0x5B | 0x5C => Modifiers {
            meta: true,
            ..modifiers
        },
        _ => modifiers,
    }
}

/// A low-level keyboard hook's event (`message` is its `wParam`, the rest its
/// `KBDLLHOOKSTRUCT`) as the hook queues it; `None` for a message that is not a key going
/// down or up, and for `VK_PACKET`. `held` is what `GetKeyState` reports.
#[must_use]
pub fn classify_keyboard(
    message: u32,
    vk: u32,
    scan: u32,
    flags: u32,
    held: Modifiers,
) -> Option<RawEvent> {
    let pressed = match message {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return None,
    };
    if vk == VK_PACKET {
        return None;
    }
    let vk = u16::try_from(vk).ok()?;
    Some(RawEvent::Key(RawKey {
        vk,
        // Never above 0xFF in practice; a wider one goes by its virtual key, press and
        // release alike.
        scan: u16::try_from(scan).unwrap_or(0),
        extended: flags & LLKHF_EXTENDED != 0,
        pressed,
        modifiers: if pressed {
            with_pressed_key(held, vk)
        } else {
            held
        },
    }))
}

/// A low-level mouse hook's event (`message` is its `wParam`, `mouse_data` the
/// `MSLLHOOKSTRUCT`'s `mouseData`, whose high word names the X button).
#[must_use]
pub fn classify_mouse(message: u32, mouse_data: u32) -> WindowsMouse {
    keys::windows_mouse(message, u16::try_from(mouse_data >> 16).unwrap_or(0))
}

/// The hook's name of a key (`write_key_name_from_hook`): the numpad's keys by their
/// virtual key and the extended flag (`scan_aware_key_name`), else the original's
/// `VK_TABLE` name of `vk` (the layout's virtual key). `None` where the original wrote its
/// `Key<n>` fallback, which `keyCodeIdentity` drops.
#[must_use]
pub fn hook_key_name(vk: u16, extended: bool) -> Option<String> {
    let numpad = match (vk, extended) {
        (0x0D, true) => Some("NumpadEnter"),
        (0x2D, false) => Some("Numpad0"),
        (0x23, false) => Some("Numpad1"),
        (0x28, false) => Some("Numpad2"),
        (0x22, false) => Some("Numpad3"),
        (0x25, false) => Some("Numpad4"),
        (0x0C, false) => Some("Numpad5"),
        (0x27, false) => Some("Numpad6"),
        (0x24, false) => Some("Numpad7"),
        (0x26, false) => Some("Numpad8"),
        (0x21, false) => Some("Numpad9"),
        (0x2E, false) => Some("NumpadDecimal"),
        _ => None,
    };
    if let Some(name) = numpad {
        return Some(name.to_owned());
    }
    // `VK_TABLE` is the virtual key table of `keys` named as a hook names keys (`A`, `7`
    // for `KeyA`, `Digit7`), except these: the generic Shift, Ctrl and Alt and `VK_OEM_102`
    // are not in it, and it names `VK_LAUNCH_MEDIA_SELECT` as Chromium does.
    match vk {
        0x10 | 0x11 | 0x12 | 0xE2 => return None,
        0xB5 => return Some("LaunchMediaPlayer".to_owned()),
        _ => {}
    }
    let code = keys::windows_vk_to_dom(vk)?;
    let short = code
        .strip_prefix("Key")
        .filter(|rest| rest.len() == 1 && rest.bytes().all(|b| b.is_ascii_uppercase()))
        .or_else(|| {
            code.strip_prefix("Digit")
                .filter(|rest| rest.len() == 1 && rest.bytes().all(|b| b.is_ascii_digit()))
        });
    Some(short.unwrap_or(code).to_owned())
}

/// The modifier a key's DOM `code` is (`modifierKindForCode`), added to a press
/// (`translateNativeHookEvent`).
fn with_own_modifier(mut modifiers: Modifiers, code: Option<&str>) -> Modifiers {
    match code {
        Some("ControlLeft" | "ControlRight") => modifiers.ctrl = true,
        Some("AltLeft" | "AltRight") => modifiers.alt = true,
        Some("ShiftLeft" | "ShiftRight") => modifiers.shift = true,
        Some("MetaLeft" | "MetaRight") => modifiers.meta = true,
        _ => {}
    }
    modifiers
}

/// A key event as the matcher wants it (`keyCodeIdentity` and `translateNativeHookEvent`,
/// Windows): the code by scan code (else virtual key), the layout's key by the hook's name
/// of `layout_vk` (the virtual key the foreground window's layout gives the scan code), the
/// scan code (or flagged virtual key) as raw code.
#[must_use]
pub fn translate_key(key: RawKey, layout_vk: u16) -> ShortcutInput {
    let code = keys::windows_to_dom(key.scan, key.extended, key.vk);
    ShortcutInput {
        code: code.map(str::to_owned),
        layout_key: hook_key_name(layout_vk, key.extended),
        raw_code: keys::windows_raw_code(key.scan, key.extended, key.vk),
        mouse_button: None,
        modifiers: if key.pressed {
            with_own_modifier(key.modifiers, code)
        } else {
            key.modifiers
        },
        unflagged_modifiers: Vec::new(),
        pressed: key.pressed,
    }
}

/// The input of a queued key or mouse event; `None` for the others. `layout_vk` as
/// [`translate_key`].
#[must_use]
pub fn translate(event: &RawEvent, layout_vk: u16) -> Option<ShortcutInput> {
    match *event {
        RawEvent::Key(key) => Some(translate_key(key, layout_vk)),
        RawEvent::Mouse {
            button,
            pressed,
            modifiers,
        } => Some(ShortcutInput {
            code: None,
            layout_key: None,
            raw_code: 0,
            mouse_button: Some(button),
            modifiers,
            unflagged_modifiers: Vec::new(),
            pressed,
        }),
        RawEvent::Session(_) | RawEvent::Lost => None,
    }
}

/// The session event of a window message: `WM_WTSSESSION_CHANGE` lock and unlock,
/// `WM_POWERBROADCAST` suspend.
#[must_use]
pub const fn session_event(message: u32, wparam: usize) -> Option<SessionEvent> {
    match (message, wparam) {
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK) => Some(SessionEvent::Locked),
        (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK) => Some(SessionEvent::Unlocked),
        (WM_POWERBROADCAST, PBT_APMSUSPEND) => Some(SessionEvent::Suspending),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------
// Watchdog and held inputs
// ---------------------------------------------------------------------------------------

/// The original's watchdog (`watchdog_main`): Windows silently removes a low-level hook
/// whose procedure was too slow; the sign is a pointer that moves while no hook event
/// arrives. Times are milliseconds of one clock (`GetTickCount64`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Watchdog {
    cursor: Option<(i32, i32)>,
    cursor_moved_at: u64,
    reinstalled_at: u64,
}

impl fmt::Debug for Watchdog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Watchdog")
            .field("cursor_moved_at", &self.cursor_moved_at)
            .field("reinstalled_at", &self.reinstalled_at)
            .finish_non_exhaustive()
    }
}

impl Watchdog {
    /// A watchdog started at `now` with the pointer at `cursor`.
    #[must_use]
    pub const fn new(now: u64, cursor: Option<(i32, i32)>) -> Self {
        Self {
            cursor,
            cursor_moved_at: now,
            reinstalled_at: now,
        }
    }

    /// One tick: `cursor` is where the pointer is now (`None`: it could not be read),
    /// `last_event` when the hooks last saw anything. `true`: reinstall the hooks (after
    /// releasing what is held); the next decision counts from now.
    pub fn tick(&mut self, now: u64, cursor: Option<(i32, i32)>, last_event: u64) -> bool {
        let Some(cursor) = cursor else {
            return false;
        };
        if self.cursor != Some(cursor) {
            self.cursor = Some(cursor);
            self.cursor_moved_at = now;
        }
        let last_event = last_event.max(self.reinstalled_at);
        if self.cursor_moved_at > last_event && now.wrapping_sub(last_event) > WATCHDOG_TIMEOUT_MS {
            self.reinstalled_at = now;
            return true;
        }
        false
    }
}

/// The inputs held down (`HeldInputs`), so a reinstall, an overflow, a lock or a stop can
/// release them. Its `Debug` prints how many.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct HeldSet {
    pressed: Vec<ShortcutInput>,
}

impl fmt::Debug for HeldSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("HeldSet").field(&self.pressed.len()).finish()
    }
}

/// The same key (by raw code) or the same mouse button (`same_input`).
fn same_input(a: &ShortcutInput, b: &ShortcutInput) -> bool {
    match (a.mouse_button, b.mouse_button) {
        (Some(a), Some(b)) => a == b,
        (None, None) => a.raw_code == b.raw_code,
        _ => false,
    }
}

impl HeldSet {
    /// Records `input`: a press is held (once, however often it repeats), a release is not.
    pub fn track(&mut self, input: &ShortcutInput) {
        self.pressed.retain(|held| !same_input(held, input));
        if input.pressed {
            self.pressed.push(input.clone());
        }
    }

    /// The releases of everything held, without modifiers (`HeldInputs::take_releases`);
    /// nothing is held afterwards.
    pub fn take_releases(&mut self) -> Vec<ShortcutInput> {
        std::mem::take(&mut self.pressed)
            .into_iter()
            .map(|mut input| {
                input.pressed = false;
                input.modifiers = Modifiers::default();
                input
            })
            .collect()
    }

    /// Whether nothing is held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pressed.is_empty()
    }
}

/// The dispatch thread's decisions: queued events in, sink outputs out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dispatch {
    held: HeldSet,
}

impl Dispatch {
    /// The outputs of one queued event. `layout_vk` gives a key's virtual key in the
    /// current layout (Win32 on Windows). A lock or a suspend releases what is held first;
    /// a lost hook thread releases it (the caller reports `Stopped`).
    pub fn event(
        &mut self,
        event: RawEvent,
        layout_vk: impl FnOnce(&RawKey) -> u16,
    ) -> Vec<BackendOutput> {
        match event {
            RawEvent::Key(key) => self.input(translate_key(key, layout_vk(&key))),
            RawEvent::Mouse { .. } => translate(&event, 0)
                .map(|input| self.input(input))
                .unwrap_or_default(),
            RawEvent::Session(session) => {
                let mut outputs = match session {
                    SessionEvent::Locked | SessionEvent::Suspending => self.release_all(),
                    SessionEvent::Unlocked => Vec::new(),
                };
                outputs.push(BackendOutput::Session(session));
                outputs
            }
            RawEvent::Lost => self.release_all(),
        }
    }

    fn input(&mut self, input: ShortcutInput) -> Vec<BackendOutput> {
        self.held.track(&input);
        vec![BackendOutput::Input(input)]
    }

    /// The releases of everything held.
    pub fn release_all(&mut self) -> Vec<BackendOutput> {
        self.held
            .take_releases()
            .into_iter()
            .map(BackendOutput::Input)
            .collect()
    }
}

/// The back end of [`system_backend`](super::system_backend) for `HookWindows`: the hooks
/// on Windows, none elsewhere.
#[must_use]
pub fn system() -> Option<Box<dyn ShortcutBackend>> {
    #[cfg(windows)]
    {
        Some(Box::new(WindowsHookBackend::new()))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

// ---------------------------------------------------------------------------------------
// Win32
// ---------------------------------------------------------------------------------------

#[cfg(windows)]
mod win32 {
    use std::fmt;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, PoisonError, mpsc};
    use std::thread::{self, JoinHandle, Thread};
    use std::time::{Duration, Instant};

    use ::windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use ::windows::Win32::System::RemoteDesktop::{
        NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
    };
    use ::windows::Win32::System::SystemInformation::GetTickCount64;
    use ::windows::Win32::System::Threading::GetCurrentThreadId;
    use ::windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, GetKeyboardLayout, MAPVK_VSC_TO_VK_EX, MapVirtualKeyExW, VIRTUAL_KEY,
        VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use ::windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, HHOOK,
        KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
        RegisterClassW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
        WH_MOUSE_LL, WM_APP, WM_QUIT, WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    };
    use ::windows::core::{PCWSTR, w};
    use flaxative_core::shell::{BackendKind, BackendStatus, KeyCombo, Modifiers, ShortcutAction};

    use super::super::keys::{self, WindowsMouse};
    use super::super::{BackendError, BackendOutput, ShortcutBackend, ShortcutSink};
    use super::{
        Dispatch, EventQueue, QUEUE_CAPACITY, RawEvent, RawKey, WATCHDOG_INTERVAL_MS, Watchdog,
        classify_keyboard, classify_mouse, modifiers_from_key_state, session_event,
    };

    /// The hook procedures' queue (one hook per process).
    static QUEUE: EventQueue = EventQueue::new();
    /// When a hook procedure last saw anything, pointer moves included (`GetTickCount64`).
    static LAST_ACTIVITY_MS: AtomicU64 = AtomicU64::new(0);
    /// The dispatch thread, which a queued event wakes. The procedures only `try_lock` it.
    static WAKER: Mutex<Option<Thread>> = Mutex::new(None);
    /// A back end runs (one hook per process).
    static CLAIMED: AtomicBool = AtomicBool::new(false);

    /// Asks the hook thread to reinstall the hooks (`WM_APP_REINSTALL`).
    const WM_APP_REINSTALL: u32 = WM_APP + 1;
    /// The hidden window that receives session and power notifications.
    const SESSION_CLASS: PCWSTR = w!("FlaxativeShortcutSession");

    fn now_ms() -> u64 {
        // SAFETY: no arguments, no preconditions.
        unsafe { GetTickCount64() }
    }

    fn note_activity() {
        LAST_ACTIVITY_MS.store(now_ms(), Ordering::Release);
    }

    fn set_waker(thread: Option<Thread>) {
        *WAKER.lock().unwrap_or_else(PoisonError::into_inner) = thread;
    }

    fn key_state(vk: VIRTUAL_KEY) -> i16 {
        // SAFETY: a virtual key by value; no other preconditions.
        unsafe { GetKeyState(i32::from(vk.0)) }
    }

    fn sample_modifiers() -> Modifiers {
        modifiers_from_key_state(
            key_state(VK_SHIFT),
            key_state(VK_CONTROL),
            key_state(VK_MENU),
            key_state(VK_LWIN),
            key_state(VK_RWIN),
        )
    }

    /// Queues an event and wakes the dispatch thread. Never blocks or allocates: a full
    /// queue drops the event (the dispatch thread then releases what is held), and a busy
    /// waker leaves the wake-up to the dispatch thread's own tick.
    fn enqueue(event: RawEvent) {
        let _queued = QUEUE.push(event);
        if let Ok(waker) = WAKER.try_lock()
            && let Some(thread) = waker.as_ref()
        {
            thread.unpark();
        }
    }

    unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        // HC_ACTION: the event is in `lparam`; a negative code is passed on untouched.
        if code >= 0 {
            // SAFETY: for `WH_KEYBOARD_LL` with a non-negative code, `lparam` points to a
            // `KBDLLHOOKSTRUCT` valid for the duration of this call; it is only read.
            let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            note_activity();
            if let Some(event) = classify_keyboard(
                wparam.0 as u32,
                info.vkCode,
                info.scanCode,
                info.flags.0,
                sample_modifiers(),
            ) {
                enqueue(event);
            }
        }
        // SAFETY: the hook's own arguments, passed on as the hook chain requires; nothing is
        // swallowed.
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            // SAFETY: for `WH_MOUSE_LL` with a non-negative code, `lparam` points to an
            // `MSLLHOOKSTRUCT` valid for the duration of this call; it is only read.
            let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            match classify_mouse(wparam.0 as u32, info.mouseData) {
                WindowsMouse::Button { button, pressed } => {
                    note_activity();
                    enqueue(RawEvent::Mouse {
                        button,
                        pressed,
                        modifiers: sample_modifiers(),
                    });
                }
                WindowsMouse::Activity => note_activity(),
                WindowsMouse::Ignored => {}
            }
        }
        // SAFETY: as in `keyboard_proc`.
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    unsafe extern "system" fn session_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if let Some(event) = session_event(message, wparam.0) {
            enqueue(RawEvent::Session(event));
        }
        // SAFETY: the window procedure's own arguments, passed on as Windows requires.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    fn module() -> Option<HINSTANCE> {
        // SAFETY: no module name: the handle of this process's executable, not refcounted.
        unsafe { GetModuleHandleW(None) }.ok().map(HINSTANCE::from)
    }

    /// The two hooks, owned by the hook thread (unhooked on drop).
    #[derive(Default)]
    struct Hooks {
        keyboard: Option<HHOOK>,
        mouse: Option<HHOOK>,
    }

    impl Hooks {
        /// Installs the missing hooks; `false` if one could not be.
        fn install(&mut self) -> bool {
            let Some(instance) = module() else {
                return false;
            };
            if self.keyboard.is_none() {
                // SAFETY: `keyboard_proc` is a hook procedure of this executable, valid for
                // the whole process; thread id 0 with `WH_KEYBOARD_LL` is a global
                // low-level hook, called on this thread, which runs a message loop.
                match unsafe {
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(instance), 0)
                } {
                    Ok(hook) => self.keyboard = Some(hook),
                    Err(_) => return false,
                }
            }
            if self.mouse.is_none() {
                // SAFETY: as for the keyboard hook, with `mouse_proc`.
                match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(instance), 0) }
                {
                    Ok(hook) => self.mouse = Some(hook),
                    Err(_) => return false,
                }
            }
            true
        }

        fn uninstall(&mut self) {
            for hook in [self.keyboard.take(), self.mouse.take()]
                .into_iter()
                .flatten()
            {
                // SAFETY: `hook` came from `SetWindowsHookExW` and is unhooked once (it was
                // taken out of `self`). Failure means Windows already removed it.
                let _ = unsafe { UnhookWindowsHookEx(hook) };
            }
        }
    }

    impl Drop for Hooks {
        fn drop(&mut self) {
            self.uninstall();
        }
    }

    /// A hidden top-level window of the hook thread: session notifications
    /// (`WTSRegisterSessionNotification`) and `WM_POWERBROADCAST`, which message-only
    /// windows do not receive. Destroyed on drop, on the same thread.
    struct SessionWindow {
        window: HWND,
        registered: bool,
    }

    impl SessionWindow {
        fn create() -> Option<Self> {
            let instance = module()?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(session_proc),
                hInstance: instance,
                lpszClassName: SESSION_CLASS,
                ..Default::default()
            };
            // SAFETY: `class` is a valid WNDCLASSW whose name is static and whose window
            // procedure lives for the process. A second start registers it again, which
            // fails harmlessly: the class exists.
            let _atom = unsafe { RegisterClassW(&raw const class) };
            // SAFETY: the class is registered; the names are static; no parent, menu or
            // creation data. The window is never shown.
            let window = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    SESSION_CLASS,
                    w!(""),
                    WS_OVERLAPPED,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    Some(instance),
                    None,
                )
            }
            .ok()?;
            // SAFETY: `window` is this thread's window, alive until drop.
            let registered =
                unsafe { WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) }.is_ok();
            Some(Self { window, registered })
        }
    }

    impl Drop for SessionWindow {
        fn drop(&mut self) {
            if self.registered {
                // SAFETY: the window registered above, still alive.
                let _ = unsafe { WTSUnRegisterSessionNotification(self.window) };
            }
            // SAFETY: this thread created the window and destroys it once.
            let _ = unsafe { DestroyWindow(self.window) };
        }
    }

    /// The hook thread: installs the hooks, answers `ready` with its id, then runs the
    /// message loop until `WM_QUIT`.
    fn hook_thread(ready: &mpsc::SyncSender<Result<u32, BackendError>>) {
        let mut message = MSG::default();
        // SAFETY: `message` is a valid MSG to write to. Peeking creates this thread's message
        // queue, so a `PostThreadMessageW` sent once `ready` is answered is not lost.
        let _ = unsafe { PeekMessageW(&raw mut message, None, WM_APP, WM_APP, PM_NOREMOVE) };
        // SAFETY: no arguments, no preconditions.
        let thread_id = unsafe { GetCurrentThreadId() };
        let mut hooks = Hooks::default();
        if !hooks.install() {
            hooks.uninstall();
            let _ = ready.send(Err(BackendError::StartFailed));
            return;
        }
        let session = SessionWindow::create();
        if session.as_ref().is_none_or(|session| !session.registered) {
            tracing::warn!("global shortcuts: session notifications unavailable");
        }
        note_activity();
        if ready.send(Ok(thread_id)).is_err() {
            return;
        }
        loop {
            // SAFETY: `message` is a valid MSG; no window filter: every message of this
            // thread, its window's included.
            let got = unsafe { GetMessageW(&raw mut message, None, 0, 0) };
            if got.0 == 0 {
                break;
            }
            if got.0 < 0 {
                enqueue(RawEvent::Lost);
                break;
            }
            if message.message == WM_APP_REINSTALL {
                hooks.uninstall();
                if !hooks.install() {
                    hooks.uninstall();
                    tracing::warn!("global shortcuts: the hooks could not be reinstalled");
                }
                note_activity();
                continue;
            }
            // SAFETY: a message this thread's queue returned, dispatched to its window.
            unsafe {
                let _ = TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
        drop(session);
        drop(hooks);
    }

    /// What `stop` and the dispatch thread share.
    #[derive(Default)]
    struct Shared {
        /// `stop` joined the hook thread: drain what is left and end.
        stop: AtomicBool,
        /// `Status(Stopped)` was sent.
        reported: AtomicBool,
    }

    fn send_all(sink: &ShortcutSink, outputs: Vec<BackendOutput>) {
        for output in outputs {
            sink.send(output);
        }
    }

    fn cursor() -> Option<(i32, i32)> {
        let mut point = POINT::default();
        // SAFETY: `point` is a valid POINT to write to.
        unsafe { GetCursorPos(&raw mut point) }.ok()?;
        Some((point.x, point.y))
    }

    /// The virtual key the foreground window's keyboard layout gives a key's scan code
    /// (`layout_aware_vk_from_scan_code`); the hook's own virtual key when it gives none.
    fn layout_vk(key: &RawKey) -> u16 {
        // SAFETY: no arguments.
        let foreground = unsafe { GetForegroundWindow() };
        let thread = if foreground.0.is_null() {
            0
        } else {
            // SAFETY: any window handle is accepted (a stale one gives 0); no process id
            // is asked for.
            unsafe { GetWindowThreadProcessId(foreground, None) }
        };
        // SAFETY: a thread id by value (0: this thread).
        let layout = unsafe { GetKeyboardLayout(thread) };
        // SAFETY: values only.
        let mapped = unsafe {
            MapVirtualKeyExW(
                keys::windows_scan_key(key.scan, key.extended),
                MAPVK_VSC_TO_VK_EX,
                Some(layout),
            )
        };
        u16::try_from(mapped)
            .ok()
            .filter(|vk| *vk != 0)
            .unwrap_or(key.vk)
    }

    /// The dispatch thread: waits for `go` (the hook thread's id, or `None` when the start
    /// failed), then drains the queue into the sink and runs the watchdog until `stop`.
    fn dispatch_thread(sink: &ShortcutSink, go: &mpsc::Receiver<Option<u32>>, shared: &Shared) {
        let Ok(Some(hook_thread)) = go.recv() else {
            return;
        };
        let interval = Duration::from_millis(WATCHDOG_INTERVAL_MS);
        let mut dispatch = Dispatch::default();
        let mut watchdog = Watchdog::new(now_ms(), cursor());
        let mut batch = Vec::with_capacity(QUEUE_CAPACITY);
        let mut next_tick = Instant::now() + interval;
        loop {
            // Read before draining: once set, the hook thread is gone and this drain is
            // the last.
            let stopping = shared.stop.load(Ordering::Acquire);
            let overflowed = QUEUE.drain(&mut batch);
            let mut lost = false;
            for event in batch.drain(..) {
                lost |= event == RawEvent::Lost;
                send_all(sink, dispatch.event(event, layout_vk));
            }
            if overflowed {
                send_all(sink, dispatch.release_all());
            }
            if lost {
                tracing::warn!("global shortcuts: the hook thread's message loop failed");
                if !shared.reported.swap(true, Ordering::AcqRel) {
                    sink.send(BackendOutput::Status(BackendStatus::Stopped));
                }
                return;
            }
            if stopping {
                send_all(sink, dispatch.release_all());
                return;
            }
            let now = Instant::now();
            if now >= next_tick {
                next_tick = now + interval;
                if watchdog.tick(now_ms(), cursor(), LAST_ACTIVITY_MS.load(Ordering::Acquire)) {
                    tracing::warn!(
                        "global shortcuts: no hook events while the pointer moved; reinstalling"
                    );
                    send_all(sink, dispatch.release_all());
                    // SAFETY: a message without pointers to a thread id; if the thread is
                    // gone the call fails harmlessly.
                    let _ = unsafe {
                        PostThreadMessageW(hook_thread, WM_APP_REINSTALL, WPARAM(0), LPARAM(0))
                    };
                }
            }
            thread::park_timeout(next_tick.saturating_duration_since(Instant::now()));
        }
    }

    /// A running back end's threads.
    struct Running {
        sink: ShortcutSink,
        hook_thread_id: u32,
        hook: JoinHandle<()>,
        dispatcher: JoinHandle<()>,
        shared: Arc<Shared>,
    }

    /// Ends a start that failed after the dispatch thread was spawned.
    fn abandon(go: &mpsc::Sender<Option<u32>>, dispatcher: JoinHandle<()>) -> BackendError {
        let _ = go.send(None);
        let _ = dispatcher.join();
        set_waker(None);
        BackendError::StartFailed
    }

    fn start_threads(sink: &ShortcutSink) -> Result<Running, BackendError> {
        // Nothing produces now (the claim is ours and no hook is installed): forget what an
        // earlier run left behind.
        let mut stale = Vec::new();
        let _ = QUEUE.drain(&mut stale);
        note_activity();
        let shared = Arc::new(Shared::default());
        let (go, wait) = mpsc::channel();
        let dispatcher = {
            let sink = sink.clone();
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name("flaxative-shortcut-dispatch".into())
                .spawn(move || dispatch_thread(&sink, &wait, &shared))
                .map_err(|_| BackendError::StartFailed)?
        };
        set_waker(Some(dispatcher.thread().clone()));
        let (ready, answer) = mpsc::sync_channel(1);
        let hook = match thread::Builder::new()
            .name("flaxative-shortcut-hook".into())
            .spawn(move || hook_thread(&ready))
        {
            Ok(hook) => hook,
            Err(_) => return Err(abandon(&go, dispatcher)),
        };
        let hook_thread_id = match answer.recv() {
            Ok(Ok(id)) => id,
            Ok(Err(_)) | Err(_) => {
                let _ = hook.join();
                return Err(abandon(&go, dispatcher));
            }
        };
        sink.send(BackendOutput::Status(BackendStatus::Started(
            BackendKind::HookWindows,
        )));
        let _ = go.send(Some(hook_thread_id));
        Ok(Running {
            sink: sink.clone(),
            hook_thread_id,
            hook,
            dispatcher,
            shared,
        })
    }

    /// Global shortcuts through low-level hooks (see the module). Stopped on drop.
    #[derive(Default)]
    pub struct WindowsHookBackend {
        running: Option<Running>,
    }

    impl fmt::Debug for WindowsHookBackend {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("WindowsHookBackend")
                .field("running", &self.running.is_some())
                .finish()
        }
    }

    impl WindowsHookBackend {
        /// A back end, not started.
        #[must_use]
        pub fn new() -> Self {
            Self::default()
        }
    }

    impl ShortcutBackend for WindowsHookBackend {
        fn kind(&self) -> BackendKind {
            BackendKind::HookWindows
        }

        fn start(&mut self, sink: ShortcutSink) -> Result<(), BackendError> {
            if self.running.is_some() {
                return Ok(());
            }
            if CLAIMED.swap(true, Ordering::AcqRel) {
                return Err(BackendError::StartFailed);
            }
            match start_threads(&sink) {
                Ok(running) => {
                    self.running = Some(running);
                    Ok(())
                }
                Err(error) => {
                    CLAIMED.store(false, Ordering::Release);
                    Err(error)
                }
            }
        }

        /// The hooks report raw inputs; core's matcher knows the bindings.
        fn set_bindings(&mut self, _bindings: &[(ShortcutAction, KeyCombo)]) {}

        /// Raw inputs are always reported; the recorder needs nothing more.
        fn capture(&mut self, _on: bool) {}

        fn stop(&mut self) {
            let Some(running) = self.running.take() else {
                return;
            };
            // SAFETY: a message without pointers to the hook thread; if its loop already
            // ended the call fails harmlessly.
            let _ = unsafe {
                PostThreadMessageW(running.hook_thread_id, WM_QUIT, WPARAM(0), LPARAM(0))
            };
            let _ = running.hook.join();
            running.shared.stop.store(true, Ordering::Release);
            running.dispatcher.thread().unpark();
            let _ = running.dispatcher.join();
            set_waker(None);
            if !running.shared.reported.swap(true, Ordering::AcqRel) {
                running
                    .sink
                    .send(BackendOutput::Status(BackendStatus::Stopped));
            }
            CLAIMED.store(false, Ordering::Release);
        }
    }

    impl Drop for WindowsHookBackend {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use flaxative_core::shell::{Modifiers, SessionEvent, ShortcutInput};

    use super::super::BackendOutput;
    use super::super::keys::{WM_MOUSEMOVE, WM_XBUTTONDOWN, WM_XBUTTONUP, WindowsMouse};
    use super::*;

    const NONE: Modifiers = Modifiers {
        ctrl: false,
        alt: false,
        shift: false,
        meta: false,
    };

    fn key(message: u32, vk: u32, scan: u32, flags: u32, held: Modifiers) -> RawEvent {
        classify_keyboard(message, vk, scan, flags, held).expect("a key event")
    }

    fn input(event: &RawEvent, layout_vk: u16) -> ShortcutInput {
        translate(event, layout_vk).expect("an input")
    }

    #[test]
    fn translate_keyboard_events() {
        // A on a US layout: the scan code's code, the layout's key, the scan code as raw code.
        let a = input(&key(WM_KEYDOWN, 0x41, 0x1E, 0, NONE), 0x41);
        assert_eq!(a.code.as_deref(), Some("KeyA"));
        assert_eq!(a.layout_key.as_deref(), Some("A"));
        assert_eq!(a.raw_code, 0x1E);
        assert_eq!(a.mouse_button, None);
        assert!(a.pressed);
        assert!(a.unflagged_modifiers.is_empty());
        let a_up = input(&key(WM_KEYUP, 0x41, 0x1E, 0, NONE), 0x41);
        assert!(!a_up.pressed);
        assert_eq!(a_up.raw_code, a.raw_code);

        // AZERTY: the key at Q's place types A; the code stays KeyQ, the layout's key is A.
        let q = input(&key(WM_KEYDOWN, 0x41, 0x10, 0, NONE), 0x41);
        assert_eq!(q.code.as_deref(), Some("KeyQ"));
        assert_eq!(q.layout_key.as_deref(), Some("A"));

        // Right Ctrl is extended; its press holds Ctrl, its release no longer does.
        let ctrl = input(&key(WM_KEYDOWN, 0xA3, 0x1D, LLKHF_EXTENDED, NONE), 0xA3);
        assert_eq!(ctrl.code.as_deref(), Some("ControlRight"));
        assert_eq!(ctrl.raw_code, 0xE01D);
        assert!(ctrl.modifiers.ctrl);
        let ctrl_up = input(&key(WM_KEYUP, 0xA3, 0x1D, LLKHF_EXTENDED, NONE), 0xA3);
        assert!(!ctrl_up.modifiers.ctrl);
        assert_eq!(ctrl_up.raw_code, 0xE01D);

        // Alt+M arrives as WM_SYSKEYDOWN with Alt held.
        let alt = Modifiers { alt: true, ..NONE };
        let alt_m = input(&key(WM_SYSKEYDOWN, 0x4D, 0x32, 0, alt), 0x4D);
        assert!(alt_m.pressed && alt_m.modifiers.alt && !alt_m.modifiers.ctrl);
        assert_eq!(alt_m.code.as_deref(), Some("KeyM"));
        assert!(!input(&key(WM_SYSKEYUP, 0x4D, 0x32, 0, alt), 0x4D).pressed);

        // The numpad without Num Lock: the code is the numpad's, so is the hook's key name;
        // the same virtual key extended is the navigation key.
        let numpad = input(&key(WM_KEYDOWN, 0x2D, 0x52, 0, NONE), 0x2D);
        assert_eq!(numpad.code.as_deref(), Some("Numpad0"));
        assert_eq!(numpad.layout_key.as_deref(), Some("Numpad0"));
        let insert = input(&key(WM_KEYDOWN, 0x2D, 0x52, LLKHF_EXTENDED, NONE), 0x2D);
        assert_eq!(insert.code.as_deref(), Some("Insert"));
        assert_eq!(insert.layout_key.as_deref(), Some("Insert"));
        assert_eq!(insert.raw_code, 0xE052);
        let enter = input(&key(WM_KEYDOWN, 0x0D, 0x1C, LLKHF_EXTENDED, NONE), 0x0D);
        assert_eq!(enter.code.as_deref(), Some("NumpadEnter"));
        assert_eq!(enter.layout_key.as_deref(), Some("NumpadEnter"));

        // No scan code (a media key from some keyboards): by virtual key, flagged raw code.
        let play = input(&key(WM_KEYDOWN, 0xB3, 0, 0, NONE), 0xB3);
        assert_eq!(play.code.as_deref(), Some("MediaPlayPause"));
        assert_eq!(play.raw_code, 0x1_00B3);

        // Left Shift by its generic virtual key has no hook name (the original's table
        // lacks 0x10); its press holds Shift.
        let shift = input(&key(WM_KEYDOWN, 0x10, 0x2A, 0, NONE), 0x10);
        assert_eq!(shift.code.as_deref(), Some("ShiftLeft"));
        assert_eq!(shift.layout_key, None);
        assert!(shift.modifiers.shift);
        // The left Windows key holds Meta.
        assert!(
            input(&key(WM_KEYDOWN, 0x5B, 0x5B, LLKHF_EXTENDED, NONE), 0x5B)
                .modifiers
                .meta
        );

        // Characters typed by SendInput and messages that are not keys are not inputs.
        assert_eq!(
            classify_keyboard(WM_KEYDOWN, VK_PACKET, 0x41, 0, NONE),
            None
        );
        assert_eq!(classify_keyboard(0x0102, 0x41, 0x1E, 0, NONE), None);
        // A session event is not an input.
        assert!(translate(&RawEvent::Session(SessionEvent::Locked), 0).is_none());
    }

    /// The original's `VK_TABLE` (`windows-input-hook/src/keymap.rs`): the hook names every
    /// virtual key it knows as these.
    #[test]
    fn hook_key_names_are_the_originals() {
        const ORIGINAL: &[(u16, &str)] = &[
            (0x1B, "Escape"),
            (0x70, "F1"),
            (0x71, "F2"),
            (0x72, "F3"),
            (0x73, "F4"),
            (0x74, "F5"),
            (0x75, "F6"),
            (0x76, "F7"),
            (0x77, "F8"),
            (0x78, "F9"),
            (0x79, "F10"),
            (0x7A, "F11"),
            (0x7B, "F12"),
            (0x7C, "F13"),
            (0x7D, "F14"),
            (0x7E, "F15"),
            (0x7F, "F16"),
            (0x80, "F17"),
            (0x81, "F18"),
            (0x82, "F19"),
            (0x83, "F20"),
            (0x84, "F21"),
            (0x85, "F22"),
            (0x86, "F23"),
            (0x87, "F24"),
            (0x13, "Pause"),
            (0x2C, "PrintScreen"),
            (0x91, "ScrollLock"),
            (0x90, "NumLock"),
            (0x5D, "ContextMenu"),
            (0xC0, "Backquote"),
            (0x31, "1"),
            (0x32, "2"),
            (0x33, "3"),
            (0x34, "4"),
            (0x35, "5"),
            (0x36, "6"),
            (0x37, "7"),
            (0x38, "8"),
            (0x39, "9"),
            (0x30, "0"),
            (0xBD, "Minus"),
            (0xBB, "Equal"),
            (0x08, "Backspace"),
            (0x09, "Tab"),
            (0x51, "Q"),
            (0x57, "W"),
            (0x45, "E"),
            (0x52, "R"),
            (0x54, "T"),
            (0x59, "Y"),
            (0x55, "U"),
            (0x49, "I"),
            (0x4F, "O"),
            (0x50, "P"),
            (0xDB, "BracketLeft"),
            (0xDD, "BracketRight"),
            (0xDC, "Backslash"),
            (0x14, "CapsLock"),
            (0x41, "A"),
            (0x53, "S"),
            (0x44, "D"),
            (0x46, "F"),
            (0x47, "G"),
            (0x48, "H"),
            (0x4A, "J"),
            (0x4B, "K"),
            (0x4C, "L"),
            (0xBA, "Semicolon"),
            (0xDE, "Quote"),
            (0x0D, "Enter"),
            (0xA0, "ShiftLeft"),
            (0x5A, "Z"),
            (0x58, "X"),
            (0x43, "C"),
            (0x56, "V"),
            (0x42, "B"),
            (0x4E, "N"),
            (0x4D, "M"),
            (0xBC, "Comma"),
            (0xBE, "Period"),
            (0xBF, "Slash"),
            (0xA1, "ShiftRight"),
            (0xA2, "ControlLeft"),
            (0x5B, "MetaLeft"),
            (0xA4, "AltLeft"),
            (0x20, "Space"),
            (0xA5, "AltRight"),
            (0x5C, "MetaRight"),
            (0xA3, "ControlRight"),
            (0x60, "Numpad0"),
            (0x61, "Numpad1"),
            (0x62, "Numpad2"),
            (0x63, "Numpad3"),
            (0x64, "Numpad4"),
            (0x65, "Numpad5"),
            (0x66, "Numpad6"),
            (0x67, "Numpad7"),
            (0x68, "Numpad8"),
            (0x69, "Numpad9"),
            (0x6A, "NumpadMultiply"),
            (0x6B, "NumpadAdd"),
            (0x6C, "NumpadComma"),
            (0x6D, "NumpadSubtract"),
            (0x6E, "NumpadDecimal"),
            (0x6F, "NumpadDivide"),
            (0x92, "NumpadEqual"),
            (0x0C, "Numpad5"),
            (0x25, "ArrowLeft"),
            (0x26, "ArrowUp"),
            (0x27, "ArrowRight"),
            (0x28, "ArrowDown"),
            (0x2D, "Insert"),
            (0x2E, "Delete"),
            (0x24, "Home"),
            (0x23, "End"),
            (0x21, "PageUp"),
            (0x22, "PageDown"),
            (0xAD, "AudioVolumeMute"),
            (0xAE, "AudioVolumeDown"),
            (0xAF, "AudioVolumeUp"),
            (0xB0, "MediaTrackNext"),
            (0xB1, "MediaTrackPrevious"),
            (0xB2, "MediaStop"),
            (0xB3, "MediaPlayPause"),
            (0xA6, "BrowserBack"),
            (0xA7, "BrowserForward"),
            (0xA8, "BrowserRefresh"),
            (0xA9, "BrowserStop"),
            (0xAA, "BrowserSearch"),
            (0xAB, "BrowserFavorites"),
            (0xAC, "BrowserHome"),
            (0xB4, "LaunchMail"),
            (0xB5, "LaunchMediaPlayer"),
            (0xB6, "LaunchApp1"),
            (0xB7, "LaunchApp2"),
            (0x1C, "Convert"),
            (0x1D, "NonConvert"),
            (0x15, "KanaMode"),
            (0x5F, "Sleep"),
        ];
        for (vk, name) in ORIGINAL {
            // `VK_TABLE` alone: not the numpad's scan-aware names (non-extended navigation
            // keys, extended Enter).
            let extended = *vk != 0x0D;
            assert_eq!(
                hook_key_name(*vk, extended).as_deref(),
                Some(*name),
                "vk {vk:#x}"
            );
        }
        // Not in the table: the original's `Key<n>` fallback, which the matcher ignores.
        for vk in [0x10, 0x11, 0x12, 0xE2, 0xFF] {
            assert_eq!(hook_key_name(vk, false), None, "vk {vk:#x}");
        }
    }

    #[test]
    fn translate_mouse_xbuttons() {
        assert_eq!(
            classify_mouse(WM_XBUTTONDOWN, 0x0001_0000),
            WindowsMouse::Button {
                button: 3,
                pressed: true
            }
        );
        assert_eq!(
            classify_mouse(WM_XBUTTONUP, 0x0002_0000),
            WindowsMouse::Button {
                button: 4,
                pressed: false
            }
        );
        assert_eq!(
            classify_mouse(WM_XBUTTONDOWN, 0x0003_0000),
            WindowsMouse::Ignored
        );
        assert_eq!(classify_mouse(WM_MOUSEMOVE, 0), WindowsMouse::Activity);

        let shift = Modifiers {
            shift: true,
            ..NONE
        };
        let back = input(
            &RawEvent::Mouse {
                button: 3,
                pressed: true,
                modifiers: shift,
            },
            0,
        );
        assert_eq!(back.mouse_button, Some(3));
        assert_eq!(back.code, None);
        assert_eq!(back.layout_key, None);
        assert_eq!(back.raw_code, 0);
        assert!(back.pressed && back.modifiers.shift);
    }

    #[test]
    fn session_messages() {
        assert_eq!(
            session_event(WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK),
            Some(SessionEvent::Locked)
        );
        assert_eq!(
            session_event(WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK),
            Some(SessionEvent::Unlocked)
        );
        assert_eq!(
            session_event(WM_POWERBROADCAST, PBT_APMSUSPEND),
            Some(SessionEvent::Suspending)
        );
        // Resume (PBT_APMRESUMEAUTOMATIC) and a remote connection (WTS_REMOTE_CONNECT).
        assert_eq!(session_event(WM_POWERBROADCAST, 0x12), None);
        assert_eq!(session_event(WM_WTSSESSION_CHANGE, 3), None);
        assert_eq!(session_event(WM_KEYDOWN, WTS_SESSION_LOCK), None);
    }

    #[test]
    fn watchdog_decides_reinstall() {
        let mut watchdog = Watchdog::new(0, Some((10, 10)));
        // Nothing moves and nothing arrives: an idle desk, not a dropped hook.
        for now in (1..=10).map(|s| s * 1000) {
            assert!(!watchdog.tick(now, Some((10, 10)), 0));
        }
        // The pointer moves and the hook sees it.
        assert!(!watchdog.tick(11_000, Some((20, 10)), 10_900));
        assert!(!watchdog.tick(12_000, Some((30, 10)), 11_900));
        // The pointer keeps moving, the hook sees nothing: after 5 s, reinstall once.
        let mut decided = Vec::new();
        for (i, now) in (13..=20).map(|s| s * 1000).enumerate() {
            let x = 40 + i32::try_from(i).expect("small");
            decided.push((now, watchdog.tick(now, Some((x, 10)), 11_900)));
        }
        let reinstalls: Vec<u64> = decided
            .iter()
            .filter(|(_, r)| *r)
            .map(|(n, _)| *n)
            .collect();
        assert_eq!(reinstalls, vec![17_000], "{decided:?}");
        // Still nothing 5 s after the reinstall, the pointer still moving: again.
        assert!(watchdog.tick(23_000, Some((99, 10)), 11_900));
        // The cursor cannot be read: no decision.
        assert!(!watchdog.tick(40_000, None, 11_900));
    }

    #[test]
    fn held_set_released_on_reinstall() {
        let mut held = HeldSet::default();
        let ctrl = Modifiers { ctrl: true, ..NONE };
        let a = input(&key(WM_KEYDOWN, 0x41, 0x1E, 0, ctrl), 0x41);
        let b = input(&key(WM_KEYDOWN, 0x42, 0x30, 0, NONE), 0x42);
        let b_up = input(&key(WM_KEYUP, 0x42, 0x30, 0, NONE), 0x42);
        let back = input(
            &RawEvent::Mouse {
                button: 3,
                pressed: true,
                modifiers: NONE,
            },
            0,
        );
        held.track(&a);
        held.track(&a); // auto-repeat: still one hold
        held.track(&b);
        held.track(&back);
        held.track(&b_up);

        let releases = held.take_releases();
        assert_eq!(releases.len(), 2);
        assert!(releases.iter().all(|r| !r.pressed));
        assert!(releases.iter().all(|r| r.modifiers == Modifiers::default()));
        assert!(
            releases
                .iter()
                .any(|r| r.raw_code == a.raw_code && r.mouse_button.is_none())
        );
        assert!(releases.iter().any(|r| r.mouse_button == Some(3)));
        assert!(held.take_releases().is_empty());

        // The dispatcher releases what is held on a lock, then reports it; not on unlock.
        let mut dispatch = Dispatch::default();
        let out = dispatch.event(key(WM_KEYDOWN, 0x41, 0x1E, 0, NONE), |_| 0x41);
        assert!(matches!(&out[..], [BackendOutput::Input(i)] if i.pressed));
        let out = dispatch.event(RawEvent::Session(SessionEvent::Locked), |_| 0);
        assert!(
            matches!(&out[..], [BackendOutput::Input(i), BackendOutput::Session(SessionEvent::Locked)] if !i.pressed)
        );
        let out = dispatch.event(RawEvent::Session(SessionEvent::Unlocked), |_| 0);
        assert_eq!(out, vec![BackendOutput::Session(SessionEvent::Unlocked)]);
        // A lost hook thread: everything held is released.
        let _ = dispatch.event(key(WM_KEYDOWN, 0x41, 0x1E, 0, NONE), |_| 0x41);
        let out = dispatch.event(RawEvent::Lost, |_| 0);
        assert!(matches!(&out[..], [BackendOutput::Input(i)] if !i.pressed));
        assert!(dispatch.release_all().is_empty());
    }

    #[test]
    fn queue_overflow_drops_and_reports_reset() {
        let queue = EventQueue::new();
        let mut out = Vec::new();
        assert!(!queue.drain(&mut out));
        assert!(out.is_empty());

        let down = key(WM_KEYDOWN, 0x41, 0x1E, 0, NONE);
        for _ in 0..QUEUE_CAPACITY {
            assert!(queue.push(down));
        }
        // Full: dropped, and the next drain says so (the dispatcher then releases all).
        assert!(!queue.push(key(WM_KEYUP, 0x41, 0x1E, 0, NONE)));
        assert!(!queue.push(RawEvent::Lost));
        assert!(queue.drain(&mut out));
        assert_eq!(out.len(), QUEUE_CAPACITY);
        assert!(out.iter().all(|e| *e == down));
        // Reported once.
        out.clear();
        assert!(!queue.drain(&mut out));
        assert!(out.is_empty());

        // Every kind of event survives the queue, in order, across the ring's wrap.
        let events = [
            key(
                WM_KEYUP,
                0xA3,
                0x1D,
                LLKHF_EXTENDED,
                Modifiers {
                    ctrl: true,
                    alt: true,
                    shift: true,
                    meta: true,
                },
            ),
            RawEvent::Mouse {
                button: 4,
                pressed: false,
                modifiers: Modifiers { meta: true, ..NONE },
            },
            RawEvent::Session(SessionEvent::Suspending),
            RawEvent::Session(SessionEvent::Unlocked),
            RawEvent::Lost,
        ];
        for round in 0..100 {
            for event in events {
                assert!(queue.push(event), "round {round}");
            }
            assert!(!queue.drain(&mut out));
            assert_eq!(out, events);
            out.clear();
        }
    }

    /// The real hooks on the developer's Windows session (`FLUXER_DESKTOP_TESTS=1`; never
    /// in `cargo xtask ci`): start, one hook per process, stop reports `Stopped` once. It
    /// reads no input: the outputs are counted, never printed.
    #[cfg(windows)]
    #[test]
    fn real_hooks_start_and_stop() {
        use flaxative_core::shell::{BackendKind, BackendStatus};

        use super::super::{BackendError, ShortcutBackend, ShortcutSink};

        if std::env::var("FLUXER_DESKTOP_TESTS").as_deref() != Ok("1") {
            return;
        }
        let (sink, outputs) = ShortcutSink::channel();
        let mut backend = WindowsHookBackend::new();
        backend.start(sink.clone()).expect("the hooks start");
        assert_eq!(
            outputs.recv().expect("a status"),
            BackendOutput::Status(BackendStatus::Started(BackendKind::HookWindows))
        );
        let mut second = WindowsHookBackend::new();
        assert_eq!(second.start(sink), Err(BackendError::StartFailed));
        std::thread::sleep(std::time::Duration::from_millis(200));
        backend.stop();
        backend.stop();
        let stopped = outputs
            .try_iter()
            .filter(|output| *output == BackendOutput::Status(BackendStatus::Stopped))
            .count();
        assert_eq!(stopped, 1);
        // The process's hook is free again.
        let (sink, _outputs) = ShortcutSink::channel();
        second.start(sink).expect("a second run starts");
        second.stop();
    }
}

//! The desktop's appearance preferences (#1201, #1227): its colour scheme, which "System" in
//! Settings → Themes follows, and its reduced-motion preference, which "Sync reduced motion
//! setting with system" in Settings → Accessibility follows. A [`AppearanceReader`] publishes
//! both into `watch` channels, which `apps/flaxative` hands to `flaxative-ui` as
//! `Services::system_scheme` and `Services::reduced_motion`. `None` in a channel means the
//! desktop gave nothing: "System" is then Dark and the sync switch keeps its sentence.
//!
//! What [`Source::System`] reads:
//!
//! - Linux and the BSDs, the XDG settings portal (`org.freedesktop.portal.Settings` on
//!   `org.freedesktop.portal.Desktop`, `ReadOne`, or `Read` on a portal older than version 2,
//!   then its `SettingChanged` signal):
//!   - the colour scheme: `org.freedesktop.appearance` `color-scheme` (`u`): 0 no preference,
//!     1 dark, 2 light; any other number is "no preference", as the portal's documentation
//!     says. Not answered (no portal, no key, another type): unknown.
//!   - reduced motion, from whichever of these the desktop answers; reduced when any of them
//!     says so, not reduced when the ones that answer say not, unknown when none answers:
//!     - `org.freedesktop.appearance` `reduced-motion` (`u`, 1 reduced, any other number not),
//!       the portal's standard key. `xdg-desktop-portal-kde` computes it from kdeglobals'
//!       `[KDE] AnimationDurationFactor` (0 = reduced); `xdg-desktop-portal-gnome` from
//!       `org.gnome.desktop.a11y.interface reduced-motion`;
//!     - `org.gnome.desktop.interface` `enable-animations` (`b`, false = reduced), which the
//!       GNOME and GTK back ends relay (GNOME's "Animations" switch); KDE's does not;
//!     - `org.kde.kdeglobals.KDE` `AnimationDurationFactor` (a string, as KDE's back end
//!       relays every kdeglobals entry; "0" = reduced), for a KDE back end older than its
//!       `reduced-motion` key.
//!
//!   No portal on the bus (or no bus) leaves both unknown; this is logged once, at info,
//!   with the D-Bus error's name only.
//! - Windows: the colour scheme is iced's own report (no channel); reduced motion is
//!   `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)` (animations off = reduced), read at
//!   start and then every [`POLL`], so the shell's read when the window regains the focus
//!   sees the current value.
//! - Anything else: nothing (no channels).
//!
//! [`fake::FakeAppearance`] is what `--devserver` and every test use; [`Source::Bus`] reads a
//! portal on a private bus (the tests' fake portal) and [`Source::Probe`] polls a function
//! (the Windows path's loop, with a test's function). Nothing here is started by a test
//! against the desktop's own session.

pub mod fake;
#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(windows)]
mod win32;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use iced::theme::Mode;
use tokio::sync::watch;

/// Longest wait for one portal answer.
pub const TIMEOUT: Duration = Duration::from_secs(5);

/// How often [`Source::Probe`] (Windows) reads the reduced-motion setting again.
pub const POLL: Duration = Duration::from_secs(2);

/// What the reduced-motion probe of [`Source::Probe`] asks: the setting, or `None` when the
/// system does not answer.
pub type MotionProbe = Arc<dyn Fn() -> Option<bool> + Send + Sync>;

/// Where an [`AppearanceReader`] reads the desktop's preferences.
pub enum Source {
    /// This OS's (see the module).
    System,
    /// The settings portal on the bus at this D-Bus address, instead of the session's: for
    /// tests, on a private bus.
    #[cfg(all(unix, not(target_os = "macos")))]
    Bus(String),
    /// No colour scheme; reduced motion from `reduced_motion`, read at start and every
    /// `every`. Windows' [`Source::System`] is this with `SPI_GETCLIENTAREAANIMATION`.
    Probe {
        reduced_motion: MotionProbe,
        every: Duration,
    },
    /// The fake's values (`--devserver`, tests).
    Fake(fake::FakeAppearance),
    /// Nothing: no channels.
    Nothing,
}

/// Reads the desktop's appearance preferences on a thread of its own until it is stopped
/// ([`AppearanceReader::stop`], or dropped).
pub struct AppearanceReader {
    scheme: Option<watch::Receiver<Option<Mode>>>,
    reduced_motion: Option<watch::Receiver<Option<bool>>>,
    /// Set once the first reads are done (a fake's at once).
    read: Arc<AtomicBool>,
    /// Dropping this tells the thread to end.
    stop: Option<Box<dyn Send>>,
    thread: Option<JoinHandle<()>>,
}

impl AppearanceReader {
    /// Starts reading from `source`.
    #[must_use]
    pub fn start(source: Source) -> Self {
        match source {
            Source::System => system(),
            #[cfg(all(unix, not(target_os = "macos")))]
            Source::Bus(address) => linux::start(Some(address)),
            Source::Probe {
                reduced_motion,
                every,
            } => probe(reduced_motion, every),
            Source::Fake(fake) => {
                let (scheme, reduced_motion) = fake.receivers();
                Self {
                    scheme: Some(scheme),
                    reduced_motion: Some(reduced_motion),
                    read: Arc::new(AtomicBool::new(true)),
                    stop: None,
                    thread: None,
                }
            }
            Source::Nothing => Self {
                scheme: None,
                reduced_motion: None,
                read: Arc::new(AtomicBool::new(true)),
                stop: None,
                thread: None,
            },
        }
    }

    /// The colour scheme (`Services::system_scheme`): `None` where the reader reports none
    /// (Windows and macOS, where iced reports it); a `None` in the channel is unknown.
    #[must_use]
    pub fn scheme(&self) -> Option<watch::Receiver<Option<Mode>>> {
        self.scheme.clone()
    }

    /// The reduced-motion setting (`Services::reduced_motion`): `None` where the reader reads
    /// none; a `None` in the channel is unknown.
    #[must_use]
    pub fn reduced_motion(&self) -> Option<watch::Receiver<Option<bool>>> {
        self.reduced_motion.clone()
    }

    /// Whether the first reads are done (both channels then hold what the desktop answered).
    #[must_use]
    pub fn has_read(&self) -> bool {
        self.read.load(Ordering::Acquire)
    }

    /// Waits up to `limit` for [`Self::has_read`]; answers it.
    #[must_use]
    pub fn wait_read(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        while !self.has_read() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// Ends the reader's thread and waits for it. The channels keep their last values.
    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for AppearanceReader {
    fn drop(&mut self) {
        self.halt();
    }
}

/// [`Source::System`]: this OS's reader.
fn system() -> AppearanceReader {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::start(None)
    }
    #[cfg(windows)]
    {
        probe(Arc::new(win32::reduced_motion), POLL)
    }
    #[cfg(not(any(all(unix, not(target_os = "macos")), windows)))]
    {
        AppearanceReader::start(Source::Nothing)
    }
}

/// [`Source::Probe`]: a thread reading `read` at start and every `every`.
fn probe(read: MotionProbe, every: Duration) -> AppearanceReader {
    let (motion_tx, motion_rx) = watch::channel(read());
    let done = Arc::new(AtomicBool::new(true));
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("appearance".to_owned())
        .spawn(move || {
            // Ends when the reader drops its end of the channel.
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(every)
            {
                publish(&motion_tx, read());
            }
        })
        .map_err(|error| tracing::info!(%error, "no thread for the reduced-motion probe"))
        .ok();
    AppearanceReader {
        scheme: None,
        reduced_motion: Some(motion_rx),
        read: done,
        stop: Some(Box::new(stop)),
        thread,
    }
}

/// Sets `value` into `sender` when it differs from what it holds (no change is signalled
/// otherwise).
fn publish<T: PartialEq>(sender: &watch::Sender<T>, value: T) {
    sender.send_if_modified(|held| {
        if *held == value {
            false
        } else {
            *held = value;
            true
        }
    });
}

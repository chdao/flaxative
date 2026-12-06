//! The session's idle time from the Wayland compositor (`ext-idle-notify-v1`, #1008), for
//! compositors that answer no D-Bus idle method (KDE Plasma on Wayland).
//!
//! The protocol says no duration: it sends `idled` once the seat has had no input for a
//! timeout the client asks for, and `resumed` at the next input. The watcher asks for
//! [`NOTIFY_TIMEOUT`] (5 s) and keeps "idle since": at `idled`, the time of the event less
//! the timeout; at `resumed`, not idle. The idle time is then exact once past the timeout
//! and reads zero below it, so both thresholds the store uses (10 minutes for `idle`, the
//! account's `afk_timeout`, at least a minute) come out right to within the event's
//! delivery.
//!
//! It runs on a connection and a thread of its own (never the window's, never the
//! runtime's): the thread blocks on the connection, [`idle_for`] only reads the state under
//! a lock. It binds `wl_seat` (the first one) and `ext_idle_notifier_v1`, prefers version 2's
//! `get_input_idle_notification` (input only, idle inhibitors such as a playing video ignored)
//! and falls back to version 1's `get_idle_notification`, and reads nothing but `idled` and
//! `resumed`. A lost connection (the compositor restarted) is retried after a pause that
//! doubles up to [`RETRY_MAX`]; a compositor without the protocol or a seat stops the
//! watcher for good. Until it watches, and while it reconnects, it has no answer and the
//! runtime falls back to the client's own windows.
//!
//! The watcher starts on the first question, and only when `WAYLAND_DISPLAY` names a
//! display. [`run`] drives any [`Session`]; the tests drive it with an in-memory one.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// The timeout of the notification: `idled` comes after this long without input.
pub const NOTIFY_TIMEOUT: Duration = Duration::from_secs(5);
/// The first pause before reconnecting.
pub const RETRY_FIRST: Duration = Duration::from_secs(2);
/// The longest pause before reconnecting.
pub const RETRY_MAX: Duration = Duration::from_secs(60);

/// What the compositor sends on the notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    Idled,
    Resumed,
}

/// Which request made the notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `get_input_idle_notification` (version 2): input only.
    Input,
    /// `get_idle_notification` (version 1): idle inhibitors hold it off.
    Plain,
}

/// Why a session could not watch, or stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// The compositor offers no `ext_idle_notifier_v1` (or no seat): not worth retrying.
    NotOffered,
    /// The connection failed or ended.
    Lost(String),
}

/// One connection to the compositor.
pub(crate) trait Session {
    /// Binds the seat and the notifier and creates a notification with `timeout`.
    fn start(&mut self, timeout: Duration) -> Result<Kind, Stop>;
    /// Blocks until the next notice.
    fn next(&mut self) -> Result<Notice, Stop>;
}

/// What the watcher is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Connecting for the first time.
    Starting,
    /// Watching with a notification of this kind.
    Watching(Kind),
    /// The connection was lost; waiting to connect again.
    Reconnecting,
    /// The compositor does not offer the protocol: stopped for good.
    Unavailable,
}

/// The watcher's state, shared with the readers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct State {
    pub(crate) status: Status,
    /// Idle since then; `None` while the user is active.
    idle_since: Option<Instant>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            status: Status::Starting,
            idle_since: None,
        }
    }
}

impl State {
    /// The idle time at `now`; `None` unless watching.
    pub(crate) fn idle_for(&self, now: Instant) -> Option<Duration> {
        match self.status {
            Status::Watching(_) => Some(
                self.idle_since
                    .map_or(Duration::ZERO, |since| now.saturating_duration_since(since)),
            ),
            _ => None,
        }
    }

    /// A notice received at `at`, of a notification with `timeout`.
    fn notice(&mut self, notice: Notice, at: Instant, timeout: Duration) {
        self.idle_since = match notice {
            Notice::Idled => Some(at.checked_sub(timeout).unwrap_or(at)),
            Notice::Resumed => None,
        };
    }

    fn set_status(&mut self, status: Status) {
        self.status = status;
        self.idle_since = None;
    }
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Watches the compositor: connects with `connect`, starts a notification, follows its
/// notices in `state` (stamped with `clock`), and on a lost connection pauses with `pause`
/// and connects again. Returns when the protocol is not offered, or when `pause` returns
/// `false` (tests).
pub(crate) fn run<S: Session>(
    mut connect: impl FnMut() -> Result<S, Stop>,
    state: &Mutex<State>,
    clock: impl Fn() -> Instant,
    mut pause: impl FnMut(Duration) -> bool,
) {
    let mut retry = RETRY_FIRST;
    loop {
        let stop = match connect() {
            Ok(mut session) => match session.start(NOTIFY_TIMEOUT) {
                Ok(kind) => {
                    lock(state).set_status(Status::Watching(kind));
                    tracing::debug!(?kind, "watching the compositor's idle notifications");
                    retry = RETRY_FIRST;
                    loop {
                        match session.next() {
                            Ok(notice) => lock(state).notice(notice, clock(), NOTIFY_TIMEOUT),
                            Err(stop) => break stop,
                        }
                    }
                }
                Err(stop) => stop,
            },
            Err(stop) => stop,
        };
        match stop {
            Stop::NotOffered => {
                tracing::debug!("the compositor offers no ext_idle_notifier_v1");
                lock(state).set_status(Status::Unavailable);
                return;
            }
            Stop::Lost(error) => {
                tracing::debug!(%error, ?retry, "the idle notification connection ended");
                lock(state).set_status(Status::Reconnecting);
                if !pause(retry) {
                    return;
                }
                retry = (retry * 2).min(RETRY_MAX);
            }
        }
    }
}

/// The watcher of this process: started on the first call when `WAYLAND_DISPLAY` is set.
fn watcher() -> Option<&'static Arc<Mutex<State>>> {
    static WATCHER: OnceLock<Option<Arc<Mutex<State>>>> = OnceLock::new();
    WATCHER
        .get_or_init(|| {
            std::env::var_os("WAYLAND_DISPLAY").filter(|display| !display.is_empty())?;
            let state = Arc::new(Mutex::new(State::default()));
            let shared = Arc::clone(&state);
            let spawned = std::thread::Builder::new()
                .name("idle-notify".to_owned())
                .spawn(move || {
                    run(wayland::connect, &shared, Instant::now, |pause| {
                        std::thread::sleep(pause);
                        true
                    });
                });
            match spawned {
                Ok(_) => Some(state),
                Err(error) => {
                    tracing::warn!(%error, "could not start the idle notification thread");
                    None
                }
            }
        })
        .as_ref()
}

/// The session's idle time from the compositor; `None` without a Wayland display, before
/// the watcher watches, while it reconnects, and when the compositor lacks the protocol.
/// Never blocks on the compositor.
#[must_use]
pub fn idle_for() -> Option<Duration> {
    lock(watcher()?).idle_for(Instant::now())
}

/// What the watcher is doing, waiting up to `settle` for its first connection; `None`
/// without a Wayland display (for the debug information).
#[must_use]
pub fn status(settle: Duration) -> Option<Status> {
    let state = watcher()?;
    let deadline = Instant::now() + settle;
    loop {
        let status = lock(state).status;
        if status != Status::Starting || Instant::now() >= deadline {
            return Some(status);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The real session, over `libwayland-client`.
mod wayland {
    use std::collections::VecDeque;
    use std::time::Duration;

    use wayland_client::globals::{BindError, GlobalList, GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_registry::WlRegistry;
    use wayland_client::protocol::wl_seat::WlSeat;
    use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
    use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{
        self, ExtIdleNotificationV1,
    };
    use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

    use super::{Kind, Notice, Session, Stop};

    /// The notices received and not read yet.
    #[derive(Default)]
    struct Inbox(VecDeque<Notice>);

    pub(super) struct Wayland {
        // Kept so the objects stay alive with the connection.
        _connection: Connection,
        globals: GlobalList,
        queue: EventQueue<Inbox>,
        inbox: Inbox,
        objects: Option<(WlSeat, ExtIdleNotifierV1, ExtIdleNotificationV1)>,
    }

    fn lost(error: impl std::fmt::Display) -> Stop {
        Stop::Lost(error.to_string())
    }

    /// A connection of its own to the display `WAYLAND_DISPLAY` names.
    pub(super) fn connect() -> Result<Wayland, Stop> {
        let connection = Connection::connect_to_env().map_err(lost)?;
        let (globals, queue) = registry_queue_init::<Inbox>(&connection).map_err(lost)?;
        Ok(Wayland {
            _connection: connection,
            globals,
            queue,
            inbox: Inbox::default(),
            objects: None,
        })
    }

    impl Session for Wayland {
        fn start(&mut self, timeout: Duration) -> Result<Kind, Stop> {
            let not_offered = |_: BindError| Stop::NotOffered;
            let handle = self.queue.handle();
            let seat: WlSeat = self.globals.bind(&handle, 1..=1, ()).map_err(not_offered)?;
            let notifier: ExtIdleNotifierV1 =
                self.globals.bind(&handle, 1..=2, ()).map_err(not_offered)?;
            let millis = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
            let (notification, kind) = if notifier.version() >= 2 {
                (
                    notifier.get_input_idle_notification(millis, &seat, &handle, ()),
                    Kind::Input,
                )
            } else {
                (
                    notifier.get_idle_notification(millis, &seat, &handle, ()),
                    Kind::Plain,
                )
            };
            self.objects = Some((seat, notifier, notification));
            self.queue.roundtrip(&mut self.inbox).map_err(lost)?;
            Ok(kind)
        }

        fn next(&mut self) -> Result<Notice, Stop> {
            loop {
                if let Some(notice) = self.inbox.0.pop_front() {
                    return Ok(notice);
                }
                self.queue
                    .blocking_dispatch(&mut self.inbox)
                    .map_err(lost)?;
            }
        }
    }

    impl Dispatch<WlRegistry, GlobalListContents> for Inbox {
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

    // The seat's capabilities and name are not read.
    impl Dispatch<WlSeat, ()> for Inbox {
        fn event(
            _: &mut Self,
            _: &WlSeat,
            _: <WlSeat as Proxy>::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    // The notifier has no events.
    impl Dispatch<ExtIdleNotifierV1, ()> for Inbox {
        fn event(
            _: &mut Self,
            _: &ExtIdleNotifierV1,
            _: <ExtIdleNotifierV1 as Proxy>::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<ExtIdleNotificationV1, ()> for Inbox {
        fn event(
            inbox: &mut Self,
            _: &ExtIdleNotificationV1,
            event: ext_idle_notification_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                ext_idle_notification_v1::Event::Idled => inbox.0.push_back(Notice::Idled),
                ext_idle_notification_v1::Event::Resumed => inbox.0.push_back(Notice::Resumed),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    use super::*;

    /// A step of the in-memory compositor: a notice, after the double's clock moved on.
    #[derive(Clone, Debug)]
    enum Step {
        /// The clock moves on by this many seconds, then the notice arrives.
        After(u64, Notice),
        /// The readers look at `state` now (the script's checks).
        Check(fn(&State, Instant)),
    }

    /// One scripted connection.
    struct Script {
        start: Result<Kind, Stop>,
        steps: VecDeque<Step>,
        /// How the connection ends once the steps are done.
        end: Stop,
    }

    struct Double {
        script: Script,
        clock: Rc<Cell<Instant>>,
        state: Arc<Mutex<State>>,
    }

    impl Session for Double {
        fn start(&mut self, timeout: Duration) -> Result<Kind, Stop> {
            assert_eq!(timeout, NOTIFY_TIMEOUT);
            self.script.start.clone()
        }

        fn next(&mut self) -> Result<Notice, Stop> {
            loop {
                match self.script.steps.pop_front() {
                    Some(Step::After(seconds, notice)) => {
                        self.clock
                            .set(self.clock.get() + Duration::from_secs(seconds));
                        return Ok(notice);
                    }
                    Some(Step::Check(check)) => check(&lock(&self.state), self.clock.get()),
                    None => return Err(self.script.end.clone()),
                }
            }
        }
    }

    /// Runs the watcher over `scripts`, one per connection (an `Err` fails to connect);
    /// returns the final state and the pauses taken.
    fn drive(scripts: Vec<Result<Script, Stop>>) -> (State, Vec<Duration>) {
        let clock = Rc::new(Cell::new(Instant::now()));
        let state = Arc::new(Mutex::new(State::default()));
        let mut scripts = VecDeque::from(scripts);
        let mut pauses = Vec::new();
        let connect_clock = Rc::clone(&clock);
        let read_clock = Rc::clone(&clock);
        run(
            || {
                // Out of scripts: a compositor without the protocol ends the run.
                let script = scripts.pop_front().unwrap_or(Err(Stop::NotOffered))?;
                Ok(Double {
                    script,
                    clock: Rc::clone(&connect_clock),
                    state: Arc::clone(&state),
                })
            },
            &state,
            || read_clock.get(),
            |pause| {
                pauses.push(pause);
                pauses.len() < 10
            },
        );
        let state = *lock(&state);
        (state, pauses)
    }

    fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn idle_time_counts_from_the_last_input() {
        let (state, pauses) = drive(vec![Ok(Script {
            start: Ok(Kind::Input),
            steps: VecDeque::from(vec![
                Step::Check(|state, now| {
                    assert_eq!(state.status, Status::Watching(Kind::Input));
                    assert_eq!(state.idle_for(now), Some(Duration::ZERO), "active at first");
                }),
                // Input stopped 5 s before `idled`.
                Step::After(5, Notice::Idled),
                Step::Check(|state, now| {
                    assert_eq!(state.idle_for(now), Some(secs(5)));
                    // 10 minutes after the last input: 595 s after `idled`.
                    assert_eq!(state.idle_for(now + secs(595)), Some(secs(600)));
                }),
                Step::After(700, Notice::Resumed),
                Step::Check(|state, now| assert_eq!(state.idle_for(now), Some(Duration::ZERO))),
                Step::After(30, Notice::Idled),
                Step::Check(|state, now| {
                    let later = now + secs(595);
                    assert_eq!(state.idle_for(later), Some(secs(600)), "the 10 minutes");
                    assert_eq!(state.idle_for(now + secs(55)), Some(secs(60)), "a 60 s afk");
                }),
            ]),
            end: Stop::NotOffered,
        })]);
        assert_eq!(state.status, Status::Unavailable);
        assert!(pauses.is_empty());
    }

    #[test]
    fn version_one_is_used_without_version_two() {
        let (_, _) = drive(vec![Ok(Script {
            start: Ok(Kind::Plain),
            steps: VecDeque::from(vec![Step::Check(|state, now| {
                assert_eq!(state.status, Status::Watching(Kind::Plain));
                assert_eq!(state.idle_for(now), Some(Duration::ZERO));
            })]),
            end: Stop::NotOffered,
        })]);
    }

    #[test]
    fn without_the_protocol_there_is_no_answer() {
        let (state, pauses) = drive(vec![Ok(Script {
            start: Err(Stop::NotOffered),
            steps: VecDeque::new(),
            end: Stop::NotOffered,
        })]);
        assert_eq!(state.status, Status::Unavailable);
        assert_eq!(state.idle_for(Instant::now()), None);
        assert!(pauses.is_empty(), "not retried");
    }

    #[test]
    fn a_lost_connection_is_retried_and_forgets_the_idle_state() {
        let (state, pauses) = drive(vec![
            Ok(Script {
                start: Ok(Kind::Input),
                steps: VecDeque::from(vec![Step::After(5, Notice::Idled)]),
                end: Stop::Lost("compositor restarted".to_owned()),
            }),
            Err(Stop::Lost("no socket yet".to_owned())),
            Ok(Script {
                start: Ok(Kind::Input),
                steps: VecDeque::from(vec![Step::Check(|state, now| {
                    assert_eq!(state.status, Status::Watching(Kind::Input));
                    assert_eq!(state.idle_for(now), Some(Duration::ZERO), "a fresh watch");
                })]),
                end: Stop::Lost("gone again".to_owned()),
            }),
        ]);
        // The second connection failed: the pause doubled; the third watched: it reset.
        assert_eq!(pauses, [RETRY_FIRST, RETRY_FIRST * 2, RETRY_FIRST]);
        assert_eq!(state.status, Status::Unavailable);
        // While reconnecting there is no answer, and the old idle state is gone.
        let mut state = State::default();
        state.set_status(Status::Watching(Kind::Input));
        let now = Instant::now();
        state.notice(Notice::Idled, now, NOTIFY_TIMEOUT);
        state.set_status(Status::Reconnecting);
        assert_eq!(state.idle_for(now), None);
        state.set_status(Status::Watching(Kind::Input));
        assert_eq!(state.idle_for(now), Some(Duration::ZERO));
    }

    #[test]
    fn the_pause_stops_doubling_at_its_maximum() {
        let scripts = (0..12)
            .map(|_| Err(Stop::Lost("refused".to_owned())))
            .collect();
        let (_, pauses) = drive(scripts);
        assert_eq!(pauses.len(), 10);
        assert_eq!(pauses.last(), Some(&RETRY_MAX));
        assert!(pauses.windows(2).all(|pair| pair[1] >= pair[0]));
    }

    #[test]
    fn before_watching_there_is_no_answer() {
        let state = State::default();
        assert_eq!(state.status, Status::Starting);
        assert_eq!(state.idle_for(Instant::now()), None);
        // The shared state is what the readers lock.
        let shared = Arc::new(Mutex::new(state));
        assert_eq!(lock(&shared).idle_for(Instant::now()), None);
    }
}

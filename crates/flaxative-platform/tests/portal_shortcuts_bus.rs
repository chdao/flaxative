//! Spike (Desktop shell 3, #795): the `GlobalShortcuts` portal through `ashpd` 0.14, against a
//! fake `org.freedesktop.portal.Desktop` on a private bus.
//!
//! The client side is the example's own code (`examples/portal_shortcuts.rs`, module `spike`),
//! included here, so what is proven is what the example runs on a real desktop.
//!
//! The fake serves `org.freedesktop.portal.GlobalShortcuts` (version 1 or 2: `CreateSession`,
//! `ListShortcuts`, `BindShortcuts`, `ConfigureShortcuts`, the `Request.Response` signals,
//! `Activated`, `Deactivated`, `ShortcutsChanged`), the session objects, and
//! `org.freedesktop.host.portal.Registry` with the behaviour xdg-desktop-portal 1.22.1 showed
//! when it was run on a private bus (Arch, 2026-11-17):
//!
//! - `Register("flaxative")` without a `flaxative.desktop` it can find fails with
//!   `org.freedesktop.portal.Error.Failed` "Could not register app ID: App info not found for
//!   'flaxative'"; with one it succeeds. A one-element id is accepted.
//! - after a portal method call on the same connection (property reads do not count), or after
//!   a successful `Register`, it fails with "Could not register app ID: Connection already
//!   associated with an application ID".
//!
//! Desktop shell 28 extends the fake (`Session.Closed`) and tests the back end built from the
//! spike, `flaxative_platform::shortcuts::portal::PortalBackend`, in the module `backend`. Needs `dbus-daemon` (Debian/Ubuntu
//! package `dbus`); the bus activates no service, so nothing reaches the desktop.
#![cfg(target_os = "linux")]

#[path = "../examples/portal_shortcuts.rs"]
#[allow(dead_code)]
mod example;

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use example::spike::{
    self, AppIdSource, Assigned, BindOutcome, PortalEvent, SHORTCUTS_INTERFACE, SpikeError,
};
use futures_util::StreamExt;
use zbus::message::Header;
use zbus::wire::{OwnedObjectPath, OwnedVariant, Variant};
use zbus::{Connection, interface};

const DESTINATION: &str = spike::DESTINATION;
const PATH: &str = spike::PATH;
/// How long a test waits for something that is expected. It only bounds a hang, so it is
/// generous for a loaded or parallel CI runner; a test that waits polls and ends on arrival.
const WAIT: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------------------------
// The private bus
// ---------------------------------------------------------------------------------------------

/// A private bus: the daemon is killed when this is dropped.
struct Bus {
    daemon: Child,
    address: String,
    _dir: tempfile::TempDir,
}

impl Bus {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        // No <servicedir>: nothing is activated, the desktop's portal included.
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
            dir.path().display()
        );
        let config_path = dir.path().join("bus.conf");
        std::fs::write(&config_path, config).expect("write bus config");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config_path.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("dbus-daemon runs (Debian/Ubuntu package `dbus`)");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("stdout"))
            .read_line(&mut address)
            .expect("the bus address");
        let address = address.trim().to_owned();
        assert!(!address.is_empty(), "dbus-daemon printed no address");
        Self {
            daemon,
            address,
            _dir: dir,
        }
    }

    fn connect(&self) -> Connection {
        zbus::block_on(zbus::connection::Builder::address(self.address.as_str()).build())
            .expect("connect to the private bus")
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

// ---------------------------------------------------------------------------------------------
// The fake portal
// ---------------------------------------------------------------------------------------------

/// How the fake answers `BindShortcuts`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BindAnswer {
    /// Success, every shortcut assigned its preferred trigger (as its trigger description).
    Assign,
    /// Success with no shortcuts (what a desktop answers when the user closed the dialog
    /// without assigning anything), nothing stored.
    Empty,
    /// The user cancelled (response 1).
    Cancel,
    /// No answer: the user keeps the desktop's dialog open.
    Hang,
    /// The session is closed, then the bind answered (response 2) about the dead session.
    CloseThenDeny,
}

/// How `ConfigureShortcuts` answers on version 2 (version 1 has no such method).
#[derive(Clone, Copy)]
enum ConfigureAnswer {
    /// The dialog opens.
    Open,
    /// `org.freedesktop.DBus.Error.UnknownMethod`: a version 2 portal whose desktop lacks it.
    UnknownMethod,
    /// `org.freedesktop.portal.Error.Failed`.
    Failed,
}

#[derive(Clone, Copy)]
struct Config {
    version: u32,
    desktop_entry: bool,
    bind: BindAnswer,
    configure: ConfigureAnswer,
    /// The response code of `ListShortcuts` (non-zero: no results).
    list_code: u32,
    /// How many `Register` calls fail with a passing `org.freedesktop.portal.Error.Failed`
    /// before it answers as usual.
    register_failures: u32,
    /// `Session.Close` never answers (a portal that hangs).
    close_hangs: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 2,
            desktop_entry: true,
            bind: BindAnswer::Assign,
            configure: ConfigureAnswer::Open,
            list_code: 0,
            register_failures: 0,
            close_hangs: false,
        }
    }
}

#[derive(Default)]
struct State {
    /// Every method call, in order: `Register <id>`, `CreateSession`, `ListShortcuts`,
    /// `BindShortcuts <id>=<trigger> …`, `ConfigureShortcuts`, `Session.Close`.
    calls: Vec<String>,
    /// Connections that have an app id (registered, or by a portal method call).
    associated: HashSet<String>,
    /// Session path → its owner's unique name.
    sessions: Vec<(String, String)>,
    /// What the desktop has stored: id, description, trigger description.
    stored: Vec<(String, String, String)>,
    /// `Register` calls failed on purpose ([`Config::register_failures`]).
    register_failed: u32,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.portal.Error")]
enum PortalFailure {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
    NotFound(String),
}

/// `ConfigureShortcuts`'s errors, under the names a real portal sends (a `#[zbus(error)]`
/// variant goes out as `org.freedesktop.zbus.Error`).
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop")]
enum ConfigureFailure {
    #[zbus(error)]
    ZBus(zbus::Error),
    #[zbus(name = "DBus.Error.UnknownMethod")]
    UnknownMethod(String),
    #[zbus(name = "portal.Error.Failed")]
    Failed(String),
    #[zbus(name = "portal.Error.NotFound")]
    NotFound(String),
}

fn sender(header: &Header<'_>) -> String {
    header
        .sender()
        .map(|sender| sender.as_str().to_owned())
        .unwrap_or_default()
}

/// `/org/freedesktop/portal/desktop/<kind>/<sender without ':' and with '.' as '_'>/<token>`.
fn handle_path(
    kind: &str,
    sender: &str,
    options: &HashMap<String, OwnedVariant>,
    key: &str,
) -> String {
    let token = options
        .get(key)
        .and_then(|value| String::try_from(value.try_clone().ok()?).ok())
        .unwrap_or_else(|| "t".to_owned());
    let sender = sender.trim_start_matches(':').replace('.', "_");
    format!("{PATH}/{kind}/{sender}/{token}")
}

/// `a(sa{sv})` as the portal lists shortcuts.
fn shortcut_list(
    stored: &[(String, String, String)],
) -> Vec<(String, HashMap<String, OwnedVariant>)> {
    stored
        .iter()
        .map(|(id, description, trigger)| {
            let mut info = HashMap::new();
            info.insert(
                "description".to_owned(),
                OwnedVariant::try_from(Variant::from(description.as_str())).expect("variant"),
            );
            info.insert(
                "trigger_description".to_owned(),
                OwnedVariant::try_from(Variant::from(trigger.as_str())).expect("variant"),
            );
            (id.clone(), info)
        })
        .collect()
}

/// Emits `Request.Response(code, results)` to `sender` on `request`.
async fn respond(
    conn: &Connection,
    sender: &str,
    request: &str,
    code: u32,
    results: HashMap<&str, Variant<'_>>,
) -> Result<(), zbus::Error> {
    conn.emit_signal(
        Some(sender),
        request,
        "org.freedesktop.portal.Request",
        "Response",
        &(code, results),
    )
    .await
}

struct Registry {
    state: Arc<Mutex<State>>,
    config: Config,
}

#[interface(name = "org.freedesktop.host.portal.Registry")]
impl Registry {
    async fn register(
        &self,
        #[zbus(header)] header: Header<'_>,
        app_id: String,
        _options: HashMap<String, OwnedVariant>,
    ) -> Result<(), PortalFailure> {
        let sender = sender(&header);
        let mut state = self.state.lock().expect("state");
        state.calls.push(format!("Register {app_id}"));
        if state.register_failed < self.config.register_failures {
            state.register_failed += 1;
            return Err(PortalFailure::Failed(
                "Could not register app ID: try again".to_owned(),
            ));
        }
        if state.associated.contains(&sender) {
            return Err(PortalFailure::Failed(
                "Could not register app ID: Connection already associated with an application ID"
                    .to_owned(),
            ));
        }
        if !(self.config.desktop_entry && app_id == spike::APP_ID) {
            return Err(PortalFailure::Failed(format!(
                "Could not register app ID: App info not found for '{app_id}'"
            )));
        }
        state.associated.insert(sender);
        Ok(())
    }
}

struct Shortcuts {
    state: Arc<Mutex<State>>,
    config: Config,
}

impl Shortcuts {
    /// A portal method call: the connection gets an app id if it had none.
    fn called(&self, sender: &str, call: String) {
        let mut state = self.state.lock().expect("state");
        state.associated.insert(sender.to_owned());
        state.calls.push(call);
    }

    fn known_session(&self, session: &OwnedObjectPath) -> Result<(), PortalFailure> {
        let state = self.state.lock().expect("state");
        if state
            .sessions
            .iter()
            .any(|(path, _)| path == session.as_str())
        {
            Ok(())
        } else {
            Err(PortalFailure::NotFound("Invalid session".to_owned()))
        }
    }
}

#[interface(name = "org.freedesktop.portal.GlobalShortcuts")]
impl Shortcuts {
    async fn create_session(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        options: HashMap<String, OwnedVariant>,
    ) -> Result<OwnedObjectPath, PortalFailure> {
        let sender = sender(&header);
        self.called(&sender, "CreateSession".to_owned());
        let request = handle_path("request", &sender, &options, "handle_token");
        let session = handle_path("session", &sender, &options, "session_handle_token");
        server
            .at(
                session.as_str(),
                FakeSession {
                    state: Arc::clone(&self.state),
                    hangs: self.config.close_hangs,
                },
            )
            .await?;
        self.state
            .lock()
            .expect("state")
            .sessions
            .push((session.clone(), sender.clone()));
        // A string, as xdg-desktop-portal answers (not an object path).
        let results = HashMap::from([("session_handle", Variant::from(session.as_str()))]);
        respond(conn, &sender, &request, 0, results).await?;
        Ok(OwnedObjectPath::try_from(request)?)
    }

    async fn list_shortcuts(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        session: OwnedObjectPath,
        options: HashMap<String, OwnedVariant>,
    ) -> Result<OwnedObjectPath, PortalFailure> {
        let sender = sender(&header);
        self.called(&sender, "ListShortcuts".to_owned());
        self.known_session(&session)?;
        let request = handle_path("request", &sender, &options, "handle_token");
        if self.config.list_code == 0 {
            let listed = shortcut_list(&self.state.lock().expect("state").stored);
            let results = HashMap::from([("shortcuts", Variant::from(listed))]);
            respond(conn, &sender, &request, 0, results).await?;
        } else {
            respond(
                conn,
                &sender,
                &request,
                self.config.list_code,
                HashMap::new(),
            )
            .await?;
        }
        Ok(OwnedObjectPath::try_from(request)?)
    }

    async fn bind_shortcuts(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        session: OwnedObjectPath,
        shortcuts: Vec<(String, HashMap<String, OwnedVariant>)>,
        _parent_window: String,
        options: HashMap<String, OwnedVariant>,
    ) -> Result<OwnedObjectPath, PortalFailure> {
        let sender = sender(&header);
        let text = |info: &HashMap<String, OwnedVariant>, key: &str| {
            info.get(key)
                .and_then(|value| String::try_from(value.try_clone().ok()?).ok())
                .unwrap_or_default()
        };
        let asked: Vec<(String, String, String)> = shortcuts
            .iter()
            .map(|(id, info)| {
                (
                    id.clone(),
                    text(info, "description"),
                    text(info, "preferred_trigger"),
                )
            })
            .collect();
        let call = asked
            .iter()
            .map(|(id, description, trigger)| format!(" {id}={trigger} ({description})"))
            .collect::<String>();
        self.called(&sender, format!("BindShortcuts{call}"));
        self.known_session(&session)?;
        let request = handle_path("request", &sender, &options, "handle_token");
        match self.config.bind {
            BindAnswer::Assign => {
                self.state.lock().expect("state").stored = asked.clone();
                let results = HashMap::from([("shortcuts", Variant::from(shortcut_list(&asked)))]);
                respond(conn, &sender, &request, 0, results).await?;
            }
            BindAnswer::Empty => respond(conn, &sender, &request, 0, HashMap::new()).await?,
            BindAnswer::Cancel => respond(conn, &sender, &request, 1, HashMap::new()).await?,
            BindAnswer::Hang => {}
            BindAnswer::CloseThenDeny => {
                let details: HashMap<&str, Variant<'_>> = HashMap::new();
                conn.emit_signal(
                    Some(sender.as_str()),
                    session.as_str(),
                    "org.freedesktop.portal.Session",
                    "Closed",
                    &(details,),
                )
                .await?;
                // The loss reaches the back end before the answer (with room for a loaded
                // CI runner).
                std::thread::sleep(Duration::from_secs(2));
                respond(conn, &sender, &request, 2, HashMap::new()).await?;
            }
        }
        Ok(OwnedObjectPath::try_from(request)?)
    }

    async fn configure_shortcuts(
        &self,
        #[zbus(header)] header: Header<'_>,
        session: OwnedObjectPath,
        _parent_window: String,
        _options: HashMap<String, OwnedVariant>,
    ) -> Result<(), ConfigureFailure> {
        self.called(&sender(&header), "ConfigureShortcuts".to_owned());
        if self.config.version < 2 {
            return Err(ConfigureFailure::UnknownMethod(
                "No ConfigureShortcuts in version 1".to_owned(),
            ));
        }
        match self.config.configure {
            ConfigureAnswer::Open => self
                .known_session(&session)
                .map_err(|_| ConfigureFailure::NotFound("Invalid session".to_owned())),
            ConfigureAnswer::UnknownMethod => Err(ConfigureFailure::UnknownMethod(
                "Not implemented".to_owned(),
            )),
            ConfigureAnswer::Failed => {
                Err(ConfigureFailure::Failed("Could not configure".to_owned()))
            }
        }
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        self.config.version
    }
}

struct FakeSession {
    state: Arc<Mutex<State>>,
    hangs: bool,
}

#[interface(name = "org.freedesktop.portal.Session")]
impl FakeSession {
    async fn close(&self) {
        self.state
            .lock()
            .expect("state")
            .calls
            .push("Session.Close".to_owned());
        if self.hangs {
            std::future::pending::<()>().await;
        }
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

/// The fake `org.freedesktop.portal.Desktop`, serving until [`FakePortal::stop`] or the end of
/// the test.
struct FakePortal {
    conn: Connection,
    state: Arc<Mutex<State>>,
}

impl FakePortal {
    fn start(bus: &Bus, config: Config) -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        let conn = zbus::block_on(async {
            zbus::connection::Builder::address(bus.address.as_str())
                .serve_at(
                    PATH,
                    Registry {
                        state: Arc::clone(&state),
                        config,
                    },
                )
                .serve_at(
                    PATH,
                    Shortcuts {
                        state: Arc::clone(&state),
                        config,
                    },
                )
                .name(DESTINATION)
                .build()
                .await
        })
        .expect("the fake portal is up");
        Self { conn, state }
    }

    fn calls(&self) -> Vec<String> {
        self.state.lock().expect("state").calls.clone()
    }

    /// The session's path and owner.
    fn session(&self) -> (String, String) {
        self.state
            .lock()
            .expect("state")
            .sessions
            .last()
            .cloned()
            .expect("a session")
    }

    /// `Activated` or `Deactivated` for `id`, sent to the session's owner as the portal does.
    fn shortcut_signal(&self, member: &str, session: &str, owner: &str, id: &str) {
        let options: HashMap<&str, Variant<'_>> = HashMap::new();
        let path = zbus::wire::ObjectPath::try_from(session).expect("session path");
        zbus::block_on(self.conn.emit_signal(
            Some(owner),
            PATH,
            SHORTCUTS_INTERFACE,
            member,
            &(path, id, 1_000_u64, options),
        ))
        .expect("emit");
    }

    fn press(&self, id: &str) {
        let (session, owner) = self.session();
        self.shortcut_signal("Activated", &session, &owner, id);
    }

    fn release(&self, id: &str) {
        let (session, owner) = self.session();
        self.shortcut_signal("Deactivated", &session, &owner, id);
    }

    /// `Deactivated` then `Activated` for `id`, back to back on one write path (KDE bug 484525:
    /// another key tapped during a hold).
    fn release_and_press(&self, id: &str) {
        let (session, owner) = self.session();
        let options: HashMap<&str, Variant<'_>> = HashMap::new();
        let path = zbus::wire::ObjectPath::try_from(session.as_str()).expect("session path");
        zbus::block_on(async {
            for member in ["Deactivated", "Activated"] {
                self.conn
                    .emit_signal(
                        Some(owner.as_str()),
                        PATH,
                        SHORTCUTS_INTERFACE,
                        member,
                        &(&path, id, 1_000_u64, &options),
                    )
                    .await?;
            }
            Ok::<(), zbus::Error>(())
        })
        .expect("emit");
    }

    /// The user gave `id` another trigger in the desktop's settings.
    fn change(&self, id: &str, trigger: &str) {
        let (session, owner) = self.session();
        let changed = {
            let mut state = self.state.lock().expect("state");
            for shortcut in &mut state.stored {
                if shortcut.0 == id {
                    shortcut.2 = trigger.to_owned();
                }
            }
            let changed: Vec<_> = state
                .stored
                .iter()
                .filter(|shortcut| shortcut.0 == id)
                .cloned()
                .collect();
            shortcut_list(&changed)
        };
        let path = zbus::wire::ObjectPath::try_from(session.as_str()).expect("session path");
        zbus::block_on(self.conn.emit_signal(
            Some(owner.as_str()),
            PATH,
            SHORTCUTS_INTERFACE,
            "ShortcutsChanged",
            &(path, changed),
        ))
        .expect("emit");
    }

    /// The portal closes the session (`org.freedesktop.portal.Session.Closed`), as a desktop
    /// does when it ends it.
    fn close_session(&self) {
        let (session, owner) = self.session();
        let details: HashMap<&str, Variant<'_>> = HashMap::new();
        zbus::block_on(self.conn.emit_signal(
            Some(owner.as_str()),
            session.as_str(),
            "org.freedesktop.portal.Session",
            "Closed",
            &(details,),
        ))
        .expect("emit");
    }

    /// The portal process ends: its name goes, its sessions with it.
    fn stop(self) {
        zbus::block_on(async {
            let _ = self.conn.release_name(DESTINATION).await;
            let _ = self.conn.close().await;
        });
    }
}

// ---------------------------------------------------------------------------------------------
// The client side
// ---------------------------------------------------------------------------------------------

fn open(conn: &Connection, register: bool) -> spike::Portal {
    zbus::block_on(spike::open(conn, register)).expect("the session opens")
}

/// The portal's events, forwarded to a channel by a thread of their own.
fn events(portal: &spike::Portal, conn: &Connection) -> mpsc::Receiver<PortalEvent> {
    let mut stream = zbus::block_on(portal.events(conn)).expect("subscribed");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        zbus::block_on(async move {
            while let Some(event) = stream.next().await {
                if tx.send(event).is_err() {
                    break;
                }
            }
        });
    });
    rx
}

fn next(events: &mpsc::Receiver<PortalEvent>) -> PortalEvent {
    events.recv_timeout(WAIT).expect("an event from the portal")
}

fn ids(shortcuts: &[Assigned]) -> Vec<&str> {
    shortcuts
        .iter()
        .map(|shortcut| shortcut.id.as_str())
        .collect()
}

const MUTE: &str = "voice_toggle_mute";
const PTT: &str = "voice_push_to_talk";

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[test]
fn registers_before_first_call() {
    let bus = Bus::start();
    let fake = FakePortal::start(&bus, Config::default());
    let conn = bus.connect();
    let portal = open(&conn, true);
    assert_eq!(portal.app_id, Some(AppIdSource::Registered));
    assert_eq!(portal.version, 2);
    let calls = fake.calls();
    assert_eq!(
        calls.first().map(String::as_str),
        Some("Register flaxative"),
        "{calls:?}"
    );
    assert_eq!(
        calls.get(1).map(String::as_str),
        Some("CreateSession"),
        "{calls:?}"
    );
    assert!(
        portal
            .session_path
            .as_str()
            .starts_with("/org/freedesktop/portal/desktop/session/"),
        "{}",
        portal.session_path.as_str()
    );

    // Registering again, or after any portal method call, is refused (xdg-desktop-portal
    // 1.22.1: "Connection already associated with an application ID"): the registration has
    // to be the connection's first portal call.
    let again = zbus::block_on(spike::register(&conn, spike::APP_ID)).expect("an answer");
    assert_eq!(again, AppIdSource::AlreadyAssociated);
    let late = bus.connect();
    let _unregistered = open(&late, false);
    let refused = zbus::block_on(spike::register(&late, spike::APP_ID)).expect("an answer");
    assert_eq!(refused, AppIdSource::AlreadyAssociated);
}

#[test]
fn register_without_desktop_entry_is_refused_and_the_session_still_opens() {
    let bus = Bus::start();
    let fake = FakePortal::start(
        &bus,
        Config {
            desktop_entry: false,
            ..Config::default()
        },
    );
    let conn = bus.connect();
    let portal = open(&conn, true);
    assert_eq!(portal.app_id, Some(AppIdSource::NoDesktopEntry));
    assert_eq!(fake.calls()[..2], ["Register flaxative", "CreateSession"]);
}

#[test]
fn register_errors_are_classified() {
    use spike::classify_register_error as classify;
    let failed = spike::PORTAL_FAILED;
    assert!(matches!(
        classify("org.freedesktop.DBus.Error.ServiceUnknown", ""),
        Err(SpikeError::NoPortal)
    ));
    assert!(matches!(
        classify("org.freedesktop.DBus.Error.UnknownMethod", ""),
        Ok(AppIdSource::NoRegistry)
    ));
    assert!(matches!(
        classify(
            failed,
            "Could not register app ID: Connection already associated with an application ID"
        ),
        Ok(AppIdSource::AlreadyAssociated)
    ));
    assert!(matches!(
        classify(
            failed,
            "Could not register app ID: App info not found for 'flaxative'"
        ),
        Ok(AppIdSource::NoDesktopEntry)
    ));
    assert!(matches!(
        classify(failed, "other"),
        Ok(AppIdSource::Refused)
    ));
}

#[test]
fn register_on_a_bus_without_portal_reports_no_portal() {
    let bus = Bus::start();
    let conn = bus.connect();
    let answer = zbus::block_on(spike::register(&conn, spike::APP_ID));
    assert!(matches!(answer, Err(SpikeError::NoPortal)), "{answer:?}");
}

#[test]
fn bind_then_activated_and_deactivated() {
    let bus = Bus::start();
    let fake = FakePortal::start(&bus, Config::default());
    let conn = bus.connect();
    let portal = open(&conn, true);
    assert!(zbus::block_on(portal.list()).expect("listed").is_empty());

    let outcome = zbus::block_on(portal.bind(&spike::definitions(Some("F9")))).expect("bound");
    let BindOutcome::Bound(bound) = outcome else {
        panic!("not bound: {outcome:?}");
    };
    assert_eq!(ids(&bound), [MUTE, PTT]);
    let calls = fake.calls();
    assert!(
        calls.contains(
            &"BindShortcuts voice_toggle_mute=CTRL+SHIFT+m (Toggle mute) \
              voice_push_to_talk=F9 (Push to talk)"
                .to_owned()
        ),
        "{calls:?}"
    );
    // Listed afterwards, as the desktop stored them.
    assert_eq!(
        ids(&zbus::block_on(portal.list()).expect("listed")),
        [MUTE, PTT]
    );

    let events = events(&portal, &conn);
    // Another session's signal (another client) is not ours.
    let (_, owner) = fake.session();
    fake.shortcut_signal(
        "Activated",
        "/org/freedesktop/portal/desktop/session/1_99/other",
        &owner,
        MUTE,
    );
    fake.press(PTT);
    fake.release(PTT);
    fake.press(MUTE);
    assert_eq!(next(&events), PortalEvent::Pressed(PTT.to_owned()));
    assert_eq!(next(&events), PortalEvent::Released(PTT.to_owned()));
    assert_eq!(next(&events), PortalEvent::Pressed(MUTE.to_owned()));
}

#[test]
fn bind_without_trigger_for_push_to_talk_sends_none() {
    let bus = Bus::start();
    let fake = FakePortal::start(&bus, Config::default());
    let conn = bus.connect();
    let portal = open(&conn, true);
    // No default for push-to-talk, as the original; an invalid trigger is dropped.
    for ptt in [None, Some("Ctrl+F9"), Some("CTRL+")] {
        zbus::block_on(portal.bind(&spike::definitions(ptt))).expect("bound");
    }
    let binds: Vec<String> = fake
        .calls()
        .into_iter()
        .filter(|call| call.starts_with("BindShortcuts"))
        .collect();
    assert_eq!(binds.len(), 3);
    for bind in binds {
        assert!(
            bind.ends_with("voice_push_to_talk= (Push to talk)"),
            "{bind}"
        );
    }
}

#[test]
fn empty_bind_answer_is_denied() {
    let bus = Bus::start();
    let fake = FakePortal::start(
        &bus,
        Config {
            bind: BindAnswer::Empty,
            ..Config::default()
        },
    );
    let conn = bus.connect();
    let portal = open(&conn, true);
    let outcome = zbus::block_on(portal.bind(&spike::definitions(None))).expect("answered");
    assert_eq!(outcome, BindOutcome::Denied);
    // An empty success is checked with a list, as the original's `bind_step`.
    let calls = fake.calls();
    assert_eq!(
        calls.last().map(String::as_str),
        Some("ListShortcuts"),
        "{calls:?}"
    );
}

#[test]
fn empty_bind_answer_with_stored_shortcuts_is_bound() {
    let bus = Bus::start();
    let fake = FakePortal::start(
        &bus,
        Config {
            bind: BindAnswer::Empty,
            ..Config::default()
        },
    );
    fake.state.lock().expect("state").stored = vec![(
        MUTE.to_owned(),
        "Toggle mute".to_owned(),
        "Ctrl+Shift+M".to_owned(),
    )];
    let conn = bus.connect();
    let portal = open(&conn, true);
    let outcome = zbus::block_on(portal.bind(&spike::definitions(None))).expect("answered");
    let BindOutcome::Bound(bound) = outcome else {
        panic!("not bound: {outcome:?}");
    };
    assert_eq!(ids(&bound), [MUTE]);
}

#[test]
fn cancelled_bind_is_cancelled() {
    let bus = Bus::start();
    let _fake = FakePortal::start(
        &bus,
        Config {
            bind: BindAnswer::Cancel,
            ..Config::default()
        },
    );
    let conn = bus.connect();
    let portal = open(&conn, true);
    let outcome = zbus::block_on(portal.bind(&spike::definitions(None))).expect("answered");
    assert_eq!(outcome, BindOutcome::Cancelled);
}

#[test]
fn shortcuts_changed_reported() {
    let bus = Bus::start();
    let fake = FakePortal::start(&bus, Config::default());
    let conn = bus.connect();
    let portal = open(&conn, true);
    zbus::block_on(portal.bind(&spike::definitions(None))).expect("bound");
    let events = events(&portal, &conn);
    fake.change(PTT, "F9");
    let changed = next(&events);
    let PortalEvent::Changed(shortcuts) = &changed else {
        panic!("not a change: {changed:?}");
    };
    assert_eq!(
        shortcuts,
        &[Assigned {
            id: PTT.to_owned(),
            trigger: Some("F9".to_owned()),
        }]
    );
    // Triggers are key names: never in `Debug` (spec §12).
    let printed = format!("{changed:?} {:?}", spike::definitions(Some("F9")));
    assert!(!printed.contains("F9"), "{printed}");
    assert!(!printed.contains("CTRL"), "{printed}");
}

#[test]
fn configure_only_on_v2() {
    for version in [1, 2] {
        let bus = Bus::start();
        let fake = FakePortal::start(
            &bus,
            Config {
                version,
                ..Config::default()
            },
        );
        let conn = bus.connect();
        let portal = open(&conn, true);
        assert_eq!(portal.version, version);
        let configured = zbus::block_on(portal.configure());
        let asked = fake.calls().iter().any(|call| call == "ConfigureShortcuts");
        if version == 1 {
            // ashpd refuses before calling.
            assert!(
                matches!(
                    configured,
                    Err(SpikeError::Portal(ashpd::Error::RequiresVersion(2, 1)))
                ),
                "{configured:?}"
            );
            assert!(!asked);
        } else {
            configured.expect("configured");
            assert!(asked);
        }
    }
}

#[test]
fn portal_restart_detected() {
    let bus = Bus::start();
    let fake = FakePortal::start(&bus, Config::default());
    let conn = bus.connect();
    let portal = open(&conn, true);
    zbus::block_on(portal.bind(&spike::definitions(None))).expect("bound");
    let events = events(&portal, &conn);

    fake.stop();
    assert_eq!(next(&events), PortalEvent::PortalLost);
    let restarted = FakePortal::start(&bus, Config::default());
    assert_eq!(next(&events), PortalEvent::PortalAppeared);

    // The same connection registers again (the new portal has no app id for it; registering
    // must come before anything else is asked of the new portal) and opens a new session.
    let reopened = open(&conn, true);
    assert_eq!(reopened.app_id, Some(AppIdSource::Registered));
    assert_ne!(reopened.session_path, portal.session_path);
    // The old session did not survive: the new portal does not know it.
    let listed = zbus::block_on(portal.list());
    assert!(listed.is_err(), "{listed:?}");
    assert_eq!(
        restarted.calls()[..2],
        ["Register flaxative", "CreateSession"]
    );
}

// ---------------------------------------------------------------------------------------------
// The portal back end (Desktop shell 28): `flaxative_platform::shortcuts::portal`
// ---------------------------------------------------------------------------------------------

mod backend {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use flaxative_core::shell::{
        BackendKind, BackendStatus, KeyCombo, PortalBindOutcome, PortalLoss, PortalOpenFailure,
        PortalShortcut, PortalUpdate as Shell, ShortcutAction, ShortcutEvent,
    };
    use flaxative_platform::shortcuts::portal::{
        HOLD_RELEASE_DEBOUNCE, OPEN_TIMEOUT, PortalBackend, REGISTER_RETRY_DELAYS,
        SESSION_HANDLE_TOKEN, TEARDOWN_TIMEOUT,
    };
    use flaxative_platform::shortcuts::{
        BackendOutput, PortalUpdate, ShortcutBackend, ShortcutSink,
    };

    use super::{BindAnswer, Bus, Config, ConfigureAnswer, FakePortal, MUTE, PTT, WAIT};

    /// Long enough for a signal to cross the private bus and the back end's threads.
    const QUIET: Duration = Duration::from_millis(400);

    struct Running {
        backend: PortalBackend,
        outputs: mpsc::Receiver<BackendOutput>,
    }

    impl Running {
        /// Started on `bus`; `Started(Portal)` is checked and consumed.
        fn start(bus: &Bus) -> Self {
            let mut backend = PortalBackend::on_bus(bus.address.as_str());
            assert_eq!(backend.kind(), BackendKind::Portal);
            let (sink, outputs) = ShortcutSink::channel();
            backend.start(sink).expect("the back end starts");
            let running = Self { backend, outputs };
            assert_eq!(
                running.next(),
                BackendOutput::Status(BackendStatus::Started(BackendKind::Portal))
            );
            running
        }

        fn next(&self) -> BackendOutput {
            self.outputs
                .recv_timeout(WAIT)
                .expect("an output from the back end")
        }

        /// The next portal update for core.
        fn update(&self) -> Shell {
            match self.next() {
                BackendOutput::Portal(PortalUpdate::Shell(update)) => update,
                other => panic!("not a portal update: {other:?}"),
            }
        }

        fn event(&self) -> ShortcutEvent {
            match self.next() {
                BackendOutput::Event(event) => event,
                other => panic!("not a shortcut event: {other:?}"),
            }
        }

        /// Nothing arrives for a while.
        fn quiet(&self) {
            if let Ok(output) = self.outputs.recv_timeout(QUIET) {
                panic!("unexpected output: {output:?}");
            }
        }

        /// Opens, and returns what `Opened` said.
        fn opened(&self) -> (u32, bool, Vec<PortalShortcut>) {
            match self.update() {
                Shell::Opened {
                    version,
                    registered,
                    listed,
                } => (version, registered, listed),
                other => panic!("not opened: {other:?}"),
            }
        }
    }

    fn press(action: ShortcutAction) -> ShortcutEvent {
        ShortcutEvent {
            action,
            pressed: true,
        }
    }

    fn release(action: ShortcutAction) -> ShortcutEvent {
        ShortcutEvent {
            action,
            pressed: false,
        }
    }

    fn global(key: &str, code: &str, ctrl: bool, shift: bool) -> KeyCombo {
        KeyCombo {
            code: Some(code.to_owned()),
            key: key.to_owned(),
            ctrl,
            shift,
            global: true,
            ..KeyCombo::default()
        }
    }

    /// Opened and bound (the fake assigns the preferred triggers).
    fn bound(bus: &Bus) -> Running {
        let mut running = Running::start(bus);
        running.opened();
        running.backend.set_bindings(&[
            (ShortcutAction::ToggleMute, global("M", "KeyM", true, true)),
            (ShortcutAction::PushToTalk, global("F9", "F9", false, false)),
        ]);
        running.backend.portal_bind();
        assert!(matches!(
            running.update(),
            Shell::Bind(PortalBindOutcome::Bound(_))
        ));
        running
    }

    #[test]
    fn registers_then_creates_session() {
        let bus = Bus::start();
        let fake = FakePortal::start(&bus, Config::default());
        let mut running = Running::start(&bus);
        let (version, registered, listed) = running.opened();
        assert_eq!((version, registered), (2, true));
        assert!(listed.is_empty());
        assert_eq!(
            fake.calls()[..3],
            ["Register flaxative", "CreateSession", "ListShortcuts"]
        );
        running.backend.stop();
        assert_eq!(
            running.next(),
            BackendOutput::Status(BackendStatus::Stopped)
        );
        running.backend.stop();
        running.quiet();
    }

    #[test]
    fn unregistered_is_reported_and_the_session_still_opens() {
        let bus = Bus::start();
        let fake = FakePortal::start(
            &bus,
            Config {
                desktop_entry: false,
                ..Config::default()
            },
        );
        let running = Running::start(&bus);
        let (version, registered, _) = running.opened();
        assert_eq!((version, registered), (2, false));
        // `org.freedesktop.portal.Error.Failed` is retried over `REGISTER_RETRY_DELAYS`.
        assert_eq!(
            fake.calls()[..5],
            [
                "Register flaxative",
                "Register flaxative",
                "Register flaxative",
                "Register flaxative",
                "CreateSession"
            ]
        );
    }

    #[test]
    fn register_failure_is_retried() {
        let bus = Bus::start();
        let fake = FakePortal::start(
            &bus,
            Config {
                register_failures: 2,
                ..Config::default()
            },
        );
        let started = Instant::now();
        let running = Running::start(&bus);
        let (_, registered, _) = running.opened();
        assert!(registered);
        assert!(started.elapsed() >= REGISTER_RETRY_DELAYS[0] + REGISTER_RETRY_DELAYS[1]);
        assert_eq!(
            fake.calls()[..4],
            [
                "Register flaxative",
                "Register flaxative",
                "Register flaxative",
                "CreateSession"
            ]
        );
    }

    #[test]
    fn non_zero_list_answer_is_an_empty_list() {
        let bus = Bus::start();
        let _fake = FakePortal::start(
            &bus,
            Config {
                list_code: 2,
                bind: BindAnswer::Empty,
                ..Config::default()
            },
        );
        let mut running = Running::start(&bus);
        let (version, _, listed) = running.opened();
        assert_eq!(version, 2);
        assert!(listed.is_empty());
        // An empty bind answer checked with a list that answers non-zero: nothing listed.
        running.backend.portal_bind();
        assert_eq!(running.update(), Shell::Bind(PortalBindOutcome::Denied));
    }

    #[test]
    fn listed_shortcuts_are_reported_on_open() {
        let bus = Bus::start();
        let fake = FakePortal::start(&bus, Config::default());
        fake.state.lock().expect("state").stored = vec![
            (
                MUTE.to_owned(),
                "Toggle mute".to_owned(),
                "Ctrl+Shift+M".to_owned(),
            ),
            (
                "someone_elses".to_owned(),
                "Other".to_owned(),
                "F1".to_owned(),
            ),
            (PTT.to_owned(), "Push to talk".to_owned(), String::new()),
        ];
        let running = Running::start(&bus);
        let (_, _, listed) = running.opened();
        assert_eq!(
            listed,
            [
                PortalShortcut {
                    action: ShortcutAction::ToggleMute,
                    trigger: Some("Ctrl+Shift+M".to_owned()),
                },
                PortalShortcut {
                    action: ShortcutAction::PushToTalk,
                    trigger: None,
                },
            ]
        );
    }

    #[test]
    fn no_portal_fails_to_open() {
        let bus = Bus::start();
        let running = Running::start(&bus);
        assert_eq!(
            running.update(),
            Shell::OpenFailed(PortalOpenFailure::NoPortal)
        );
    }

    #[test]
    fn bind_sends_all_actions_with_triggers() {
        let bus = Bus::start();
        let fake = FakePortal::start(&bus, Config::default());
        let _running = bound(&bus);
        let binds: Vec<String> = fake
            .calls()
            .into_iter()
            .filter(|call| call.starts_with("BindShortcuts"))
            .collect();
        assert_eq!(
            binds,
            ["BindShortcuts \
              voice_toggle_mute=CTRL+SHIFT+m (Toggle mute) \
              voice_toggle_deafen= (Toggle deafen) \
              voice_push_to_talk=F9 (Push to talk) \
              voice_push_to_mute= (Push to mute) \
              voice_toggle_vad= (Toggle voice activity) \
              voice_disconnect= (Disconnect from voice) \
              voice_toggle_camera= (Toggle camera) \
              overlay_toggle= (Toggle voice overlay) \
              stream_game= (Stream the game I'm playing)"]
        );
    }

    #[test]
    fn bound_reports_the_assigned_triggers() {
        let bus = Bus::start();
        let _fake = FakePortal::start(&bus, Config::default());
        let mut running = Running::start(&bus);
        running.opened();
        running
            .backend
            .set_bindings(&[(ShortcutAction::ToggleMute, global("M", "KeyM", true, true))]);
        running.backend.portal_bind();
        let Shell::Bind(PortalBindOutcome::Bound(shortcuts)) = running.update() else {
            panic!("not bound");
        };
        assert_eq!(shortcuts.len(), 9);
        assert_eq!(
            shortcuts[0],
            PortalShortcut {
                action: ShortcutAction::ToggleMute,
                trigger: Some("CTRL+SHIFT+m".to_owned()),
            }
        );
        assert_eq!(shortcuts[1].trigger, None);
    }

    #[test]
    fn denied_bind_reported() {
        for (answer, outcome) in [
            (BindAnswer::Empty, PortalBindOutcome::Denied),
            (BindAnswer::Cancel, PortalBindOutcome::Cancelled),
        ] {
            let bus = Bus::start();
            let _fake = FakePortal::start(
                &bus,
                Config {
                    bind: answer,
                    ..Config::default()
                },
            );
            let mut running = Running::start(&bus);
            running.opened();
            running.backend.portal_bind();
            assert_eq!(running.update(), Shell::Bind(outcome));
        }
    }

    #[test]
    fn activated_deactivated_map_to_events() {
        let bus = Bus::start();
        let fake = FakePortal::start(&bus, Config::default());
        let running = bound(&bus);
        // Another session's signal, and an id that is not an action, are not ours.
        let (_, owner) = fake.session();
        fake.shortcut_signal(
            "Activated",
            "/org/freedesktop/portal/desktop/session/1_99/other",
            &owner,
            MUTE,
        );
        fake.press("someone_elses");
        fake.press(MUTE);
        assert_eq!(running.event(), press(ShortcutAction::ToggleMute));
        fake.release(MUTE);
        assert_eq!(running.event(), release(ShortcutAction::ToggleMute));
        // A release of what is not held is dropped.
        fake.release(MUTE);
        running.quiet();
    }

    #[test]
    fn hold_release_debounced_and_cancelled_by_press() {
        let bus = Bus::start();
        let fake = FakePortal::start(&bus, Config::default());
        let running = bound(&bus);
        fake.press(PTT);
        assert_eq!(running.event(), press(ShortcutAction::PushToTalk));

        // KDE bug 484525: another key tapped during the hold gives `Deactivated` then
        // `Activated`. Nothing reaches core: the release is dropped, the press is a repeat.
        fake.release_and_press(PTT);
        running.quiet();

        // A real release arrives, but not before the debounce.
        let released_at = Instant::now();
        fake.release(PTT);
        assert_eq!(running.event(), release(ShortcutAction::PushToTalk));
        assert!(released_at.elapsed() >= HOLD_RELEASE_DEBOUNCE);
    }

    #[test]
    fn toggle_rearmed_after_repeat() {
        let bus = Bus::start();
        let fake = FakePortal::start(&bus, Config::default());
        let running = bound(&bus);
        fake.press(MUTE);
        assert_eq!(running.event(), press(ShortcutAction::ToggleMute));
        // A repeated `Activated` without `Deactivated` (key repeat on some desktops).
        fake.press(MUTE);
        running.quiet();
        // 1.5 s after the last one, it toggles again.
        std::thread::sleep(Duration::from_millis(1_600));
        fake.press(MUTE);
        assert_eq!(running.event(), release(ShortcutAction::ToggleMute));
        assert_eq!(running.event(), press(ShortcutAction::ToggleMute));
    }

    #[test]
    fn repeated_hold_press_is_ignored() {
        let bus = Bus::start();
        let fake = FakePortal::start(&bus, Config::default());
        let running = bound(&bus);
        fake.press(PTT);
        assert_eq!(running.event(), press(ShortcutAction::PushToTalk));
        std::thread::sleep(Duration::from_millis(1_600));
        fake.press(PTT);
        running.quiet();
    }

    #[test]
    fn changed_triggers_reported_and_released() {
        let bus = Bus::start();
        let fake = FakePortal::start(&bus, Config::default());
        let running = bound(&bus);
        fake.press(PTT);
        fake.press(MUTE);
        assert_eq!(running.event(), press(ShortcutAction::PushToTalk));
        assert_eq!(running.event(), press(ShortcutAction::ToggleMute));
        fake.change(PTT, "F10");
        // What changed is released at once (no debounce); what did not stays held.
        assert_eq!(running.event(), release(ShortcutAction::PushToTalk));
        assert_eq!(
            running.update(),
            Shell::Triggers(vec![PortalShortcut {
                action: ShortcutAction::PushToTalk,
                trigger: Some("F10".to_owned()),
            }])
        );
        running.quiet();
    }

    #[test]
    fn closed_session_is_lost_and_releases() {
        let bus = Bus::start();
        let fake = FakePortal::start(&bus, Config::default());
        let running = bound(&bus);
        fake.press(PTT);
        assert_eq!(running.event(), press(ShortcutAction::PushToTalk));
        fake.close_session();
        assert_eq!(running.event(), release(ShortcutAction::PushToTalk));
        assert_eq!(running.update(), Shell::SessionLost(PortalLoss::Closed));
    }

    #[test]
    fn portal_restart_reconnects() {
        let bus = Bus::start();
        let fake = FakePortal::start(&bus, Config::default());
        let mut running = bound(&bus);
        fake.press(PTT);
        assert_eq!(running.event(), press(ShortcutAction::PushToTalk));

        fake.stop();
        assert_eq!(running.event(), release(ShortcutAction::PushToTalk));
        assert_eq!(
            running.update(),
            Shell::SessionLost(PortalLoss::PortalRestarted)
        );
        let restarted = FakePortal::start(&bus, Config::default());
        assert_eq!(running.update(), Shell::Available);

        // Core asks for the portal again: a new connection registers first, then a new session.
        let (sink, outputs) = ShortcutSink::channel();
        running.backend.start(sink).expect("reopened");
        running.outputs = outputs;
        let (version, registered, _) = running.opened();
        assert_eq!((version, registered), (2, true));
        assert_eq!(
            restarted.calls()[..3],
            ["Register flaxative", "CreateSession", "ListShortcuts"]
        );
        restarted.press(MUTE);
        assert_eq!(running.event(), press(ShortcutAction::ToggleMute));
    }

    #[test]
    fn v1_has_no_configure() {
        for version in [1, 2] {
            let bus = Bus::start();
            let fake = FakePortal::start(
                &bus,
                Config {
                    version,
                    ..Config::default()
                },
            );
            let mut running = Running::start(&bus);
            assert_eq!(running.opened().0, version);
            running.backend.portal_configure();
            let asked = || fake.calls().iter().any(|call| call == "ConfigureShortcuts");
            if version == 1 {
                assert_eq!(running.update(), Shell::ConfigureUnsupported);
                assert!(!asked());
            } else {
                running.quiet();
                assert!(asked());
            }
        }
    }

    #[test]
    fn v2_without_configure_is_unsupported() {
        for answer in [ConfigureAnswer::UnknownMethod, ConfigureAnswer::Failed] {
            let bus = Bus::start();
            let fake = FakePortal::start(
                &bus,
                Config {
                    configure: answer,
                    ..Config::default()
                },
            );
            let mut running = Running::start(&bus);
            assert_eq!(running.opened().0, 2);
            running.backend.portal_configure();
            assert_eq!(running.update(), Shell::ConfigureUnsupported);
            assert!(fake.calls().iter().any(|call| call == "ConfigureShortcuts"));
        }
    }

    #[test]
    fn stop_releases_what_is_held() {
        let bus = Bus::start();
        let fake = FakePortal::start(&bus, Config::default());
        let mut running = bound(&bus);
        fake.press(PTT);
        assert_eq!(running.event(), press(ShortcutAction::PushToTalk));
        fake.release(PTT);
        // Stopped inside the debounce: the release is delivered, before `Stopped`.
        running.backend.stop();
        assert_eq!(running.event(), release(ShortcutAction::PushToTalk));
        assert_eq!(
            running.next(),
            BackendOutput::Status(BackendStatus::Stopped)
        );
        running.quiet();
        assert!(fake.calls().iter().any(|call| call == "Session.Close"));
    }

    /// The session's handle token is fixed, registered or not: without an app id,
    /// xdg-desktop-portal-kde names the KGlobalAccel component after it (`token_<token>`), so
    /// a random one would lose the user's triggers on every launch.
    #[test]
    fn session_has_the_fixed_handle_token() {
        for desktop_entry in [true, false] {
            let bus = Bus::start();
            let fake = FakePortal::start(
                &bus,
                Config {
                    desktop_entry,
                    ..Config::default()
                },
            );
            let mut running = Running::start(&bus);
            assert_eq!(running.opened().1, desktop_entry);
            let (first, owner) = fake.session();
            let unique = owner.trim_start_matches(':').replace('.', "_");
            assert_eq!(
                first,
                format!("/org/freedesktop/portal/desktop/session/{unique}/{SESSION_HANDLE_TOKEN}")
            );

            // Opened again (core's recovery): a new connection, the same token.
            let (sink, outputs) = ShortcutSink::channel();
            running.backend.start(sink).expect("reopened");
            running.outputs = outputs;
            running.opened();
            let (second, _) = fake.session();
            assert_ne!(second, first);
            assert!(
                second.ends_with(&format!("/{SESSION_HANDLE_TOKEN}")),
                "{second}"
            );
        }
        assert_eq!(SESSION_HANDLE_TOKEN, "flaxative_global_shortcuts");
    }

    /// A session lost while the desktop's dialog is open gives the bind up: the loss is
    /// reported, no bind outcome of the dead session follows (the original's `pendingLoss`,
    /// the native side ending the request with `SessionLost`).
    #[test]
    fn session_lost_during_bind_gives_up_the_bind() {
        // The bind answered after the loss: no `Bind(Denied)` of the dead session follows.
        let bus = Bus::start();
        let _fake = FakePortal::start(
            &bus,
            Config {
                bind: BindAnswer::CloseThenDeny,
                ..Config::default()
            },
        );
        let mut running = Running::start(&bus);
        running.opened();
        running.backend.portal_bind();
        assert_eq!(running.update(), Shell::SessionLost(PortalLoss::Closed));
        running.quiet();
        drop(running);
        drop(bus);

        // The dialog kept open when the session is lost.
        let bus = Bus::start();
        let fake = FakePortal::start(
            &bus,
            Config {
                bind: BindAnswer::Hang,
                ..Config::default()
            },
        );
        let mut running = Running::start(&bus);
        running.opened();
        running.backend.portal_bind();
        // The bind is asked and waits.
        let asked = Instant::now();
        while !fake
            .calls()
            .iter()
            .any(|call| call.starts_with("BindShortcuts"))
        {
            assert!(asked.elapsed() < WAIT, "BindShortcuts never called");
            std::thread::sleep(Duration::from_millis(20));
        }
        fake.close_session();
        assert_eq!(running.update(), Shell::SessionLost(PortalLoss::Closed));
        running.quiet();
        // A bind asked of the lost session fails at once.
        running.backend.portal_bind();
        assert_eq!(running.update(), Shell::Bind(PortalBindOutcome::Failed));
        let stopped = Instant::now();
        running.backend.stop();
        assert_eq!(
            running.next(),
            BackendOutput::Status(BackendStatus::Stopped)
        );
        // Not the 30 s method timeout of the hung bind; generous for a loaded CI runner.
        assert!(stopped.elapsed() < OPEN_TIMEOUT - Duration::from_secs(10));
    }

    /// Closing the session on stop waits [`TEARDOWN_TIMEOUT`], not the 30 s method timeout.
    #[test]
    fn stop_does_not_wait_on_a_hung_close() {
        let bus = Bus::start();
        let fake = FakePortal::start(
            &bus,
            Config {
                close_hangs: true,
                ..Config::default()
            },
        );
        let mut running = Running::start(&bus);
        running.opened();
        let stopped = Instant::now();
        running.backend.stop();
        assert_eq!(
            running.next(),
            BackendOutput::Status(BackendStatus::Stopped)
        );
        let took = stopped.elapsed();
        assert!(took >= TEARDOWN_TIMEOUT, "{took:?}");
        assert!(took < TEARDOWN_TIMEOUT + Duration::from_secs(3), "{took:?}");
        assert!(TEARDOWN_TIMEOUT < OPEN_TIMEOUT);
        assert!(fake.calls().iter().any(|call| call == "Session.Close"));
    }

    #[test]
    fn updates_print_no_trigger() {
        let update = PortalUpdate::Shell(Shell::Triggers(vec![PortalShortcut {
            action: ShortcutAction::PushToTalk,
            trigger: Some("CTRL+F9".to_owned()),
        }]));
        let printed = format!("{update:?}");
        assert!(!printed.contains("F9"), "{printed}");
    }
}

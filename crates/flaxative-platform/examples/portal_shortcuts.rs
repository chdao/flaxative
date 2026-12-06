//! Spike (Desktop shell 3, #795): system-wide shortcuts on Wayland through the XDG desktop
//! portal's `GlobalShortcuts` interface, with `ashpd` 0.14 over zbus 6.
//!
//! ```text
//! cargo run -p flaxative-platform --example portal_shortcuts -- [--no-register] [--rebind]
//!     [--configure] [--ptt-trigger <XDG trigger, e.g. F9 or CTRL+ALT+t>]
//! ```
//!
//! It registers the app id `flaxative` with `org.freedesktop.host.portal.Registry`, opens a
//! session, lists what the desktop has assigned, binds `voice_toggle_mute` (preferred trigger
//! `CTRL+SHIFT+m`, the original's default Ctrl+Shift+M) and `voice_push_to_talk` (no default,
//! as the original) unless both are listed already, optionally opens the desktop's
//! configuration dialog (`ConfigureShortcuts`, portal version 2), and then prints
//! `press <id>` / `release <id>` with the time since start, so a hold can be measured. It
//! prints shortcut ids only, never keys or the triggers the desktop reports (spec §12).
//!
//! It runs on the user's real session bus: the bind shows the desktop's dialog. It is a tool for
//! a person at the desktop, never run by tests or CI. `tests/portal_shortcuts_bus.rs` runs the
//! same [`spike`] code against a fake portal on a private bus.

#[cfg(target_os = "linux")]
pub mod spike {
    //! The client side of the spike, shared with `tests/portal_shortcuts_bus.rs` (which
    //! includes this file). Task 28 turns it into `flaxative_platform::shortcuts::portal`.

    use std::collections::HashMap;
    use std::fmt;

    use ashpd::desktop::global_shortcuts::{
        BindShortcutsOptions, ConfigureShortcutsOptions, GlobalShortcuts, ListShortcutsOptions,
        NewShortcut, Shortcut,
    };
    use ashpd::desktop::{CreateSessionOptions, ResponseError, Session};
    use futures_util::stream::{self, BoxStream};
    use futures_util::{Stream, StreamExt};
    use zbus::wire::OwnedObjectPath;
    use zbus::{Connection, DBusError, Variant};

    /// The app id registered with the portal: the basename of `flaxative.desktop`
    /// (`flaxative_platform::APP_ID`). `ashpd::AppID` rejects it (it wants a reverse-DNS id with
    /// at least two elements), xdg-desktop-portal 1.22.1 accepts it: so `Register` is called
    /// directly, not through `ashpd::register_host_app`.
    pub const APP_ID: &str = flaxative_platform::APP_ID;
    pub const DESTINATION: &str = "org.freedesktop.portal.Desktop";
    pub const PATH: &str = "/org/freedesktop/portal/desktop";
    pub const REGISTRY_INTERFACE: &str = "org.freedesktop.host.portal.Registry";
    pub const SHORTCUTS_INTERFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
    /// The portal's error for a refused `Register` (no desktop entry, or the connection already
    /// has an app id), as xdg-desktop-portal 1.22.1 answers it.
    pub const PORTAL_FAILED: &str = "org.freedesktop.portal.Error.Failed";

    /// A shortcut the client asks the portal for.
    #[derive(Clone, PartialEq, Eq)]
    pub struct Definition {
        /// The original's id (`DC/GlobalShortcutActions.ts`).
        pub id: &'static str,
        /// The original's label (`GLOBAL_SHORTCUT_DEFAULT_DESCRIPTIONS`).
        pub label: &'static str,
        /// An XDG trigger string (`D/GlobalShortcutKeys.ts`, `comboToXdgTrigger`).
        pub trigger: Option<String>,
    }

    impl fmt::Debug for Definition {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Definition")
                .field("id", &self.id)
                .field("trigger", &self.trigger.as_ref().map(|_| "…"))
                .finish()
        }
    }

    /// The two shortcuts of the spike. `ptt_trigger` is checked with the original's pattern
    /// (`D/GlobalShortcutsEngine.ts`, `XDG_TRIGGER_PATTERN`) and dropped when it does not match.
    pub fn definitions(ptt_trigger: Option<&str>) -> Vec<Definition> {
        vec![
            Definition {
                id: "voice_toggle_mute",
                label: "Toggle mute",
                trigger: Some("CTRL+SHIFT+m".to_owned()),
            },
            Definition {
                id: "voice_push_to_talk",
                label: "Push to talk",
                trigger: ptt_trigger
                    .filter(|trigger| is_xdg_trigger(trigger))
                    .map(str::to_owned),
            },
        ]
    }

    /// `^(?:(?:CTRL|ALT|SHIFT|LOGO)\+)*[A-Za-z0-9_]+$`.
    pub fn is_xdg_trigger(trigger: &str) -> bool {
        let mut parts: Vec<&str> = trigger.split('+').collect();
        let Some(keysym) = parts.pop() else {
            return false;
        };
        !keysym.is_empty()
            && keysym
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            && parts
                .iter()
                .all(|part| matches!(*part, "CTRL" | "ALT" | "SHIFT" | "LOGO"))
    }

    /// What `Register` gave the connection.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum AppIdSource {
        /// The portal knows the client as `flaxative`.
        Registered,
        /// Refused: no `flaxative.desktop` the portal can find ("App info not found").
        NoDesktopEntry,
        /// Refused: the connection already made a portal call, which gave it an app id (the
        /// host's guess from the process's systemd scope, e.g. the terminal's).
        AlreadyAssociated,
        /// The portal has no registry (xdg-desktop-portal before 1.19.4).
        NoRegistry,
        /// Refused for another reason.
        Refused,
    }

    #[derive(Debug)]
    pub enum SpikeError {
        /// Nothing owns `org.freedesktop.portal.Desktop`.
        NoPortal,
        Portal(ashpd::Error),
        Bus(zbus::Error),
    }

    impl fmt::Display for SpikeError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Self::NoPortal => f.write_str("no desktop portal on this bus"),
                Self::Portal(error) => write!(f, "portal: {error}"),
                Self::Bus(error) => write!(f, "bus: {error}"),
            }
        }
    }

    impl std::error::Error for SpikeError {}

    impl From<ashpd::Error> for SpikeError {
        fn from(error: ashpd::Error) -> Self {
            Self::Portal(error)
        }
    }

    impl From<zbus::Error> for SpikeError {
        fn from(error: zbus::Error) -> Self {
            Self::Bus(error)
        }
    }

    /// `Register(app_id, {})`. It must be the connection's first portal method call: the portal
    /// gives a connection its app id at the first call, and refuses `Register` afterwards
    /// (property reads do not count). Checked against xdg-desktop-portal 1.22.1.
    pub async fn register(conn: &Connection, app_id: &str) -> Result<AppIdSource, SpikeError> {
        let options: HashMap<&str, Variant<'_>> = HashMap::new();
        let reply = conn
            .call_method(
                Some(DESTINATION),
                PATH,
                Some(REGISTRY_INTERFACE),
                "Register",
                &(app_id, options),
            )
            .await;
        match reply {
            Ok(_) => Ok(AppIdSource::Registered),
            Err(zbus::Error::MethodError(name, message, _)) => {
                classify_register_error(name.as_str(), message.as_deref().unwrap_or(""))
            }
            // zbus reads the bus's own errors as `fdo::Error`s.
            Err(zbus::Error::FDO(error)) => {
                classify_register_error(error.name().as_str(), error.description().unwrap_or(""))
            }
            Err(error) => Err(SpikeError::Bus(error)),
        }
    }

    /// As the original's `classify_register_error` (`N/linux-portals/src/global_shortcuts.rs`),
    /// with the two refusals xdg-desktop-portal 1.22.1 gives told apart.
    pub fn classify_register_error(name: &str, message: &str) -> Result<AppIdSource, SpikeError> {
        match name {
            "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.NameHasNoOwner"
            | "org.freedesktop.DBus.Error.NoReply"
            | "org.freedesktop.DBus.Error.TimedOut" => Err(SpikeError::NoPortal),
            "org.freedesktop.DBus.Error.UnknownMethod"
            | "org.freedesktop.DBus.Error.UnknownInterface" => Ok(AppIdSource::NoRegistry),
            PORTAL_FAILED if message.contains("already associated") => {
                Ok(AppIdSource::AlreadyAssociated)
            }
            PORTAL_FAILED if message.contains("App info not found") => {
                Ok(AppIdSource::NoDesktopEntry)
            }
            _ => Ok(AppIdSource::Refused),
        }
    }

    /// A shortcut as the portal lists it.
    #[derive(Clone, PartialEq, Eq)]
    pub struct Assigned {
        pub id: String,
        /// The desktop's text for the trigger (for the page to show; never logged).
        pub trigger: Option<String>,
    }

    impl fmt::Debug for Assigned {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Assigned")
                .field("id", &self.id)
                .field("trigger", &self.trigger.as_ref().map(|_| "…"))
                .finish()
        }
    }

    impl Assigned {
        fn from_portal(shortcut: &Shortcut) -> Self {
            let trigger = shortcut.trigger_description();
            Self {
                id: shortcut.id().to_owned(),
                trigger: (!trigger.trim().is_empty()).then(|| trigger.to_owned()),
            }
        }
    }

    /// The answer to `BindShortcuts`, as the original's `bind_step` and `listed_outcome`: a
    /// success with an empty list is followed by `ListShortcuts`, and an empty list there means
    /// the user denied.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum BindOutcome {
        Bound(Vec<Assigned>),
        Cancelled,
        Denied,
        Failed,
    }

    /// What the portal tells the client after the bind.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum PortalEvent {
        /// `Activated`: a press.
        Pressed(String),
        /// `Deactivated`: a release.
        Released(String),
        /// `ShortcutsChanged`: the user changed the triggers in the desktop's settings.
        Changed(Vec<Assigned>),
        /// The session was closed by the portal.
        SessionClosed,
        /// The portal's owner went away (a restart or a crash): the session is gone.
        PortalLost,
        /// A portal owns the name again.
        PortalAppeared,
    }

    /// An open `GlobalShortcuts` session.
    pub struct Portal {
        pub proxy: GlobalShortcuts,
        pub session: Session<GlobalShortcuts>,
        pub session_path: OwnedObjectPath,
        /// The interface's `version` property (1, or 2 with `ConfigureShortcuts`).
        pub version: u32,
        /// `None` when the client did not register.
        pub app_id: Option<AppIdSource>,
    }

    /// Registers (when `register_first`), then reads the interface's version and creates a
    /// session. ashpd 0.14 picks the session's handle token at random (its options cannot be
    /// set) and keeps the session path private: [`session_path`] recovers it.
    pub async fn open(conn: &Connection, register_first: bool) -> Result<Portal, SpikeError> {
        let app_id = if register_first {
            Some(register(conn, APP_ID).await?)
        } else {
            None
        };
        let proxy = GlobalShortcuts::with_connection(conn.clone()).await?;
        let version = proxy.version();
        let session = proxy
            .create_session(CreateSessionOptions::default())
            .await?;
        let session_path = session_path(&session)?;
        Ok(Portal {
            proxy,
            session,
            session_path,
            version,
            app_id,
        })
    }

    /// The object path of an ashpd session (its serialised form; ashpd keeps `path()` private).
    pub fn session_path(
        session: &Session<GlobalShortcuts>,
    ) -> Result<OwnedObjectPath, zbus::Error> {
        let context = zbus::wire::serialized::Context::new(zbus::wire::LE, 0);
        let data = zbus::wire::to_bytes(context, session)?;
        let (path, _): (OwnedObjectPath, usize) = data.deserialize()?;
        Ok(path)
    }

    impl Portal {
        /// `ListShortcuts`.
        pub async fn list(&self) -> Result<Vec<Assigned>, SpikeError> {
            let request = self
                .proxy
                .list_shortcuts(&self.session, ListShortcutsOptions::default())
                .await?;
            let listed = request.response()?;
            Ok(listed
                .shortcuts()
                .iter()
                .map(Assigned::from_portal)
                .collect())
        }

        /// `BindShortcuts`; waits as long as the user keeps the desktop's dialog open.
        pub async fn bind(&self, definitions: &[Definition]) -> Result<BindOutcome, SpikeError> {
            let shortcuts: Vec<NewShortcut> = definitions
                .iter()
                .map(|definition| {
                    NewShortcut::new(definition.id, definition.label)
                        .preferred_trigger(definition.trigger.as_deref())
                })
                .collect();
            let request = self
                .proxy
                .bind_shortcuts(
                    &self.session,
                    &shortcuts,
                    None,
                    BindShortcutsOptions::default(),
                )
                .await;
            let bound = match request.and_then(|request| request.response()) {
                Ok(bound) => bound,
                Err(ashpd::Error::Response(ResponseError::Cancelled)) => {
                    return Ok(BindOutcome::Cancelled);
                }
                Err(ashpd::Error::Response(ResponseError::Other)) => {
                    return Ok(BindOutcome::Failed);
                }
                Err(error) => return Err(error.into()),
            };
            if !bound.shortcuts().is_empty() {
                return Ok(BindOutcome::Bound(
                    bound
                        .shortcuts()
                        .iter()
                        .map(Assigned::from_portal)
                        .collect(),
                ));
            }
            let listed = self.list().await?;
            Ok(if listed.is_empty() {
                BindOutcome::Denied
            } else {
                BindOutcome::Bound(listed)
            })
        }

        /// `ConfigureShortcuts`: version 2 only; ashpd refuses it on version 1 without calling
        /// (`ashpd::Error::RequiresVersion(2, 1)`).
        pub async fn configure(&self) -> Result<(), SpikeError> {
            self.proxy
                .configure_shortcuts(&self.session, None, ConfigureShortcutsOptions::default())
                .await?;
            Ok(())
        }

        /// `Session.Close`.
        pub async fn close(&self) -> Result<(), SpikeError> {
            self.session.close().await?;
            Ok(())
        }

        /// Everything the portal reports for this session, and the portal's owner changing.
        /// Subscribed before it returns: nothing sent after this call is missed.
        pub async fn events(
            &self,
            conn: &Connection,
        ) -> Result<impl Stream<Item = PortalEvent> + Send + use<>, SpikeError> {
            let path = self.session_path.clone();
            let ours = move |session: zbus::wire::ObjectPath<'_>| session == *path.as_ref();
            let activated = {
                let ours = ours.clone();
                self.proxy
                    .receive_activated()
                    .await?
                    .filter_map(move |signal| {
                        let event = ours(signal.session_handle())
                            .then(|| PortalEvent::Pressed(signal.shortcut_id().to_owned()));
                        async move { event }
                    })
            };
            let deactivated = {
                let ours = ours.clone();
                self.proxy
                    .receive_deactivated()
                    .await?
                    .filter_map(move |signal| {
                        let event = ours(signal.session_handle())
                            .then(|| PortalEvent::Released(signal.shortcut_id().to_owned()));
                        async move { event }
                    })
            };
            let changed = self
                .proxy
                .receive_shortcuts_changed()
                .await?
                .filter_map(move |signal| {
                    let event = ours(signal.session_handle()).then(|| {
                        PortalEvent::Changed(
                            signal
                                .shortcuts()
                                .iter()
                                .map(Assigned::from_portal)
                                .collect(),
                        )
                    });
                    async move { event }
                });
            // ashpd's `Session::receive_closed` borrows the session: a proxy of its own instead.
            let closed = zbus::Proxy::new(
                conn,
                DESTINATION,
                self.session_path.clone(),
                "org.freedesktop.portal.Session",
            )
            .await?
            .receive_signal("Closed")
            .await?
            .map(|_| PortalEvent::SessionClosed);
            let owner = zbus::fdo::DBusProxy::new(conn)
                .await?
                .receive_name_owner_changed_with_args(&[(0, DESTINATION)])
                .await?
                .filter_map(|signal| {
                    let event = signal.args().ok().map(|args| {
                        if args.new_owner().is_none() || args.old_owner().is_some() {
                            PortalEvent::PortalLost
                        } else {
                            PortalEvent::PortalAppeared
                        }
                    });
                    async move { event }
                });
            let streams: Vec<BoxStream<'static, PortalEvent>> = vec![
                activated.boxed(),
                deactivated.boxed(),
                changed.boxed(),
                closed.boxed(),
                owner.boxed(),
            ];
            Ok(stream::select_all(streams))
        }
    }
}

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    let mut register = true;
    let mut rebind = false;
    let mut configure = false;
    let mut ptt_trigger = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-register" => register = false,
            "--rebind" => rebind = true,
            "--configure" => configure = true,
            "--ptt-trigger" => ptt_trigger = args.next(),
            _ => {
                eprintln!(
                    "usage: portal_shortcuts [--no-register] [--rebind] [--configure] \
                     [--ptt-trigger <XDG trigger>]"
                );
                return std::process::ExitCode::from(2);
            }
        }
    }
    match zbus::block_on(run(register, rebind, configure, ptt_trigger)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(target_os = "linux")]
async fn run(
    register: bool,
    rebind: bool,
    configure: bool,
    ptt_trigger: Option<String>,
) -> Result<(), spike::SpikeError> {
    use futures_util::StreamExt;
    use spike::{BindOutcome, PortalEvent};

    let start = std::time::Instant::now();
    let at = move || start.elapsed().as_secs_f64();
    let conn = zbus::Connection::session().await?;
    let portal = spike::open(&conn, register).await?;
    println!(
        "GlobalShortcuts version {}, app id: {:?}",
        portal.version, portal.app_id
    );
    let definitions = spike::definitions(ptt_trigger.as_deref());
    if ptt_trigger.is_some() && definitions[1].trigger.is_none() {
        println!("--ptt-trigger is not an XDG trigger (e.g. F9, CTRL+ALT+t); sent without one");
    }
    let listed = portal.list().await?;
    let ids: Vec<&str> = listed.iter().map(|shortcut| shortcut.id.as_str()).collect();
    println!("listed: {ids:?}");
    let all_listed = definitions
        .iter()
        .all(|definition| ids.contains(&definition.id));
    if rebind || !all_listed {
        println!("binding (the desktop may show a dialog)…");
        match portal.bind(&definitions).await? {
            BindOutcome::Bound(bound) => {
                for shortcut in bound {
                    let assigned = if shortcut.trigger.is_some() {
                        "assigned"
                    } else {
                        "not assigned"
                    };
                    println!("bound {}: {assigned}", shortcut.id);
                }
            }
            other => println!("bind: {other:?}"),
        }
    }
    if configure {
        match portal.configure().await {
            Ok(()) => println!("configuration dialog asked for"),
            Err(error) => println!("configure: {error}"),
        }
    }
    let mut events = portal.events(&conn).await?;
    println!("ready: press, hold and release the shortcuts; Ctrl+C quits");
    while let Some(event) = events.next().await {
        let at = at();
        match event {
            PortalEvent::Pressed(id) => println!("{at:10.3} s  press {id}"),
            PortalEvent::Released(id) => println!("{at:10.3} s  release {id}"),
            PortalEvent::Changed(shortcuts) => {
                let ids: Vec<&str> = shortcuts.iter().map(|s| s.id.as_str()).collect();
                println!("{at:10.3} s  changed {ids:?}");
            }
            other => println!("{at:10.3} s  {other:?}"),
        }
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The GlobalShortcuts portal exists on Linux only.");
}

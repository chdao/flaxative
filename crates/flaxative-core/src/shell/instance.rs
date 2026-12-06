//! Messages from a second launch (Desktop shell spec §7.2, §10.3, §12; plan Task 10): the
//! codec of the single-instance channel and what the running client does with each message.
//!
//! The channel (Task 17) carries one [`InstanceMessage`] per connection, JSON of at most
//! [`MAX_MESSAGE_BYTES`]:
//!
//! ```text
//! {"kind":"activate","token":"<XDG_ACTIVATION_TOKEN>"}   token optional, may be null
//! {"kind":"open_url","url":"fluxer://invite/forked"}
//! {"kind":"task","task":"open-settings"}
//! {"kind":"update_relaunch"}
//! ```
//!
//! An unknown kind, an unknown task or an unknown field is refused: messages are data from a
//! closed set, never commands, and nothing in one is executed or used as a path.
//!
//! In the running client (as `D/DeepLinks.ts`, `handleSecondInstance`, `dispatchDeepLink`,
//! `dispatchJumpListTask`):
//!
//! - `Activate` raises the window, with the launcher's activation token when it has one;
//! - `OpenUrl` and [`ShellAction::Link`] go through [`links::parse`]: a refused link does
//!   nothing at all; the same link again within [`links::DUPLICATE_WINDOW`] is dropped;
//!   otherwise the window is raised and, logged in, the link's actions follow. Logged out,
//!   the last routable link is kept and runs at the next login of the account it came
//!   through (with several accounts, the account being added for a link to an instance with
//!   no account: multi-instance plan, Task 27, [`crate::Client`]). A link the client bound
//!   to the instance it named (`LinkState::bind_pending`) runs only at a login on that
//!   instance; at a login on another one it is dropped. An admin's registration link
//!   (`register?registration_url=<code>`, #1550) is not kept: signed out it opens the
//!   registration form with its code at once, signed in it does nothing more;
//! - `Task` and [`ShellAction::Task`] raise the window, then (logged in) run the task;
//! - `UpdateRelaunch`: the updater's new process is taking over; this one quits (the
//!   existing shutdown, which releases the instance and update locks; #754).
//!
//! Logs carry a link's route kind only.

use std::fmt;

use fluxer_proto::Timestamp;
use serde_json::{Map, Value};
use url::Origin;

use super::ShellState;
use super::links::{self, DeepLink};
use super::ports::{
    ActivationToken, InstanceMessage, ShellAction, ShellCommand, ShellEvent, ShellTask,
};
use crate::client::AccountKey;
use crate::effect::{Effect, Effects, WindowCommand};
use crate::event::{CoreEvent, UserAction};

/// The largest message accepted or sent, in bytes (spec §7.2).
pub const MAX_MESSAGE_BYTES: usize = 4096;

/// Why a message could not be encoded or decoded. Carries no part of the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum InstanceCodecError {
    #[error("the message is longer than {MAX_MESSAGE_BYTES} bytes")]
    TooLong,
    #[error("the message is not a known kind")]
    UnknownKind,
    #[error("the message names an unknown task")]
    UnknownTask,
    #[error("the message is malformed")]
    Malformed,
}

impl ShellTask {
    /// The task's name on the command line (`--task <name>`) and on the channel, as the
    /// original's jump list (`D/JumpList.ts`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::OpenSettings => "open-settings",
            Self::NewDirectMessage => "new-dm",
        }
    }

    /// The task of this name, if it is one.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|task| task.name() == name)
    }
}

impl InstanceMessage {
    /// The message as the channel carries it.
    ///
    /// # Errors
    ///
    /// [`InstanceCodecError::TooLong`] when it would be longer than [`MAX_MESSAGE_BYTES`].
    pub fn encode(&self) -> Result<Vec<u8>, InstanceCodecError> {
        let mut object = Map::new();
        let kind = match self {
            Self::Activate { token } => {
                object.insert(
                    "token".to_owned(),
                    token
                        .as_ref()
                        .map_or(Value::Null, |token| Value::from(token.as_str())),
                );
                "activate"
            }
            Self::OpenUrl(url) => {
                object.insert("url".to_owned(), Value::from(url.as_str()));
                "open_url"
            }
            Self::Task(task) => {
                object.insert("task".to_owned(), Value::from(task.name()));
                "task"
            }
            Self::UpdateRelaunch => "update_relaunch",
        };
        object.insert("kind".to_owned(), Value::from(kind));
        let bytes = Value::Object(object).to_string().into_bytes();
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(InstanceCodecError::TooLong);
        }
        Ok(bytes)
    }

    /// Reads a message the channel carried. Never panics, whatever `bytes` hold.
    ///
    /// # Errors
    ///
    /// An [`InstanceCodecError`]: too long, not JSON of the shape above, an unknown kind or
    /// task, or a field the kind does not have.
    pub fn decode(bytes: &[u8]) -> Result<Self, InstanceCodecError> {
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(InstanceCodecError::TooLong);
        }
        let value: Value =
            serde_json::from_slice(bytes).map_err(|_| InstanceCodecError::Malformed)?;
        let Value::Object(mut object) = value else {
            return Err(InstanceCodecError::Malformed);
        };
        let kind = match object.remove("kind") {
            Some(Value::String(kind)) => kind,
            _ => return Err(InstanceCodecError::UnknownKind),
        };
        let (message, fields): (Self, &[&str]) = match kind.as_str() {
            "activate" => {
                let token = match object.get("token") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(token)) if token.is_empty() => None,
                    Some(Value::String(token)) => Some(ActivationToken::new(token.clone())),
                    Some(_) => return Err(InstanceCodecError::Malformed),
                };
                (Self::Activate { token }, &["token"])
            }
            "open_url" => match object.get("url") {
                Some(Value::String(url)) => (Self::OpenUrl(url.clone()), &["url"]),
                _ => return Err(InstanceCodecError::Malformed),
            },
            "task" => match object.get("task") {
                Some(Value::String(name)) => (
                    Self::Task(ShellTask::from_name(name).ok_or(InstanceCodecError::UnknownTask)?),
                    &["task"],
                ),
                _ => return Err(InstanceCodecError::Malformed),
            },
            "update_relaunch" => (Self::UpdateRelaunch, &[]),
            _ => return Err(InstanceCodecError::UnknownKind),
        };
        if object.keys().any(|key| !fields.contains(&key.as_str())) {
            return Err(InstanceCodecError::Malformed);
        }
        Ok(message)
    }
}

/// The links side of [`ShellState`]: the duplicate rule and the link kept while logged out.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LinkState {
    /// The last link run, and when (Unix milliseconds).
    last: Option<(DeepLink, i64)>,
    /// The last routable link received while logged out, and the account it waits for (the
    /// one it came through: the account being added, for a link to an instance with no
    /// account; multi-instance plan, Task 27). Only that account's login runs it.
    pending: Option<Pending>,
}

/// A link kept until login.
#[derive(Clone, PartialEq, Eq)]
struct Pending {
    link: DeepLink,
    /// The account it waits for.
    account: AccountKey,
    /// The instance it is bound to, for a link that named one (`LinkState::bind_pending`):
    /// a login on another instance drops it instead of running it (review of PR #1384).
    instance: Option<Origin>,
}

impl LinkState {
    /// Whether a link waits for the next login.
    #[must_use]
    pub const fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// The account the link kept until login waits for, if one is kept.
    #[must_use]
    pub fn pending_for(&self) -> Option<AccountKey> {
        self.pending.as_ref().map(|pending| pending.account)
    }

    /// Binds the link kept for `account` (if one is) to the instance `origin` that the link
    /// named: it runs only at a login on that instance, and a login on another one drops it
    /// (multi-instance spec §1: a link never reaches the wrong instance). The client calls
    /// this after handing an account a link to an instance (plan Task 27).
    pub(crate) fn bind_pending(&mut self, account: AccountKey, origin: Origin) {
        if let Some(pending) = self
            .pending
            .as_mut()
            .filter(|pending| pending.account == account)
        {
            pending.instance = Some(origin);
        }
    }

    /// Drops the link kept for `account`, if one is: that account is gone (an add given up,
    /// an account removed), and no login of it will ever run the link (#1381).
    pub(crate) fn drop_pending_for(&mut self, account: AccountKey) {
        if let Some(pending) = self.pending.take_if(|pending| pending.account == account) {
            tracing::info!(
                route = pending.link.kind(),
                "dropping the link kept until login: its account is gone"
            );
        }
    }

    /// The login of `from`, the account being added, brought the account `to` to the front
    /// instead (#1381): the link kept for `from` goes to `to` when `to` answers on the
    /// instance it is bound to (`origins`: `to`'s instance origins), else it is dropped. With
    /// `to` signed in, the link's actions are returned, for `to` to run now; else it waits
    /// for `to`'s login.
    pub(crate) fn hand_over(
        &mut self,
        from: AccountKey,
        to: AccountKey,
        origins: &[Origin],
        logged_in: bool,
    ) -> Vec<UserAction> {
        let Some(mut pending) = self.pending.take_if(|pending| pending.account == from) else {
            return Vec::new();
        };
        if pending
            .instance
            .as_ref()
            .is_some_and(|instance| !origins.contains(instance))
        {
            tracing::info!(
                route = pending.link.kind(),
                "dropping the link kept until login: the account in front is on another instance"
            );
            return Vec::new();
        }
        if logged_in {
            tracing::info!(
                route = pending.link.kind(),
                "running the link kept until login on the account in front"
            );
            return pending.link.actions();
        }
        tracing::info!(
            route = pending.link.kind(),
            "the link kept until login waits for the account in front"
        );
        pending.account = to;
        self.pending = Some(pending);
        Vec::new()
    }
}

impl fmt::Debug for LinkState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkState")
            .field("last", &self.last.as_ref().map(|(link, _)| link.kind()))
            .field(
                "pending",
                &self
                    .pending
                    .as_ref()
                    .map(|pending| (pending.link.kind(), pending.account.to_string())),
            )
            .finish()
    }
}

/// What the instance and link reducer reads of the store.
pub(crate) struct InstanceCtx {
    pub was_logged_in: bool,
    pub logged_in: bool,
    pub now: Timestamp,
    /// The account the store is ([`AccountKey::FIRST`] for a store on its own).
    pub account: AccountKey,
    /// The origin of the store's instance (the one a login is on).
    pub instance: Origin,
}

/// Second launches, links and launcher tasks. Returns the actions they lead to, applied
/// after the event.
pub(crate) fn reduce(
    shell: &mut ShellState,
    event: &CoreEvent,
    ctx: &InstanceCtx,
    effects: &mut Effects<'_>,
) -> Vec<CoreEvent> {
    let mut actions = Vec::new();
    match event {
        CoreEvent::Shell(ShellEvent::Instance(message)) => match message {
            InstanceMessage::Activate { token } => raise(token.as_ref(), effects),
            InstanceMessage::OpenUrl(url) => {
                open_link(&mut shell.links, url, ctx, effects, &mut actions);
            }
            InstanceMessage::Task(task) => run_task(*task, ctx, effects, &mut actions),
            InstanceMessage::UpdateRelaunch => {
                tracing::info!("the updater's new process is taking over; quitting");
                effects.push(Effect::Shell(ShellCommand::Quit));
            }
        },
        CoreEvent::User(UserAction::Shell(ShellAction::Link(url))) => {
            open_link(&mut shell.links, url, ctx, effects, &mut actions);
        }
        CoreEvent::User(UserAction::Shell(ShellAction::Task(task))) => {
            run_task(*task, ctx, effects, &mut actions);
        }
        _ => {}
    }
    if ctx.logged_in
        && !ctx.was_logged_in
        && let Some(pending) = shell
            .links
            .pending
            .take_if(|pending| pending.account == ctx.account)
    {
        if pending
            .instance
            .as_ref()
            .is_none_or(|instance| *instance == ctx.instance)
        {
            tracing::info!(
                route = pending.link.kind(),
                "running the link kept until login"
            );
            actions.extend(pending.link.actions());
        } else {
            tracing::info!(
                route = pending.link.kind(),
                "dropping the link kept until login: it named another instance"
            );
        }
    }
    actions.into_iter().map(CoreEvent::User).collect()
}

fn raise(token: Option<&ActivationToken>, effects: &mut Effects<'_>) {
    let command = match token {
        Some(token) if !token.as_str().is_empty() => WindowCommand::Activate(token.clone()),
        _ => WindowCommand::Raise,
    };
    effects.push(Effect::Window(command));
}

fn run_task(
    task: ShellTask,
    ctx: &InstanceCtx,
    effects: &mut Effects<'_>,
    actions: &mut Vec<UserAction>,
) {
    raise(None, effects);
    if !ctx.logged_in {
        return;
    }
    match task {
        // `mainWindow.webContents.send('open-settings')`: the last tab.
        ShellTask::OpenSettings => actions.push(UserAction::OpenSettings(None)),
        // `jump-list-new-dm`: `CreateDMModal`, the friend picker of a new DM.
        ShellTask::NewDirectMessage => actions.push(UserAction::OpenFriendPicker(None)),
    }
}

fn open_link(
    state: &mut LinkState,
    raw: &str,
    ctx: &InstanceCtx,
    effects: &mut Effects<'_>,
    actions: &mut Vec<UserAction>,
) {
    let link = match links::parse(raw) {
        Ok(link) => link,
        Err(error) => {
            tracing::warn!(%error, "link refused");
            return;
        }
    };
    let now = ctx.now.unix_millis();
    let window = i64::try_from(links::DUPLICATE_WINDOW.as_millis()).unwrap_or(i64::MAX);
    if let Some((last, at)) = &state.last
        && *last == link
        && now.saturating_sub(*at) < window
    {
        tracing::debug!(route = link.kind(), "the same link again: dropped");
        return;
    }
    state.last = Some((link.clone(), now));
    raise(None, effects);
    // An admin's registration link opens the form now, on the sign-in screen it reached (the
    // account on the instance it named, or the one being added there), never after a login
    // (#1550).
    if let DeepLink::Register(code) = &link {
        if ctx.logged_in {
            tracing::info!("a registration link while signed in: nothing to open");
        } else {
            tracing::info!(route = link.kind(), "opening the registration form");
            actions.push(UserAction::OpenRegistrationLink(code.clone()));
        }
        return;
    }
    if ctx.logged_in {
        tracing::info!(route = link.kind(), "opening a link");
        actions.extend(link.actions());
    } else if link != DeepLink::Unknown {
        tracing::info!(route = link.kind(), "keeping a link until login");
        state.pending = Some(Pending {
            link,
            account: ctx.account,
            instance: None,
        });
    }
}

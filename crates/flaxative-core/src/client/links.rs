//! Links to instances (multi-instance spec §7, last point; plan Task 27).
//!
//! - A link without a host (the client's own schemes) goes to the account shown, as today:
//!   nothing here touches it.
//! - A link to an instance (an `http`/`https` link from a second launch or
//!   [`ShellAction::Link`]) whose origin is a listed account's instance, web app or invite
//!   host (from that account's endpoints) goes to the front account when it is on that
//!   instance, else to the first account on it in rail order, which comes to the front. It
//!   reaches that account as the same link without its host ([`links::hostless`]), so the
//!   window is raised, the duplicate rule applies and a signed-out account keeps it until its
//!   login, as any link.
//! - A link to an instance with no account starts adding an account on its origin (or goes
//!   to the one being added there already), which keeps the link until its login on that
//!   instance: the kept link is bound to the origin it named, so a login after the user
//!   picked another instance drops it (`LinkState::bind_pending`). An add given up drops it;
//!   a login that brings an account listed already to the front hands it to that account
//!   when it is on the instance the link named, else drops it (#1381).
//! - An invite link in a message ([`UserAction::OpenExternal`]) that is, as a whole, an
//!   invite link of another listed account's instance (by whole origin and anchored:
//!   [`crate::invites::instance_invite_code`]) is not opened in the browser by the account
//!   it was clicked in: it becomes [`MachineRequest::OpenOnInstance`] and opens the invite
//!   on the account on that instance. Only the client reads another account's endpoints (spec §11), so the client, not the
//!   account's `invites` reducer, recognises it.
//!
//! Origins are compared whole (scheme, host and port), never by host alone (spec §11). A link
//! never carries a token: the account it goes to is chosen by origin, and the link reaches
//! it as a hostless link that names no instance.

use std::sync::Arc;

use url::{Origin, Url};

use crate::client::{AccountKey, Client};
use crate::effect::Effect;
use crate::event::{CoreEvent, UserAction};
use crate::machine::MachineRequest;
use crate::session::Session;
use crate::shell::links;
use crate::shell::{InstanceMessage, ShellAction, ShellEvent};

/// Effects as [`Client::apply`] returns them.
type Out = Vec<(Option<AccountKey>, Effect)>;

impl Client {
    /// When `event` is a link to an instance (a second launch's link, or a link action, that
    /// is an `http`/`https` link), opens it on the account on that instance and returns
    /// true; else false, and the event takes its usual way (a hostless link goes to the
    /// account it came through; anything else is refused as today).
    pub(super) fn instance_link(&mut self, event: &CoreEvent, out: &mut Out) -> bool {
        let raw = match event {
            CoreEvent::Shell(ShellEvent::Instance(InstanceMessage::OpenUrl(raw)))
            | CoreEvent::User(UserAction::Shell(ShellAction::Link(raw))) => raw,
            _ => return false,
        };
        if raw.len() > links::MAX_LINK_BYTES {
            return false;
        }
        let Ok(url) = Url::parse(raw) else {
            return false;
        };
        if links::link_origin(&url).is_none() {
            return false;
        }
        // A password reset link (#1350) is never opened from outside: it is pasted on the
        // login screen of the instance the person picked (review of #1468, M2). Nothing is
        // added, routed or kept for it.
        if crate::recovery::looks_like_reset_link(&url) {
            tracing::info!(
                "a password reset link from outside is not opened; paste it on a login screen"
            );
            return true;
        }
        self.open_on_instance(raw, &url, out);
        true
    }

    /// Before the account `from` takes `event`: an invite link in a message of another
    /// listed account's instance (not one of `from`'s own instance, which `from` opens
    /// itself) becomes [`MachineRequest::OpenOnInstance`]. Returns whether it did.
    pub(super) fn invite_elsewhere(
        &mut self,
        from: AccountKey,
        event: &CoreEvent,
        out: &mut Out,
    ) -> bool {
        let CoreEvent::User(UserAction::OpenExternal { url }) = event else {
            return false;
        };
        let Some(account) = self.account(from) else {
            return false;
        };
        // `from`'s own invites stay `from`'s, recognised as its `invites` reducer does.
        if account
            .app
            .session
            .endpoints
            .as_ref()
            .is_some_and(|endpoints| crate::invites::link_code(url, endpoints).is_some())
        {
            return false;
        }
        // Another account's only when the link as a whole is an invite link of its instance,
        // by whole origin (review of PR #1384): anything else stays a web link of `from`, so
        // a message never starts adding an account nor reaches an account it does not name.
        let Ok(parsed) = Url::parse(url.trim()) else {
            return false;
        };
        let elsewhere = self.accounts.iter().any(|account| {
            account.key != from && invite_code(&account.app.session, &parsed).is_some()
        });
        if !elsewhere {
            return false;
        }
        tracing::info!(account = %from, "an invite link of another account's instance");
        let follow_ups =
            self.apply_requests(from, vec![MachineRequest::OpenOnInstance(parsed)], out);
        for (to, follow_up) in follow_ups {
            self.route(to, follow_up, out);
        }
        true
    }

    /// Opens the link to an instance `raw` (parsed: `url`) on the account on its origin: the
    /// front account when it is on it, else the first listed one, which comes to the front;
    /// else the account being added on that origin, or a new one. A refused link does nothing.
    pub(super) fn open_on_instance(&mut self, raw: &str, url: &Url, out: &mut Out) {
        let Some(origin) = links::link_origin(url) else {
            tracing::debug!("not a link to an instance");
            return;
        };
        let target = self.account_on(&origin);
        let invite = target
            .and_then(|key| self.account(key))
            .and_then(|account| invite_code(&account.app.session, url));
        let link = match links::hostless(raw, url, invite.as_deref()) {
            Ok(link) => link,
            Err(error) => {
                tracing::warn!(%error, "link refused");
                return;
            }
        };
        let key = match target {
            Some(key) => {
                tracing::info!(account = %key, "a link to an instance with an account");
                self.bring_to_front(key, out);
                key
            }
            None => {
                let adding = self
                    .adding
                    .as_ref()
                    .filter(|adding| adding.app.session.instance.origin() == origin)
                    .map(|adding| adding.key);
                if let Some(key) = adding {
                    key
                } else {
                    let Ok(instance) = Url::parse(&origin.ascii_serialization()) else {
                        return;
                    };
                    if !self.start_adding(instance, out) {
                        return;
                    }
                    let Some(key) = self.adding.as_ref().map(|adding| adding.key) else {
                        return;
                    };
                    tracing::info!(account = %key, "a link to an instance with no account: adding one");
                    key
                }
            }
        };
        self.machine_event(
            key,
            CoreEvent::User(UserAction::Shell(ShellAction::Link(link))),
            out,
        );
        // Kept until login: bound to the instance it named, so a login after the user picked
        // another instance drops it instead of running it there (review of PR #1384).
        if self.machine.shell.links.pending_for() == Some(key) {
            Arc::make_mut(&mut self.machine)
                .shell
                .links
                .bind_pending(key, origin);
            self.share_machine(Some(key), out);
        }
    }

    /// The login of `from` brought the account `to` to the front instead
    /// ([`Client::divert_login`]): a link kept for `from` goes to `to` when `to` is on the
    /// instance the link named, else it is dropped (#1381). Returns the link's actions when
    /// `to` is signed in, for it to run now; signed out, `to` runs it at its login.
    pub(super) fn hand_over_link(
        &mut self,
        from: AccountKey,
        to: AccountKey,
        out: &mut Out,
    ) -> Vec<UserAction> {
        if self.machine.shell.links.pending_for() != Some(from) {
            return Vec::new();
        }
        let (origins, logged_in) = self.account(to).map_or_else(
            || (Vec::new(), false),
            |account| {
                (
                    instance_origins(&account.app.session),
                    account.app.session.user().is_some(),
                )
            },
        );
        let actions = Arc::make_mut(&mut self.machine)
            .shell
            .links
            .hand_over(from, to, &origins, logged_in);
        self.share_machine(None, out);
        actions
    }

    /// After an event: a link kept for an account the client no longer has (an add given
    /// up or replaced, an account removed) is dropped, as no login will run it (#1381).
    pub(super) fn drop_orphan_link(&mut self, out: &mut Out) {
        let Some(key) = self.machine.shell.links.pending_for() else {
            return;
        };
        if self.account(key).is_some() {
            return;
        }
        Arc::make_mut(&mut self.machine)
            .shell
            .links
            .drop_pending_for(key);
        self.share_machine(None, out);
    }

    /// The account on `origin`: the front one when it is on it, else the first in rail
    /// order.
    fn account_on(&self, origin: &Origin) -> Option<AccountKey> {
        let on = |key: AccountKey| {
            self.accounts
                .iter()
                .find(|account| account.key == key)
                .is_some_and(|account| instance_origins(&account.app.session).contains(origin))
        };
        self.front.filter(|front| on(*front)).or_else(|| {
            self.accounts
                .iter()
                .map(|account| account.key)
                .find(|key| on(*key))
        })
    }
}

/// The code of `url` when it is, as a whole, an invite link of the account's instance
/// ([`crate::invites::instance_invite_code`]: by whole origin, anchored).
fn invite_code(session: &Session, url: &Url) -> Option<String> {
    session
        .endpoints
        .as_ref()
        .and_then(|endpoints| crate::invites::instance_invite_code(url, endpoints))
}

/// The origins an account's instance answers links on: its instance's, its web app's and its
/// invite host's (from its endpoints).
pub(super) fn instance_origins(session: &Session) -> Vec<Origin> {
    let mut origins = vec![session.instance.origin()];
    if let Some(endpoints) = &session.endpoints {
        for base in std::iter::once(endpoints.webapp.as_str()).chain(endpoints.invite.as_deref()) {
            if let Ok(url) = Url::parse(base)
                && let Some(origin) = links::link_origin(&url)
                && !origins.contains(&origin)
            {
                origins.push(origin);
            }
        }
    }
    origins
}

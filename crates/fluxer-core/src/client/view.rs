//! [`ClientView`] and [`ClientSnapshot`]: every account and the machine, read together
//! (multi-instance spec §5.2). Only `Client` and the aggregators (badge, tray, notifications)
//! read several accounts; a function that takes `&App` never takes one of these.

use std::fmt;
use std::sync::Arc;

use crate::app::App;
use crate::client::AccountKey;
use crate::machine::Machine;
use crate::machine::settings::AccountRecord;

/// The client borrowed: the machine, every account in rail order, and the front one.
pub struct ClientView<'a> {
    pub machine: &'a Machine,
    pub accounts: Vec<(AccountKey, &'a App)>,
    pub front: Option<AccountKey>,
}

impl<'a> ClientView<'a> {
    /// One store on its own, as [`App::apply`] sees it: the account
    /// [`AccountKey::FIRST`], in front, and the store's own machine.
    #[must_use]
    pub fn solo(app: &'a App) -> ClientView<'a> {
        ClientView {
            machine: &app.machine,
            accounts: vec![(AccountKey::FIRST, app)],
            front: Some(AccountKey::FIRST),
        }
    }

    /// One store as itself: the account it is (its key), in front when the machine names it
    /// or names none (a store on its own), and the store's own machine. What a store decides
    /// about one of its own events reads this (its notification, multi-instance plan Task
    /// 24); it is [`ClientView::solo`] for a store on its own.
    #[must_use]
    pub(crate) fn of_account(app: &'a App) -> ClientView<'a> {
        let key = app.key();
        ClientView {
            machine: &app.machine,
            accounts: vec![(key, app)],
            front: app.machine.front.or(Some(key)),
        }
    }

    /// The front account's store; `None` without a front account.
    #[must_use]
    pub fn front_app(&self) -> Option<&'a App> {
        let front = self.front?;
        self.accounts
            .iter()
            .find(|(key, _)| *key == front)
            .map(|(_, app)| *app)
    }

    /// The account the call follows (multi-instance spec §8): the call's owner, else the
    /// account whose connection is on its way into a call, else the front account, else the
    /// first. What the overlay, the status API and the stream details read; `None` only
    /// without accounts.
    #[must_use]
    pub fn call_app(&self) -> Option<(AccountKey, &'a App)> {
        let owner = self
            .machine
            .voice
            .owner
            .and_then(|owner| self.accounts.iter().find(|(key, _)| *key == owner).copied());
        owner
            .or_else(|| {
                self.accounts
                    .iter()
                    .find(|(_, app)| app.voice.in_voice())
                    .copied()
            })
            .or_else(|| {
                let front = self.front?;
                self.accounts.iter().find(|(key, _)| *key == front).copied()
            })
            .or_else(|| self.accounts.first().copied())
    }
}

/// Keys only: a store's `Debug` would show who is signed in.
impl fmt::Debug for ClientView<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientView")
            .field("accounts", &keys(self.accounts.iter().map(|(key, _)| *key)))
            .field("front", &self.front)
            .finish_non_exhaustive()
    }
}

/// The client as the UI and the runtime receive it: one `Arc` clone per account and of the
/// machine, so taking one is cheap and it shares every store that has not changed since.
#[derive(Clone)]
pub struct ClientSnapshot {
    pub machine: Arc<Machine>,
    /// In rail order.
    pub accounts: Vec<(AccountKey, Arc<App>)>,
    pub front: Option<AccountKey>,
    /// The account being added, shown instead of the front one (plan decision 5).
    pub adding: Option<(AccountKey, Arc<App>)>,
    /// The account records as stored, in rail order ([`Client::records`]): who each listed
    /// account was signed in as, also once its token is refused (the rejected account's
    /// login screen prefills its username, spec §6.4; plan Task 21). Empty for a client that
    /// keeps no records.
    ///
    /// [`Client::records`]: crate::Client::records
    pub records: Vec<AccountRecord>,
}

impl ClientSnapshot {
    /// The account on screen: the one being added, else the front one, else the first.
    ///
    /// # Panics
    ///
    /// Never for a snapshot of a client ([`Client::snapshot`](crate::Client::snapshot)) or
    /// one made by [`ClientSnapshot::from_parts`], which always have an account or one being
    /// added; only for one whose fields were emptied by hand.
    #[must_use]
    pub fn shown(&self) -> (AccountKey, &Arc<App>) {
        if let Some((key, app)) = &self.adding {
            return (*key, app);
        }
        let front = self
            .front
            .and_then(|front| self.accounts.iter().find(|(key, _)| *key == front));
        let (key, app) = front
            .or_else(|| self.accounts.first())
            .expect("a client snapshot has an account or one being added");
        (*key, app)
    }

    /// The front account's store; `None` without a front account.
    #[must_use]
    pub fn front_app(&self) -> Option<&Arc<App>> {
        let front = self.front?;
        self.accounts
            .iter()
            .find(|(key, _)| *key == front)
            .map(|(_, app)| app)
    }

    /// The snapshot borrowed as a [`ClientView`].
    #[must_use]
    pub fn view(&self) -> ClientView<'_> {
        ClientView {
            machine: &self.machine,
            accounts: self
                .accounts
                .iter()
                .map(|(key, app)| (*key, &**app))
                .collect(),
            front: self.front,
        }
    }

    /// A snapshot of these parts, as the runtime holds them; `None` without an account and
    /// without one being added, which no client is ([`ClientSnapshot::shown`] needs one).
    #[must_use]
    pub fn from_parts(
        machine: Arc<Machine>,
        accounts: Vec<(AccountKey, Arc<App>)>,
        front: Option<AccountKey>,
        adding: Option<(AccountKey, Arc<App>)>,
    ) -> Option<ClientSnapshot> {
        if accounts.is_empty() && adding.is_none() {
            return None;
        }
        Some(ClientSnapshot {
            machine,
            accounts,
            front,
            adding,
            records: Vec::new(),
        })
    }

    /// The snapshot with the account records `records` ([`ClientSnapshot::records`]).
    #[must_use]
    pub fn with_records(mut self, records: Vec<AccountRecord>) -> ClientSnapshot {
        self.records = records;
        self
    }

    /// The record of account `key`, if the client keeps one.
    #[must_use]
    pub fn record(&self, key: AccountKey) -> Option<&AccountRecord> {
        self.records.iter().find(|record| record.key == key)
    }
}

/// Keys only: a store's `Debug` would show who is signed in.
impl fmt::Debug for ClientSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientSnapshot")
            .field("accounts", &keys(self.accounts.iter().map(|(key, _)| *key)))
            .field("front", &self.front)
            .field("adding", &self.adding.as_ref().map(|(key, _)| *key))
            .finish_non_exhaustive()
    }
}

/// The keys as `[a1, a2]`.
pub(crate) fn keys(keys: impl Iterator<Item = AccountKey>) -> KeyList {
    KeyList(keys.collect())
}

/// Shows keys as `a<N>`, the way logs name accounts.
pub(crate) struct KeyList(Vec<AccountKey>);

impl fmt::Debug for KeyList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(ToString::to_string))
            .finish()
    }
}

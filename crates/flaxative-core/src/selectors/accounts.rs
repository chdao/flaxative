//! What the accounts are called where they are told apart (multi-instance spec §6.1, plan
//! Task 16): the rail group's label and its tooltip. What the new views read about the
//! accounts (plan Task 17): the Accounts tab's rows ([`accounts_tab`], spec §6.5), the
//! settings sidebar's header ([`settings_header`]) and the mentions a group's home button
//! carries ([`home_mentions`], spec §6.1).

use url::Url;

use crate::app::App;
use crate::client::health::listed_health;
use crate::client::{AccountKey, ClientView};
use crate::machine::settings::AccountRecord;
use crate::machine::{AccountHealth, Machine};

/// The label of account `key`'s rail group and the tooltip that goes with it.
///
/// The label is the instance's host without `www.` (with its port when the URL names one,
/// so two instances on one host differ). When another account of `records` is on the same
/// origin (scheme, host and port), the label is the account's username instead and the host
/// is the tooltip; an account whose username is not known yet keeps the host. An account
/// `records` does not name is called by its key.
#[must_use]
pub fn group_label(records: &[AccountRecord], key: AccountKey) -> (String, Option<String>) {
    let Some(record) = records.iter().find(|record| record.key == key) else {
        return (key.to_string(), None);
    };
    let host = host_label(&record.instance);
    let origin = record.instance.origin();
    let shared = records
        .iter()
        .any(|other| other.key != key && other.instance.origin() == origin);
    match record.username.as_deref() {
        Some(username) if shared && !username.is_empty() => (username.to_owned(), Some(host)),
        _ => (host, None),
    }
}

/// The host without a leading `www.`, with the port when the URL names one.
pub(crate) fn host_label(instance: &Url) -> String {
    let host = instance.host_str().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host);
    match instance.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

/// One row of the Accounts tab (spec §6.5): the account's avatar, username, instance host and
/// state, whether it is in front, and which of "Move up" and "Move down" it offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRow {
    pub key: AccountKey,
    /// The signed-in user's username; empty while the account has never named one.
    pub username: String,
    /// The user's avatar hash.
    pub avatar: Option<String>,
    /// The instance's host without `www.`, with the port when the URL names one.
    pub host: String,
    pub health: AccountHealth,
    pub front: bool,
    /// Not the first in rail order.
    pub can_move_up: bool,
    /// Not the last in rail order.
    pub can_move_down: bool,
}

/// The Accounts tab's rows: one per account of `view`, in rail order (the account being
/// added has none). Who an account is comes from its record in `records`, else from its
/// session (a store on its own keeps no records); its health is the one the rail shows (the
/// briefs' [`listed_health`]).
#[must_use]
pub fn accounts_tab(view: &ClientView<'_>, records: &[AccountRecord]) -> Vec<AccountRow> {
    let last = view.accounts.len().saturating_sub(1);
    view.accounts
        .iter()
        .enumerate()
        .map(|(index, (key, app))| {
            let record = records.iter().find(|record| record.key == *key);
            let user = app.session.user();
            let username = record
                .and_then(|record| record.username.clone())
                .or_else(|| user.map(|user| user.username.clone()))
                .unwrap_or_default();
            let avatar = match record {
                Some(record) => record.avatar.clone(),
                None => user.and_then(|user| user.avatar.clone()),
            };
            let instance = record.map_or(&app.session.instance, |record| &record.instance);
            AccountRow {
                key: *key,
                username,
                avatar,
                host: host_label(instance),
                health: listed_health(app, record),
                front: view.front == Some(*key),
                can_move_up: index > 0,
                can_move_down: index < last,
            }
        })
        .collect()
}

/// The settings sidebar's header (spec §6.5): the front account's label, as the rail names
/// it, when there are several accounts; `None` with one (the sidebar is today's).
#[must_use]
pub fn settings_header(machine: &Machine) -> Option<String> {
    if machine.accounts.len() < 2 {
        return None;
    }
    let front = machine.front?;
    machine
        .accounts
        .iter()
        .find(|brief| brief.key == front)
        .map(|brief| brief.label.clone())
}

/// The mentions a group's home button carries when its account is not in front (spec §6.1):
/// the sum of the mention badges of the DMs and group DMs the rail lists for it
/// ([`rail_dms`](crate::selectors::sidebar::rail_dms)). Guild mentions are on the guilds'
/// own icons.
#[must_use]
pub fn home_mentions(app: &App) -> u32 {
    crate::selectors::sidebar::rail_dms(app)
        .iter()
        .map(|row| row.mention_count)
        .fold(0, u32::saturating_add)
}

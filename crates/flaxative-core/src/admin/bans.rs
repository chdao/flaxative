//! The Bans tab (spec §3.5): list, search, details, revoke.
//!
//! As `GT/GuildBansTab.tsx`: the whole list is fetched (`GET /guilds/{id}/bans`) each time
//! the tab opens; the search is the original's client-side `matchSorter` over the display
//! name, the username, the tag and the reason; a row's menu (`AM/BannedUserContextMenu.tsx`)
//! has "View details" (`feat/moderation/components/modals/BanDetailsModal.tsx`) and
//! "Revoke ban", which asks first and then sends `DELETE /guilds/{id}/bans/{user}`; its
//! answer shows the original's toast and fetches the list again. `GUILD_BAN_REMOVE` drops a
//! row at once and `GUILD_BAN_ADD` (which carries only the user's id) fetches the list again.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::{GuildBan, UserPartial};
use fluxer_proto::{GatewayEvent, Snowflake, Timestamp};

use super::guild::GuildTab;
use super::{Admin, AdminAction, AdminCtx, Loadable, ModerationModal};
use crate::app::App;
use crate::chat::Confirm;
use crate::effect::{ApiRequest, Effects};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::menus::{MenuItem, MenuItemId, MenuModel};
use crate::selectors::profile::{short_date, user_tag};

/// The tab's heading (`GuildBansTab.tsx`).
pub const BANNED_USERS: &str = msg!("Banned users");
/// The line under the heading.
pub const BANS_SUBTITLE: &str = msg!("View and manage banned users.");
/// The search field's placeholder (`SEARCH_BANS_DESCRIPTOR`).
pub const SEARCH_BANS: &str = msg!("Search bans");
/// Under the spinner while the list loads.
pub const LOADING_BANNED_USERS: &str = msg!("Loading banned users");
/// The empty slate's title.
pub const NO_BANNED_USERS: &str = msg!("No banned users");
/// The empty slate's text.
pub const NO_BANNED_USERS_TEXT: &str = msg!("No users are currently banned from this community.");
/// The notice when the search matches nothing.
pub const NO_BANS_MATCH: &str = msg!("No bans found matching your search.");
/// The error modal's title when the list does not load (`COULDN_T_LOAD_BANS_DESCRIPTOR`).
pub const COULDNT_LOAD_BANS: &str = msg!("Couldn't load bans");
/// The error modal's title when a revoke fails (`COULDN_T_REVOKE_BAN_DESCRIPTOR`).
pub const COULDNT_REVOKE_BAN: &str = msg!("Couldn't revoke ban");
/// The error modals' text (`TRY_AGAIN_IN_A_MOMENT_DESCRIPTOR`).
pub const TRY_AGAIN_IN_A_MOMENT: &str = msg!("Try again in a moment.");
/// The menu row, the confirm's title and button, the details modal's button
/// (`REVOKE_BAN_DESCRIPTOR`).
pub const REVOKE_BAN: &str = msg!("Revoke ban");
/// The menu row that opens the details.
pub const VIEW_DETAILS: &str = msg!("View details");
/// The details modal's title (`BAN_DETAILS_DESCRIPTOR`).
pub const BAN_DETAILS: &str = msg!("Ban details");
/// The details modal's "Reason" label.
pub const REASON: &str = msg!("Reason");
/// The details modal's reason when there is none.
pub const NO_REASON_PROVIDED: &str = msg!("No reason provided");
/// The details modal's "Banned on" label.
pub const BANNED_ON: &str = msg!("Banned on");
/// The details modal's "Expires" label (`EXPIRES_DESCRIPTOR`).
pub const EXPIRES: &str = msg!("Expires");
/// The details modal's "Banned by" label.
pub const BANNED_BY: &str = msg!("Banned by");
/// "Banned by" when the client does not know the moderator.
pub const UNKNOWN: &str = msg!("Unknown");
/// The details modal's secondary button (`CLOSE_DESCRIPTOR`).
pub const CLOSE: &str = msg!("Close");
/// The confirm's secondary button (`CANCEL_DESCRIPTOR`).
pub const CANCEL: &str = msg!("Cancel");

/// The Bans tab and a banned user's menu (`AM/BannedUserContextMenu.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BanListAction {
    /// The tab's search.
    Search(String),
    /// "View details" of this user's ban.
    Details(Snowflake),
    /// "Revoke ban"; without `confirmed` it asks first.
    Revoke { user_id: Snowflake, confirmed: bool },
}

/// What a list tab shows: the spinner, the failure, or the rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListState<T> {
    Loading,
    /// The original's message for the failure.
    Failed(Notice),
    Rows(T),
}

/// A short text in place of the rows: a status slate (title and text) or a notice (text
/// only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: Option<&'static str>,
    pub description: &'static str,
}

/// What the Bans tab shows.
#[derive(Clone, Debug, PartialEq)]
pub struct BansModel {
    pub guild_id: Snowflake,
    /// [`BANNED_USERS`].
    pub title: &'static str,
    /// [`BANS_SUBTITLE`].
    pub subtitle: &'static str,
    /// The rows, filtered and ranked by `search`.
    pub state: ListState<Vec<BanRow>>,
    /// The search field's text.
    pub search: String,
    /// What shows when there is no row: [`NO_BANNED_USERS`] without bans,
    /// [`NO_BANS_MATCH`] when the search matches none.
    pub empty_text: Option<Notice>,
}

/// One banned user (`UserListItem` of `GuildBansTab.tsx`).
#[derive(Clone, Debug, PartialEq)]
pub struct BanRow {
    /// The user, for the avatar.
    pub user: UserPartial,
    /// `getDisplayName`: the display name they chose, else the username.
    pub name: String,
    /// `username#discriminator` (`formatUserTag`).
    pub tag: String,
    pub reason: Option<String>,
    /// When a temporary ban ends.
    pub expires: Option<Timestamp>,
}

/// The "Ban details" modal.
#[derive(Clone, Debug, PartialEq)]
pub struct BanDetailsModel {
    pub guild_id: Snowflake,
    /// [`BAN_DETAILS`].
    pub title: &'static str,
    pub user: UserPartial,
    pub name: String,
    pub tag: String,
    /// `None`: [`NO_REASON_PROVIDED`].
    pub reason: Option<String>,
    /// `getFormattedShortDate`, e.g. `Nov 14, 2026`.
    pub banned_on: String,
    /// The end of a temporary ban, as `banned_on`; `None` hides the row.
    pub expires: Option<String>,
    /// The moderator's display name; `None`: [`UNKNOWN`].
    pub banned_by: Option<String>,
    /// The moderator, for the avatar, when known.
    pub moderator: Option<UserPartial>,
    /// "Revoke ban" in the footer.
    pub can_revoke: bool,
}

/// The Bans tab's own state: the search, and the requests on their way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BansTab {
    search: String,
    /// The `GET /guilds/{id}/bans` out, by effect.
    fetching: BTreeMap<EffectId, Snowflake>,
    /// The `DELETE /guilds/{id}/bans/{user}` out, by effect, with the name for the toast.
    revoking: BTreeMap<EffectId, Revoke>,
    /// The guild whose Bans tab was open after the last event.
    open: Option<Snowflake>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Revoke {
    guild_id: Snowflake,
    user_id: Snowflake,
    name: String,
}

/// The Bans tab of the open community settings, when it is the open tab.
#[must_use]
pub fn model(app: &App) -> Option<BansModel> {
    let settings = app.admin.guild_settings.as_ref()?;
    if settings.tab != GuildTab::Bans {
        return None;
    }
    let search = app.admin.bans_tab.search.clone();
    let (state, empty_text) = match &settings.bans {
        Loadable::Idle | Loadable::Loading => (ListState::Loading, None),
        Loadable::Failed(_) => (
            ListState::Failed(Notice {
                title: Some(t(COULDNT_LOAD_BANS)),
                description: t(TRY_AGAIN_IN_A_MOMENT),
            }),
            None,
        ),
        Loadable::Loaded(bans) => {
            let rows: Vec<BanRow> = filter(bans, &search, app.session.unique_usernames)
                .into_iter()
                .map(|ban| BanRow {
                    user: ban.user.clone(),
                    name: display_name(&ban.user),
                    tag: user_tag(&ban.user, app.session.unique_usernames),
                    reason: ban.reason.clone(),
                    expires: ban.expires_at,
                })
                .collect();
            let empty = if bans.is_empty() {
                Some(Notice {
                    title: Some(t(NO_BANNED_USERS)),
                    description: t(NO_BANNED_USERS_TEXT),
                })
            } else if rows.is_empty() {
                Some(Notice {
                    title: None,
                    description: t(NO_BANS_MATCH),
                })
            } else {
                None
            };
            (ListState::Rows(rows), empty)
        }
    };
    Some(BansModel {
        guild_id: settings.guild_id,
        title: t(BANNED_USERS),
        subtitle: t(BANS_SUBTITLE),
        state,
        search,
        empty_text,
    })
}

/// The open "Ban details" modal (`BanDetailsModal.tsx`).
#[must_use]
pub fn details_model(app: &App) -> Option<BanDetailsModel> {
    let Some(ModerationModal::BanDetails { guild_id, user_id }) = app.admin.moderation else {
        return None;
    };
    let ban = loaded_ban(&app.admin, guild_id, user_id)?;
    let moderator = app.users.get(ban.moderator_id).cloned();
    Some(BanDetailsModel {
        guild_id,
        title: t(BAN_DETAILS),
        user: ban.user.clone(),
        name: display_name(&ban.user),
        tag: user_tag(&ban.user, app.session.unique_usernames),
        reason: ban.reason.clone().filter(|reason| !reason.is_empty()),
        banned_on: short_date(app.local(ban.banned_at)),
        expires: ban.expires_at.map(|at| short_date(app.local(at))),
        banned_by: moderator.as_ref().map(display_name),
        moderator,
        can_revoke: true,
    })
}

/// The menu of a banned user's row (`AM/BannedUserContextMenu.tsx`): "View details", then
/// "Revoke ban" in its own group, in the danger colour. Empty for a user who is not listed.
#[must_use]
pub fn row_menu(app: &App, user_id: Snowflake) -> MenuModel {
    let listed = open_tab(&app.admin)
        .is_some_and(|guild_id| loaded_ban(&app.admin, guild_id, user_id).is_some());
    if !listed {
        return MenuModel::default();
    }
    let action = |action: BanListAction| UserAction::Admin(AdminAction::Bans(action));
    MenuModel {
        groups: vec![
            vec![MenuItem::action(
                MenuItemId::VIEW_BAN_DETAILS,
                t(VIEW_DETAILS),
                action(BanListAction::Details(user_id)),
            )],
            vec![
                MenuItem::action(
                    MenuItemId::REVOKE_BAN,
                    t(REVOKE_BAN),
                    action(BanListAction::Revoke {
                        user_id,
                        confirmed: false,
                    }),
                )
                .with_danger(),
            ],
        ],
    }
}

/// The text of the "Revoke ban" confirm for `user_id` (`GuildBansTab.tsx` `handleUnban`);
/// `None` when the user is not listed.
#[must_use]
pub fn revoke_confirm_text(app: &App, user_id: Snowflake) -> Option<String> {
    let guild_id = open_tab(&app.admin)?;
    let ban = loaded_ban(&app.admin, guild_id, user_id)?;
    Some(tf!(
        msg!(
            "Are you sure you want to revoke the ban for {username}? They will be able to rejoin the community."
        ),
        username = display_name(&ban.user)
    ))
}

/// `getDisplayName`: the display name the user chose, else the username.
fn display_name(user: &UserPartial) -> String {
    user.global_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&user.username)
        .to_owned()
}

/// The ban of `user_id` in the loaded list of `guild_id`'s open settings.
fn loaded_ban(admin: &Admin, guild_id: Snowflake, user_id: Snowflake) -> Option<&GuildBan> {
    let settings = admin
        .guild_settings
        .as_ref()
        .filter(|settings| settings.guild_id == guild_id)?;
    match &settings.bans {
        Loadable::Loaded(bans) => bans.iter().find(|ban| ban.user.id == user_id),
        _ => None,
    }
}

/// The open Bans tab's guild.
fn open_tab(admin: &Admin) -> Option<Snowflake> {
    admin
        .guild_settings
        .as_ref()
        .filter(|settings| settings.tab == GuildTab::Bans)
        .map(|settings| settings.guild_id)
}

/// Every Bans tab event.
pub(crate) fn reduce(
    admin: &mut Admin,
    event: &CoreEvent,
    _ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(UserAction::Admin(AdminAction::Bans(action))) => {
            on_action(admin, action, confirm, effects);
        }
        CoreEvent::User(UserAction::Admin(AdminAction::CloseModal)) => {
            if matches!(admin.moderation, Some(ModerationModal::BanDetails { .. })) {
                admin.moderation = None;
            }
        }
        CoreEvent::Api(ApiResult::Bans { guild_id, bans }) => {
            admin.bans_tab.fetching.retain(|_, guild| guild != guild_id);
            if open_tab(admin) == Some(*guild_id)
                && let Some(settings) = admin.guild_settings.as_mut()
            {
                settings.bans = Loadable::Loaded(bans.clone());
            }
        }
        CoreEvent::Api(ApiResult::MemberUnbanned { guild_id, user_id }) => {
            let ours = admin
                .bans_tab
                .revoking
                .iter()
                .find(|(_, revoke)| revoke.guild_id == *guild_id && revoke.user_id == *user_id)
                .map(|(id, _)| *id);
            let Some(revoke) = ours.and_then(|id| admin.bans_tab.revoking.remove(&id)) else {
                return;
            };
            admin.toast = Some(tf!(
                msg!("Revoked ban for {username}"),
                username = revoke.name
            ));
            if open_tab(admin) == Some(*guild_id) {
                fetch(admin, *guild_id, effects);
            }
        }
        CoreEvent::EffectFailed { id, .. } => {
            if let Some(guild_id) = admin.bans_tab.fetching.remove(id) {
                if let Some(settings) = admin
                    .guild_settings
                    .as_mut()
                    .filter(|settings| settings.guild_id == guild_id)
                    && matches!(settings.bans, Loadable::Loading)
                {
                    settings.bans = Loadable::Failed(t(COULDNT_LOAD_BANS).to_owned());
                }
            } else if admin.bans_tab.revoking.remove(id).is_some() {
                admin.error = Some(format!(
                    "{}. {}",
                    t(COULDNT_REVOKE_BAN),
                    t(TRY_AGAIN_IN_A_MOMENT)
                ));
            }
        }
        CoreEvent::Gateway(GatewayEvent::GuildBanAdd { guild_id, .. }) => {
            if open_tab(admin) == Some(*guild_id)
                && admin
                    .guild_settings
                    .as_ref()
                    .is_some_and(|settings| matches!(settings.bans, Loadable::Loaded(_)))
            {
                fetch(admin, *guild_id, effects);
            }
        }
        CoreEvent::Gateway(GatewayEvent::GuildBanRemove { guild_id, user }) => {
            if let Some(settings) = admin
                .guild_settings
                .as_mut()
                .filter(|settings| settings.guild_id == *guild_id)
                && let Loadable::Loaded(bans) = &mut settings.bans
            {
                bans.retain(|ban| ban.user.id != user.id());
            }
        }
        _ => {}
    }
}

fn on_action(
    admin: &mut Admin,
    action: &BanListAction,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    let Some(guild_id) = open_tab(admin) else {
        return;
    };
    match action {
        BanListAction::Search(query) => admin.bans_tab.search.clone_from(query),
        BanListAction::Details(user_id) => {
            if loaded_ban(admin, guild_id, *user_id).is_some() {
                admin.moderation = Some(ModerationModal::BanDetails {
                    guild_id,
                    user_id: *user_id,
                });
            }
        }
        BanListAction::Revoke { user_id, confirmed } => {
            let Some(name) =
                loaded_ban(admin, guild_id, *user_id).map(|ban| display_name(&ban.user))
            else {
                return;
            };
            // The details modal closes as the confirm opens (`BanDetailsModal.handleRevoke`).
            if matches!(
                admin.moderation,
                Some(ModerationModal::BanDetails { user_id: shown, .. }) if shown == *user_id
            ) {
                admin.moderation = None;
            }
            let asked = Confirm::RevokeBan {
                guild_id,
                user_id: *user_id,
            };
            if !confirmed {
                *confirm = Some(asked);
                return;
            }
            if confirm.as_ref() == Some(&asked) {
                *confirm = None;
            }
            let id = effects.api(ApiRequest::UnbanMember {
                guild_id,
                user_id: *user_id,
            });
            admin.bans_tab.revoking.insert(
                id,
                Revoke {
                    guild_id,
                    user_id: *user_id,
                    name,
                },
            );
        }
    }
}

/// `GET /guilds/{id}/bans`.
fn fetch(admin: &mut Admin, guild_id: Snowflake, effects: &mut Effects<'_>) {
    let id = effects.api(ApiRequest::FetchBans { guild_id });
    admin.bans_tab.fetching.insert(id, guild_id);
}

/// After every event: the tab that just opened fetches its list (the original fetches on
/// every mount); a tab that closed forgets its list and its search.
pub(crate) fn sync(admin: &mut Admin, effects: &mut Effects<'_>) {
    let open = open_tab(admin);
    if open != admin.bans_tab.open {
        admin.bans_tab.search.clear();
        admin.bans_tab.open = open;
        if let Some(guild_id) = open {
            if let Some(settings) = admin.guild_settings.as_mut() {
                settings.bans = Loadable::Loading;
            }
            fetch(admin, guild_id, effects);
        }
    }
    if let Some(settings) = admin.guild_settings.as_mut()
        && settings.tab != GuildTab::Bans
    {
        settings.bans = Loadable::Idle;
    }
}

/// `matchSorter(bans, query, {keys: [displayName, username, tag, reason]})`: every ban when
/// the query is empty, else the ones that match, best first.
fn filter<'a>(bans: &'a [GuildBan], query: &str, unique_usernames: bool) -> Vec<&'a GuildBan> {
    if query.is_empty() {
        return bans.iter().collect();
    }
    let mut ranked: Vec<(Rank, &GuildBan)> = bans
        .iter()
        .filter_map(|ban| {
            let keys = [
                display_name(&ban.user),
                ban.user.username.clone(),
                user_tag(&ban.user, unique_usernames),
                ban.reason.clone().unwrap_or_default(),
            ];
            best_rank(&keys, query).map(|rank| (rank, ban))
        })
        .collect();
    ranked.sort_by(|(a, _), (b, _)| a.cmp_best_first(b));
    ranked.into_iter().map(|(_, ban)| ban).collect()
}

/// How one item matched: match-sorter's `rank`, `keyIndex` and `rankedValue`.
#[derive(Clone, Debug)]
struct Rank {
    rank: f64,
    key: usize,
    value: String,
}

impl Rank {
    /// `sortRankedValues`: the higher rank, then the lower key index, then the matched
    /// text (`localeCompare`, approximated by a case-insensitive comparison).
    fn cmp_best_first(&self, other: &Self) -> Ordering {
        other
            .rank
            .total_cmp(&self.rank)
            .then(self.key.cmp(&other.key))
            .then_with(|| {
                self.value
                    .to_lowercase()
                    .cmp(&other.value.to_lowercase())
                    .then(self.value.cmp(&other.value))
            })
    }
}

/// match-sorter 8.3.0's rankings (the fork's version).
const CASE_SENSITIVE_EQUAL: f64 = 7.0;
const EQUAL: f64 = 6.0;
const STARTS_WITH: f64 = 5.0;
const WORD_STARTS_WITH: f64 = 4.0;
const CONTAINS: f64 = 3.0;
const ACRONYM: f64 = 2.0;
const MATCHES: f64 = 1.0;
const NO_MATCH: f64 = 0.0;

/// `getHighestRanking`: the best key, the first one winning a tie; `None` under the
/// default threshold (`MATCHES`).
fn best_rank(keys: &[String], query: &str) -> Option<Rank> {
    let mut best: Option<Rank> = None;
    for (key, value) in keys.iter().enumerate() {
        let rank = match_ranking(value, query);
        if best.as_ref().is_none_or(|best| rank > best.rank) {
            best = Some(Rank {
                rank,
                key,
                value: value.clone(),
            });
        }
    }
    best.filter(|best| best.rank >= MATCHES)
}

/// `getMatchRanking` (accents are not folded).
fn match_ranking(test: &str, query: &str) -> f64 {
    if query.chars().count() > test.chars().count() {
        return NO_MATCH;
    }
    if test == query {
        return CASE_SENSITIVE_EQUAL;
    }
    let test: Vec<char> = test.to_lowercase().chars().collect();
    let query: Vec<char> = query.to_lowercase().chars().collect();
    let found = indexes_of(&test, &query);
    let first = found.first().copied();
    if test.len() == query.len() && first == Some(0) {
        return EQUAL;
    }
    if first == Some(0) {
        return STARTS_WITH;
    }
    if found
        .iter()
        .any(|index| *index > 0 && test[*index - 1] == ' ')
    {
        return WORD_STARTS_WITH;
    }
    if first.is_some() {
        return CONTAINS;
    }
    if query.len() == 1 {
        return NO_MATCH;
    }
    if contains(&acronym(&test), &query) {
        return ACRONYM;
    }
    closeness_ranking(&test, &query)
}

/// Every index where `needle` starts in `haystack`.
fn indexes_of(haystack: &[char], needle: &[char]) -> Vec<usize> {
    if needle.is_empty() {
        return (0..=haystack.len()).collect();
    }
    haystack
        .windows(needle.len())
        .enumerate()
        .filter(|(_, window)| *window == needle)
        .map(|(index, _)| index)
        .collect()
}

fn contains(haystack: &[char], needle: &[char]) -> bool {
    needle.is_empty()
        || haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// `getAcronym`: the first character of each word, words split on spaces and hyphens.
fn acronym(text: &[char]) -> Vec<char> {
    let mut acronym = Vec::new();
    let mut previous = ' ';
    for &ch in text {
        let previous_delimiter = previous == ' ' || previous == '-';
        let delimiter = ch == ' ' || ch == '-';
        if previous_delimiter && !delimiter {
            acronym.push(ch);
        }
        previous = ch;
    }
    acronym
}

/// `getClosenessRanking`: every query character in order, ranked between `MATCHES` and
/// `MATCHES + 1` by how close together they are.
#[allow(clippy::cast_precision_loss)] // lengths of names and reasons
fn closeness_ranking(test: &[char], query: &[char]) -> f64 {
    let find = |ch: char, from: usize| -> Option<usize> {
        Some(test.iter().skip(from).position(|c| *c == ch)? + from + 1)
    };
    let Some(&first_char) = query.first() else {
        return NO_MATCH;
    };
    let Some(first) = find(first_char, 0) else {
        return NO_MATCH;
    };
    let mut position = first;
    for &ch in &query[1..] {
        match find(ch, position) {
            Some(next) => position = next,
            None => return NO_MATCH,
        }
    }
    let spread = (position - first) as f64;
    MATCHES + 1.0 / spread.max(1.0)
}

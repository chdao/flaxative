//! The quick switcher (Daily use spec §3.7, §6.2 "Quick switcher"; the original's
//! `feat/search/state/QuickSwitcher.tsx`, `QuickSwitcherResultGenerators.ts`,
//! `QuickSwitcherCandidateBuilder.ts` and the scoring of
//! `feat/search/utils/SearchTextMatching.ts` and
//! `feat/app/components/dialogs/shared/ForwardDestinationSearch.ts`).
//!
//! - **State**: [`Switcher`] holds whether it is open, the query, the highlighted row and the
//!   recently visited channels (`SelectedChannel.recentlyVisitedChannels`), loaded from the
//!   `[navigation]` table at startup and written back with `PersistOp::Navigation` on every
//!   selection (newest first, one per channel, at most
//!   [`MAX_RECENTLY_VISITED_CHANNELS`]).
//! - **Model**: [`switcher`] computes what the modal shows from the whole store: with an
//!   empty query "Previous channels" (≤ 3 when another section shows, else ≤ 7; the current
//!   channel left out), "Mentions" (newest first) and "Unread channels" (the current guild's
//!   text channels that are unread, not muted and notify all messages); the first three
//!   previous channels are left out of the other sections. A query is matched against users,
//!   group DMs, text and voice channels and guilds (not the current one), ≤ 5 of each, 100
//!   when only one kind matches; the prefixes `@` (users; in a guild its members and the
//!   friends), `@@` (all users), `#` (text channels), `!` (voice channels) and `*` (guilds)
//!   search one kind, and alone list it. A link to a channel or a message of this instance
//!   comes first ("Go to message"). With several accounts the other accounts follow the
//!   results as "Switch to {label}" rows (multi-instance spec §6.2, plan Task 17): all of
//!   them with an empty query, those whose label or tooltip matches a query, none in a
//!   prefix mode. Their labels are the machine's ([`Machine::accounts`]), the only thing a
//!   store knows of the other accounts.
//! - **Keys**: Up/Down wrap over the rows (headers are not rows); Enter or a click selects a
//!   row: the DM, channel or guild opens and the switcher closes. A "Switch to" row closes
//!   it and asks the client to bring that account to the front
//!   ([`MachineRequest::BringToFront`], taken with [`Switcher::take_request`]).
//!
//! Left out (spec §17 Q12): "virtual guilds" (Home, Favorites), settings pages, the server
//! member fetch (`@` searches the members the client has) and other accounts' channels and
//! people (multi-instance spec §6.2: no search across accounts). Threads are not
//! listed (they open in the side panel, not as the selected channel). The original's channel
//! frecency is replaced by the recent visits: a recently visited channel gets the frecency
//! bonus. The confusables fold uses a short table of the common look-alikes (Cyrillic,
//! Greek, full-width forms, `0`/`1`) and folds Latin diacritics; the original loads the
//! whole Unicode confusables list.
//!
//! [`Machine::accounts`]: crate::Machine::accounts

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::{MessageNotifications, RelationshipType};
use fluxer_proto::{Channel, ChannelType, Permissions, Snowflake, UserPartial};
use url::Url;

use crate::app::App;
use crate::channels::Channels;
use crate::client::AccountKey;
use crate::event::{CoreEvent, GuildKey, MuteTarget, SwitcherAction, UserAction};
use crate::machine::MachineRequest;
use crate::machine::settings::AccountLocal;
use crate::media_urls::{Avatar, MediaImage, default_avatar_index, guild_icon, user_avatar};
use crate::persist::{ChannelVisit, MAX_RECENTLY_VISITED_CHANNELS, NavigationStored, PersistOp};
use crate::selectors::profile::user_tag;
use crate::selectors::sidebar::{
    ChannelIcon, DmAvatar, can_view, dm_name, dm_row, guild_order, row_icon,
};
use crate::ui::UiState;

/// The search field's placeholder.
pub const PLACEHOLDER: &str = msg!("Search for channels, people, or communities");
/// The empty state's title.
pub const NO_MATCHES: &str = msg!("No matches found");
/// The empty state's hint.
pub const NO_MATCHES_HINT: &str =
    msg!("Try a different name or use @ / # / ! / * prefixes to filter results.");
/// The section of the recently visited channels.
pub const PREVIOUS_CHANNELS: &str = msg!("Previous channels");
/// The section of the channels with mentions.
pub const MENTIONS: &str = msg!("Mentions");
/// The section of the current guild's unread channels.
pub const UNREAD_CHANNELS: &str = msg!("Unread channels");
/// The title of a link row.
pub const GO_TO_MESSAGE: &str = msg!("Go to message");
/// The start of an account row's title in English, "Switch to {accountName}" (multi-instance
/// spec §6.2).
pub const SWITCH_TO: &str = msg!("Switch to");

/// `HISTORY_LIMIT`: the visits looked at, the current channel included.
const HISTORY_LIMIT: usize = 8;
/// `PREVIOUS_CHANNELS_WITH_SECTIONS`.
const PREVIOUS_WITH_SECTIONS: usize = 3;
/// `PREVIOUS_CHANNELS_ALONE`.
const PREVIOUS_ALONE: usize = 7;
/// `HISTORY_HIDDEN_FROM_SECTIONS`.
const HISTORY_HIDDEN_FROM_SECTIONS: usize = 3;
/// `CATEGORY_LIMIT`.
const CATEGORY_LIMIT: usize = 5;
/// `MODE_LIMIT`.
const MODE_LIMIT: usize = 100;
/// `RECENT_AUTHOR_LIMIT`.
const RECENT_AUTHOR_LIMIT: usize = 100;
/// `SCORE_SCALE`.
const SCORE_SCALE: f64 = 1000.0;
/// `LISTING_TEXT_SCORE`.
const LISTING_TEXT_SCORE: f64 = 7.0;
/// `LISTING_VOICE_IN_TEXT_SCORE`.
const LISTING_VOICE_IN_TEXT_SCORE: f64 = 6.0;
/// `LISTING_FRECENCY_BONUS` and `CHANNEL_FRECENCY_BONUS`.
const FRECENCY_BONUS: f64 = 3.0;
/// `FRIEND_BOOST`.
const FRIEND_BOOST: f64 = 0.2;
/// `OPEN_DM_BOOST`.
const OPEN_DM_BOOST: f64 = 0.1;
/// `GROUP_DM_MEMBER_SCORE_CAP`.
const GROUP_DM_MEMBER_SCORE_CAP: u8 = 5;
/// `CHANNEL_CONTEXT_WEIGHT`.
const CHANNEL_CONTEXT_WEIGHT: f64 = 0.5;
/// `CHANNEL_CONTEXT_SCORE_CAP`.
const CHANNEL_CONTEXT_SCORE_CAP: f64 = 6.0;
/// `VOICE_IN_TEXT_SEARCH_PENALTY`.
const VOICE_IN_TEXT_SEARCH_PENALTY: f64 = 1.0;
/// `VOICE_IN_TEXT_SEARCH_FLOOR`.
const VOICE_IN_TEXT_SEARCH_FLOOR: f64 = 0.5;
/// `SNOWFLAKE_SCORE`.
const SNOWFLAKE_SCORE: f64 = 10.0;
/// The size avatars are asked for at (1.5 rem).
const AVATAR_SIZE: u16 = 24;

/// The quick switcher.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Switcher {
    pub open: bool,
    /// What is typed, prefix included.
    pub query: String,
    /// The highlighted row: an index into the rows of the model's sections, in order
    /// (section headers are not rows). Clamped to the rows there are.
    pub selected: usize,
    /// The channels visited, newest first (persisted in `[navigation]`).
    pub recent_visits: Vec<ChannelVisit>,
    /// The channel a selection made here is on its way to: the guild switch before it
    /// (which opens the guild's last channel) is not a visit.
    heading_to: Option<Snowflake>,
    /// The account a "Switch to" row chose, until the store hands the request on
    /// ([`Switcher::take_request`]).
    bring_to_front: Option<AccountKey>,
}

impl Switcher {
    /// Sees every event of a logged-in store; `rows` are the model's rows as they were before
    /// the event, for the keys and a selection ([`rows_for`]). Returns the events a
    /// selection leads to.
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        rows: Option<&[SwitcherRowKind]>,
    ) -> Vec<CoreEvent> {
        let CoreEvent::User(UserAction::Switcher(action)) = event else {
            return Vec::new();
        };
        let rows = rows.unwrap_or_default();
        match action {
            SwitcherAction::Open => self.open(),
            SwitcherAction::Close => self.close(),
            SwitcherAction::Toggle => {
                if self.open {
                    self.close();
                } else {
                    self.open();
                }
            }
            SwitcherAction::Edit(query) => {
                if self.open {
                    query.clone_into(&mut self.query);
                    self.selected = 0;
                }
            }
            SwitcherAction::Up | SwitcherAction::Down => {
                let count = rows.len();
                if self.open && count > 0 {
                    let current = self.selected.min(count - 1);
                    self.selected = if *action == SwitcherAction::Down {
                        (current + 1) % count
                    } else {
                        (current + count - 1) % count
                    };
                }
            }
            SwitcherAction::Select(index) => {
                if !self.open {
                    return Vec::new();
                }
                let index = index.unwrap_or(self.selected);
                if let Some(row) = rows.get(index) {
                    let row = row.clone();
                    self.close();
                    if let SwitcherRowKind::Account { key } = row {
                        self.bring_to_front = Some(key);
                        return Vec::new();
                    }
                    return self.go_to(&row);
                }
            }
        }
        Vec::new()
    }

    /// What a "Switch to" row chose, once: the request to bring that account to the front,
    /// which the store returns next to its effects (multi-instance plan, Task 17).
    pub(crate) fn take_request(&mut self) -> Option<MachineRequest> {
        self.bring_to_front.take().map(MachineRequest::BringToFront)
    }

    /// Closes the switcher when the account logs out; the visits are the machine's and stay.
    pub(crate) fn clear_account(&mut self) {
        *self = Self {
            recent_visits: std::mem::take(&mut self.recent_visits),
            ..Self::default()
        };
    }

    /// Takes the stored visits, at startup.
    pub(crate) fn load_visits(&mut self, navigation: &NavigationStored) {
        self.recent_visits.clone_from(&navigation.recent_visits);
    }

    /// Records a visit when the selected channel changed (`SelectedChannel.selectChannel`,
    /// which follows every route change), and the `[navigation]` write that keeps it.
    /// `before` is the channel selected before the event, `now_ms` the time in Unix
    /// milliseconds.
    pub(crate) fn follow_selection(
        &mut self,
        before: Option<Snowflake>,
        ui: &UiState,
        channels: &Channels,
        now_ms: u64,
        settings: Option<&mut AccountLocal>,
    ) -> Option<PersistOp> {
        let channel_id = ui.selected_channel?;
        // Arrived, even when the target was the channel already open (no visit then).
        if self.heading_to == Some(channel_id) {
            self.heading_to = None;
        }
        if before == Some(channel_id) || self.heading_to.is_some() {
            return None;
        }
        let guild_id = channels
            .by_id
            .get(&channel_id)
            .map_or(ui.selected_guild, |channel| channel.guild_id);
        self.recent_visits
            .retain(|visit| !(visit.channel_id == channel_id && visit.guild_id == guild_id));
        self.recent_visits.insert(
            0,
            ChannelVisit {
                channel_id,
                guild_id,
                ts: now_ms,
            },
        );
        self.recent_visits.truncate(MAX_RECENTLY_VISITED_CHANNELS);
        let settings = settings?;
        let navigation = NavigationStored {
            recent_visits: self.recent_visits.clone(),
            ..(*settings.navigation).clone()
        };
        settings.set_navigation(navigation)
    }

    fn open(&mut self) {
        // `show()` while open changes nothing.
        if !self.open {
            self.open = true;
            self.query.clear();
            self.selected = 0;
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected = 0;
    }

    /// What selecting `row` does (`QuickSwitcherCommands.switchTo`).
    fn go_to(&mut self, row: &SwitcherRowKind) -> Vec<CoreEvent> {
        let select = |guild: Option<Snowflake>, channel: Snowflake| {
            vec![
                CoreEvent::User(UserAction::SelectGuild(guild)),
                CoreEvent::User(UserAction::SelectChannel(channel)),
            ]
        };
        let (guild, channel) = match *row {
            SwitcherRowKind::User {
                user_id,
                dm_channel_id: None,
            } => {
                // `ensureDMChannel`: opened (created if need be) without a confirm.
                return vec![CoreEvent::User(UserAction::MessageUser {
                    user_id,
                    confirmed: true,
                })];
            }
            SwitcherRowKind::User {
                dm_channel_id: Some(channel_id),
                ..
            }
            | SwitcherRowKind::GroupDm { channel_id } => (None, channel_id),
            SwitcherRowKind::TextChannel {
                channel_id,
                guild_id,
            } => (guild_id, channel_id),
            SwitcherRowKind::VoiceChannel {
                channel_id,
                guild_id,
            } => (Some(guild_id), channel_id),
            SwitcherRowKind::Guild { guild_id } => {
                return vec![CoreEvent::User(UserAction::SelectGuild(Some(guild_id)))];
            }
            // Another account: the client brings it to the front ([`Switcher::reduce`]).
            SwitcherRowKind::Account { .. } => return Vec::new(),
            SwitcherRowKind::Link {
                guild_id,
                channel_id,
                message_id,
            } => {
                let Some(channel_id) = channel_id else {
                    return vec![CoreEvent::User(UserAction::SelectGuild(guild_id))];
                };
                self.heading_to = Some(channel_id);
                let mut events = select(guild_id, channel_id);
                if let Some(message_id) = message_id {
                    events.push(CoreEvent::User(UserAction::JumpToMessage {
                        channel_id,
                        message_id,
                    }));
                }
                return events;
            }
        };
        self.heading_to = Some(channel);
        select(guild, channel)
    }
}

/// What the quick switcher shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitcherModel {
    /// "Search for channels, people, or communities".
    pub placeholder: String,
    /// In a prefix mode, the header above its results ("Searching text channels", …); the
    /// results are then one section without a header of its own.
    pub mode_header: Option<String>,
    /// The rows in order, by section. Nothing while the switcher is closed.
    pub sections: Vec<SwitcherSection>,
    /// The highlighted row, an index into the rows of all sections in order; `None` when
    /// there is none.
    pub selected: Option<usize>,
    /// The empty state ("No matches found", the hint), when something is typed and nothing
    /// matches.
    pub empty: Option<(String, String)>,
}

/// One block of rows, under its header ("Previous channels", "Mentions", "Unread
/// channels"); results of a query have none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitcherSection {
    pub header: Option<String>,
    pub rows: Vec<SwitcherRow>,
}

/// One result (`QuickSwitcherModal.ResultRow`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitcherRow {
    pub kind: SwitcherRowKind,
    pub title: String,
    /// A user's tag, a group's members, a channel's category, a link's text.
    pub subtitle: Option<String>,
    pub icon: SwitcherIcon,
    /// A channel's guild, at the right.
    pub meta: Option<String>,
    /// The row's channel (the DM of a user) is unread.
    pub unread: bool,
    /// Its unread mentions.
    pub mentions: u32,
}

/// What a row opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitcherRowKind {
    /// A user: their DM, opened (created if need be) when there is none yet.
    User {
        user_id: Snowflake,
        dm_channel_id: Option<Snowflake>,
    },
    GroupDm {
        channel_id: Snowflake,
    },
    /// A text-like channel of a guild (text, announcement, forum, media).
    TextChannel {
        channel_id: Snowflake,
        guild_id: Option<Snowflake>,
    },
    VoiceChannel {
        channel_id: Snowflake,
        guild_id: Snowflake,
    },
    /// A guild: it opens on its last channel.
    Guild {
        guild_id: Snowflake,
    },
    /// "Go to message": a link to a channel (and a message) of this instance; no guild is
    /// the DM list.
    Link {
        guild_id: Option<Snowflake>,
        channel_id: Option<Snowflake>,
        message_id: Option<Snowflake>,
    },
    /// "Switch to {label}": another account of the client, brought to the front
    /// (multi-instance spec §6.2). Its icon is [`SwitcherIcon::Link`].
    Account {
        key: AccountKey,
    },
}

/// A row's icon (`renderIcon`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitcherIcon {
    /// A user's avatar.
    User(Avatar),
    /// A group DM's avatar.
    Group(DmAvatar),
    /// A channel's icon.
    Channel(ChannelIcon),
    /// A guild's icon; without one, its name's initials.
    Guild {
        guild_id: Snowflake,
        name: String,
        icon: Option<MediaImage>,
    },
    Link,
}

/// The quick switcher as the store stands.
#[must_use]
pub fn switcher(app: &App) -> SwitcherModel {
    let state = &app.switcher;
    let mut model = SwitcherModel {
        placeholder: t(PLACEHOLDER).to_owned(),
        ..SwitcherModel::default()
    };
    if !state.open {
        return model;
    }
    let ctx = Ctx::new(app);
    let (mode_header, mut sections) = compute(&ctx, &state.query);
    if mode_header.is_none() {
        let accounts = account_entries(app, &state.query);
        if !accounts.is_empty() {
            sections.push((None, accounts));
        }
    }
    model.mode_header = mode_header;
    model.sections = sections
        .into_iter()
        .filter(|(header, entries)| !entries.is_empty() || header.is_none())
        .map(|(header, entries)| SwitcherSection {
            header,
            rows: entries.into_iter().map(|entry| ctx.row(entry)).collect(),
        })
        .filter(|section| !section.rows.is_empty())
        .collect();
    let count: usize = model
        .sections
        .iter()
        .map(|section| section.rows.len())
        .sum();
    model.selected = (count > 0).then(|| state.selected.min(count - 1));
    if count == 0 && !state.query.trim().is_empty() {
        model.empty = Some((t(NO_MATCHES).to_owned(), t(NO_MATCHES_HINT).to_owned()));
    }
    model
}

/// The model's rows, when `event` is a key or a selection of the open switcher: what
/// [`Switcher::reduce`] moves over and opens. Read before the event changes the store.
pub(crate) fn rows_for(app: &App, event: &CoreEvent) -> Option<Vec<SwitcherRowKind>> {
    let CoreEvent::User(UserAction::Switcher(
        SwitcherAction::Up | SwitcherAction::Down | SwitcherAction::Select(_),
    )) = event
    else {
        return None;
    };
    if !app.switcher.open {
        return None;
    }
    Some(
        switcher(app)
            .sections
            .into_iter()
            .flat_map(|section| section.rows.into_iter().map(|row| row.kind))
            .collect(),
    )
}

/// `scoreSearchTerm(value, createSearchTerm(query))`, ignoring case: 10 when `value` is the
/// query, 7 when it starts with it, 5 when it contains it, 3 when it contains every word of
/// it (separated by spaces or commas), 1 when it contains its characters in order, else 0.
#[must_use]
pub fn score_search_term(value: &str, query: &str) -> u8 {
    score_term(value, &Term::new(query.to_lowercase()), true)
}

// ---------------------------------------------------------------------------------------
// Matching (`SearchTextMatching.ts`)

/// A `SearchTerm`: the lowered text, and for the term spanning a query with spaces the
/// variant whose first space is a dash (`replace(' ', '( |-)')`).
#[derive(Clone, Debug)]
struct Term {
    lowered: String,
    dashed: Option<String>,
    spans_whole_query: bool,
}

impl Term {
    fn new(lowered: String) -> Self {
        Self {
            lowered,
            dashed: None,
            spans_whole_query: false,
        }
    }

    fn whole(lowered: String) -> Self {
        Self {
            dashed: Some(lowered.replacen(' ', "-", 1)),
            lowered,
            spans_whole_query: true,
        }
    }

    fn is_prefix_of(&self, value: &str) -> bool {
        value.starts_with(&self.lowered)
            || self
                .dashed
                .as_ref()
                .is_some_and(|dashed| value.starts_with(dashed.as_str()))
    }

    fn is_in(&self, value: &str) -> bool {
        value.contains(&self.lowered)
            || self
                .dashed
                .as_ref()
                .is_some_and(|dashed| value.contains(dashed.as_str()))
    }
}

/// `scoreSearchTerm`.
fn score_term(value: &str, term: &Term, fuzzy: bool) -> u8 {
    let value = value.to_lowercase();
    if term.is_prefix_of(&value) {
        return if value == term.lowered { 10 } else { 7 };
    }
    if term.is_in(&value) {
        return 5;
    }
    if term
        .lowered
        .split([',', ' '])
        .all(|word| value.contains(word))
    {
        return 3;
    }
    if fuzzy && fuzzy_search(&term.lowered, &value) {
        return 1;
    }
    0
}

/// `fuzzySearch`: the needle's characters appear in order in the haystack; one as long as
/// the haystack must be it.
fn fuzzy_search(needle: &str, haystack: &str) -> bool {
    let needle: Vec<char> = needle.chars().collect();
    let haystack: Vec<char> = haystack.chars().collect();
    match needle.len().cmp(&haystack.len()) {
        Ordering::Greater => false,
        Ordering::Equal => needle == haystack,
        Ordering::Less => {
            let mut from = 0;
            for wanted in needle {
                match haystack[from..].iter().position(|c| *c == wanted) {
                    Some(at) => from += at + 1,
                    None => return false,
                }
            }
            true
        }
    }
}

/// `consumeBestSearchTerm`: the best score of `value` among `terms`; the term that gave it
/// is used up (all of them, when it spans the whole query).
fn consume_best(value: &str, terms: &mut Vec<Term>, fuzzy: bool) -> u8 {
    let mut best = 0;
    let mut best_index = None;
    for (index, term) in terms.iter().enumerate() {
        let score = score_term(value, term, fuzzy);
        if score > best {
            best = score;
            best_index = Some(index);
        }
    }
    let Some(index) = best_index else {
        return 0;
    };
    if terms[index].spans_whole_query {
        terms.clear();
    } else {
        terms.remove(index);
    }
    best
}

/// `buildChannelSearchTerms`: a term per word, and first, when there are several, one for
/// the whole query.
fn channel_terms(query: &str) -> Vec<Term> {
    let mut terms: Vec<Term> = query
        .split(' ')
        .filter(|token| !token.is_empty())
        .map(|token| Term::new(token.to_lowercase()))
        .collect();
    if query.contains(' ') {
        terms.insert(0, Term::whole(query.to_lowercase()));
    }
    terms
}

/// Latin letters with diacritics and the letter they fold to (what NFD then dropping the
/// combining marks gives; `ø`, `đ`, `ħ`, `ł` and `ŧ` fold as their confusables do).
const DIACRITICS: [(&str, char); 19] = [
    ("àáâãäåāăą", 'a'),
    ("çćĉċč", 'c'),
    ("ďđ", 'd'),
    ("èéêëēĕėęě", 'e'),
    ("ĝğġģ", 'g'),
    ("ĥħ", 'h'),
    ("ìíîïĩīĭįı", 'i'),
    ("ĵ", 'j'),
    ("ķ", 'k'),
    ("ĺļľŀł", 'l'),
    ("ñńņňŉ", 'n'),
    ("òóôõöøōŏő", 'o'),
    ("ŕŗř", 'r'),
    ("śŝşšș", 's'),
    ("ţťŧț", 't'),
    ("ùúûüũūŭůűų", 'u'),
    ("ŵ", 'w'),
    ("ýÿŷ", 'y'),
    ("źżž", 'z'),
];

/// Look-alikes of Latin letters (a part of the Unicode confusables the original loads).
const CONFUSABLES: [(&str, char); 18] = [
    ("аαɑ", 'a'),
    ("ьƅ", 'b'),
    ("сϲ", 'c'),
    ("ԁ", 'd'),
    ("еϵ", 'e'),
    ("ɡ", 'g'),
    ("һ", 'h'),
    ("іιɩ", 'i'),
    ("ј", 'j'),
    ("κ", 'k'),
    ("1|ӏ", 'l'),
    ("оο0σ", 'o'),
    ("рρ", 'p'),
    ("ѕ", 's'),
    ("υ", 'u'),
    ("νѵ", 'v'),
    ("хχ", 'x'),
    ("уγ", 'y'),
];

/// One character of a folded text: lowered, its diacritics dropped, a look-alike replaced
/// when `confusables`; `None` for a combining mark.
fn fold_char(c: char, confusables: bool) -> Option<char> {
    if ('\u{300}'..='\u{36f}').contains(&c) {
        return None;
    }
    // Full-width ASCII.
    let c = match u32::from(c) {
        code @ 0xff01..=0xff5e if confusables => char::from_u32(code - 0xfee0).unwrap_or(c),
        _ => c,
    };
    if let Some((_, base)) = DIACRITICS.iter().find(|(from, _)| from.contains(c)) {
        return Some(*base);
    }
    if confusables && let Some((_, base)) = CONFUSABLES.iter().find(|(from, _)| from.contains(c)) {
        return Some(*base);
    }
    Some(c)
}

/// `stripCombiningMarks` of a lowered text.
pub(crate) fn strip_marks(text: &str) -> String {
    text.chars().filter_map(|c| fold_char(c, false)).collect()
}

/// `toConfusableSkeleton` of a text, lowered and without its diacritics (the group DM
/// search's `foldText`).
fn skeleton(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter_map(|c| fold_char(c, true))
        .collect()
}

// ---------------------------------------------------------------------------------------
// Searching (`ForwardDestinationSearch.ts`)

/// What a result is, for the dedup and the user tie-break.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    User,
    GroupDm,
    Channel,
    Guild,
}

/// A scored match (`ForwardSearchResult`).
#[derive(Clone, Debug)]
struct Ranked {
    kind: Kind,
    id: Snowflake,
    matched: String,
    score: f64,
}

/// `compareSearchResults`: the higher score first; among users with the same score, by the
/// matched text.
fn compare_ranked(left: &Ranked, right: &Ranked) -> Ordering {
    right.score.total_cmp(&left.score).then_with(|| {
        if left.kind == Kind::User && right.kind == Kind::User {
            left.matched
                .to_lowercase()
                .cmp(&right.matched.to_lowercase())
        } else {
            Ordering::Equal
        }
    })
}

fn sort_and_limit(mut results: Vec<Ranked>, limit: usize) -> Vec<Ranked> {
    results.sort_by(compare_ranked);
    results.truncate(limit);
    results
}

/// A user as the search sees it (`ForwardUserCandidate`).
struct UserSource {
    id: Snowflake,
    /// The tag (`username#0000`, or the username when the instance hides it).
    username: String,
    friend_alias: Option<String>,
    global_name: Option<String>,
    nicknames: Vec<String>,
}

/// A group DM as the search sees it.
struct GroupSource {
    id: Snowflake,
    name: String,
    member_fields: Vec<String>,
}

/// A channel as the search sees it (`ForwardChannelCandidate`).
struct ChannelSource<'a> {
    channel: &'a Channel,
    voice: bool,
    can_access: bool,
    guild_name: Option<String>,
    parent_name: Option<String>,
    has_frecency: bool,
}

/// `searchUsers`.
fn search_users(
    query: &str,
    users: &[&UserSource],
    weights: &HashMap<Snowflake, f64>,
    excluded: Option<Snowflake>,
    limit: usize,
) -> Vec<Ranked> {
    let lowered = query.to_lowercase();
    let query_skeleton = skeleton(&lowered);
    let score_field = |field: &str| -> f64 {
        let field = field.to_lowercase();
        if field.starts_with(&lowered) {
            return 10.0;
        }
        if field.contains(&lowered) {
            return 5.0;
        }
        let stripped = strip_marks(&field);
        if fuzzy_search(&lowered, &stripped) || fuzzy_search(&query_skeleton, &skeleton(&stripped))
        {
            return 1.0;
        }
        0.0
    };
    let mut matches = Vec::new();
    for user in users {
        if Some(user.id) == excluded {
            continue;
        }
        let booster = weights.get(&user.id).copied().unwrap_or(1.0);
        if user.id.to_string() == query {
            matches.push(Ranked {
                kind: Kind::User,
                id: user.id,
                matched: user.id.to_string(),
                score: 10.0 * booster,
            });
            continue;
        }
        let mut best: Option<Ranked> = None;
        let fields = std::iter::once(Some(&user.username))
            .chain([user.friend_alias.as_ref(), user.global_name.as_ref()])
            .chain(user.nicknames.iter().map(Some))
            .flatten();
        for field in fields {
            let score = score_field(field) * booster;
            if score == 0.0 || best.as_ref().is_some_and(|best| best.score >= score) {
                continue;
            }
            best = Some(Ranked {
                kind: Kind::User,
                id: user.id,
                matched: field.clone(),
                score,
            });
        }
        matches.extend(best);
    }
    let mut matches = sort_and_limit(matches, limit);
    for ranked in &mut matches {
        ranked.score *= SCORE_SCALE;
    }
    matches
}

/// `searchGroupDMs`.
fn search_groups(query: &str, groups: &[GroupSource], limit: usize) -> Vec<Ranked> {
    let term = Term::new(skeleton(query));
    let mut results = Vec::new();
    for group in groups {
        let mut score = score_term(&skeleton(&group.name), &term, true);
        for field in &group.member_fields {
            score =
                score.max(GROUP_DM_MEMBER_SCORE_CAP.min(score_term(&skeleton(field), &term, true)));
        }
        if score == 0 {
            continue;
        }
        results.push(Ranked {
            kind: Kind::GroupDm,
            id: group.id,
            matched: group.name.clone(),
            score: SCORE_SCALE * f64::from(score),
        });
    }
    sort_and_limit(results, limit)
}

/// `searchChannels`, with exact ids matched. `voice_only` is the `!` search; otherwise
/// voice channels are found too, one point lower.
fn search_channels(
    query: &str,
    channels: &[ChannelSource<'_>],
    voice_only: bool,
    limit: usize,
) -> Vec<Ranked> {
    let terms = channel_terms(query);
    let mut results = Vec::new();
    for source in channels {
        if (voice_only && !source.voice) || !source.can_access {
            continue;
        }
        let mut remaining = terms.clone();
        let by_id = source.channel.id.to_string() == query;
        let name = source.channel.name.as_deref().unwrap_or_default();
        let mut score = if by_id {
            SNOWFLAKE_SCORE
        } else {
            f64::from(consume_best(&name.to_lowercase(), &mut remaining, true))
        };
        if score == 0.0 {
            continue;
        }
        if !by_id && !remaining.is_empty() {
            for context in [&source.guild_name, &source.parent_name]
                .into_iter()
                .flatten()
                .filter(|context| !context.is_empty())
            {
                score += CHANNEL_CONTEXT_WEIGHT
                    * f64::from(consume_best(&context.to_lowercase(), &mut remaining, false));
            }
            score = score.min(CHANNEL_CONTEXT_SCORE_CAP);
        }
        if !by_id
            && (remaining.len() > 1 || remaining.first().is_some_and(|t| !t.spans_whole_query))
        {
            continue;
        }
        if !voice_only && source.voice {
            score = (score - VOICE_IN_TEXT_SEARCH_PENALTY).max(VOICE_IN_TEXT_SEARCH_FLOOR);
        }
        let cap = if score >= 7.0 { 10.0 } else { 7.0 };
        let bonus = if source.has_frecency {
            FRECENCY_BONUS
        } else {
            0.0
        };
        score = (score + bonus).min(cap);
        results.push(Ranked {
            kind: Kind::Channel,
            id: source.channel.id,
            matched: name.to_owned(),
            score: SCORE_SCALE * score,
        });
    }
    sort_and_limit(results, limit)
}

/// `searchGuilds`, with exact ids matched.
fn search_guilds(
    query: &str,
    guilds: &[(Snowflake, String)],
    excluded: Option<Snowflake>,
    limit: usize,
) -> Vec<Ranked> {
    let term = Term::new(query.to_lowercase());
    let mut results: Vec<Ranked> = guilds
        .iter()
        .filter(|(id, _)| Some(*id) != excluded)
        .filter_map(|(id, name)| {
            let score = if id.to_string() == query {
                SNOWFLAKE_SCORE
            } else {
                f64::from(score_term(name, &term, true))
            };
            (score > 0.0).then(|| Ranked {
                kind: Kind::Guild,
                id: *id,
                matched: name.clone(),
                score: SCORE_SCALE * score,
            })
        })
        .collect();
    results.sort_by(|left, right| right.score.total_cmp(&left.score));
    results.truncate(limit);
    results
}

// ---------------------------------------------------------------------------------------
// Results (`QuickSwitcherResultGenerators.ts`)

/// A result before its row is drawn: what it opens and its texts.
#[derive(Clone, Debug)]
struct Entry {
    kind: SwitcherRowKind,
    title: String,
    subtitle: Option<String>,
}

/// The prefix modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Users { all: bool },
    Text,
    Voice,
    Guilds,
}

/// `parsePrefix`: the mode and the text after the prefix, trimmed.
fn parse_prefix(query: &str) -> (Option<Mode>, &str) {
    if let Some(rest) = query.strip_prefix("@@") {
        return (Some(Mode::Users { all: true }), rest.trim());
    }
    let mode = match query.chars().next() {
        Some('@') => Some(Mode::Users { all: false }),
        Some('#') => Some(Mode::Text),
        Some('!') => Some(Mode::Voice),
        Some('*') => Some(Mode::Guilds),
        _ => None,
    };
    match mode {
        Some(mode) => (Some(mode), query[1..].trim()),
        None => (None, query.trim()),
    }
}

/// What the results are computed from.
struct Ctx<'a> {
    app: &'a App,
    me: Option<Snowflake>,
    /// The selected guild, when the client knows it.
    current_guild: Option<Snowflake>,
    current_channel: Option<Snowflake>,
    /// The channels visited (the frecency bonus).
    recent: HashSet<Snowflake>,
    /// Each guild's place on the guild rail.
    guild_rank: HashMap<Snowflake, usize>,
}

impl<'a> Ctx<'a> {
    fn new(app: &'a App) -> Self {
        let current_guild = app
            .ui
            .selected_guild
            .filter(|guild| app.guilds.by_id.contains_key(guild));
        Self {
            app,
            me: app.session.user().map(|user| user.id),
            current_guild,
            current_channel: app.ui.selected_channel,
            recent: app
                .switcher
                .recent_visits
                .iter()
                .map(|visit| visit.channel_id)
                .collect(),
            guild_rank: guild_order(app)
                .into_iter()
                .enumerate()
                .map(|(rank, id)| (id, rank))
                .collect(),
        }
    }

    fn channel(&self, id: Snowflake) -> Option<&'a Channel> {
        self.app.channels.by_id.get(&id)
    }

    fn guild_name(&self, id: Snowflake) -> Option<String> {
        self.app
            .guilds
            .by_id
            .get(&id)
            .map(|record| record.guild.name.clone())
    }

    fn is_blocked(&self, user: Snowflake) -> bool {
        crate::social::relationship(self.app, user)
            .is_some_and(|relationship| relationship.r#type == RelationshipType::Blocked)
    }

    fn is_friend(&self, user: Snowflake) -> bool {
        crate::social::relationship(self.app, user)
            .is_some_and(|relationship| relationship.r#type == RelationshipType::Friend)
    }

    /// `getNickname(user, null)`: the nickname given to them, else their display name.
    fn nickname(&self, user: &UserPartial) -> String {
        crate::social::relationship(self.app, user.id)
            .and_then(|relationship| relationship.nickname.clone())
            .filter(|nickname| !nickname.is_empty())
            .unwrap_or_else(|| display_name(user))
    }

    fn tag(&self, user: &UserPartial) -> String {
        user_tag(user, self.app.session.unique_usernames)
    }

    /// The one-to-one DM with `user`, if the client has it.
    fn dm_with(&self, user: Snowflake) -> Option<&'a Channel> {
        self.app.channels.by_id.values().find(|channel| {
            channel.r#type == ChannelType::Dm
                && channel.recipients.len() == 1
                && channel.recipients[0].id == user
        })
    }

    /// The candidate of a user (`buildUserCandidate`, the DM's name when there is a DM).
    fn user_entry(&self, user_id: Snowflake) -> Option<Entry> {
        let user = self.app.users.get(user_id)?;
        let dm = self.dm_with(user_id);
        Some(Entry {
            kind: SwitcherRowKind::User {
                user_id,
                dm_channel_id: dm.map(|dm| dm.id),
            },
            title: dm.map_or_else(|| self.nickname(user), |dm| dm_name(self.app, dm)),
            subtitle: Some(self.tag(user)),
        })
    }

    /// The candidate of a group DM.
    fn group_entry(&self, channel: &Channel) -> Entry {
        let names: Vec<String> = channel
            .recipients
            .iter()
            .map(|recipient| {
                let user = self.app.users.get(recipient.id).unwrap_or(recipient);
                self.nickname(user)
            })
            .collect();
        Entry {
            kind: SwitcherRowKind::GroupDm {
                channel_id: channel.id,
            },
            title: dm_name(self.app, channel),
            subtitle: Some(if names.is_empty() {
                t(msg!("Group message")).to_owned()
            } else {
                names.join(", ")
            }),
        }
    }

    /// `buildChannelCandidate`: a DM as its user, a group, a guild's text or voice channel;
    /// `None` for the rest (categories, links, threads).
    fn channel_entry(&self, channel: &Channel) -> Option<Entry> {
        match channel.r#type {
            ChannelType::Dm | ChannelType::DmPersonalNotes => {
                let recipient = channel
                    .recipients
                    .iter()
                    .find(|recipient| Some(recipient.id) != self.me)
                    .or_else(|| channel.recipients.first())?;
                let user = self.app.users.get(recipient.id).unwrap_or(recipient);
                Some(Entry {
                    kind: SwitcherRowKind::User {
                        user_id: user.id,
                        dm_channel_id: Some(channel.id),
                    },
                    title: dm_name(self.app, channel),
                    subtitle: Some(self.tag(user)),
                })
            }
            ChannelType::GroupDm => Some(self.group_entry(channel)),
            ChannelType::GuildText
            | ChannelType::GuildAnnouncement
            | ChannelType::GuildForum
            | ChannelType::GuildMedia => {
                let guild_id = channel.guild_id?;
                Some(Entry {
                    kind: SwitcherRowKind::TextChannel {
                        channel_id: channel.id,
                        guild_id: Some(guild_id),
                    },
                    title: channel
                        .name
                        .clone()
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| t(msg!("Unknown channel")).to_owned()),
                    subtitle: None,
                })
            }
            ChannelType::GuildVoice => {
                let guild_id = channel.guild_id?;
                Some(Entry {
                    kind: SwitcherRowKind::VoiceChannel {
                        channel_id: channel.id,
                        guild_id,
                    },
                    title: channel
                        .name
                        .clone()
                        .unwrap_or_else(|| t(msg!("Voice channel")).to_owned()),
                    subtitle: None,
                })
            }
            _ => None,
        }
    }

    /// `isChannelVisible`.
    fn visible(&self, channel: &Channel) -> bool {
        channel.guild_id.is_none() || can_view(self.app, channel)
    }

    /// `collectChannelResults`: the visible channels among `ids` that have a candidate and
    /// are not in `seen`, which they join.
    fn collect(&self, ids: &[Snowflake], seen: &mut HashSet<Snowflake>) -> Vec<Entry> {
        let mut entries = Vec::new();
        for id in ids {
            if seen.contains(id) {
                continue;
            }
            let Some(channel) = self.channel(*id).filter(|channel| self.visible(channel)) else {
                continue;
            };
            let Some(entry) = self.channel_entry(channel) else {
                continue;
            };
            seen.insert(*id);
            entries.push(entry);
        }
        entries
    }

    /// Every user but the blocked ones (`buildForwardUserCandidates`).
    fn user_sources(&self) -> Vec<UserSource> {
        let mut nicknames: HashMap<Snowflake, Vec<String>> = HashMap::new();
        for record in self.app.guilds.by_id.values() {
            for member in record.members.values() {
                if let Some(nick) = member.nick.as_ref().filter(|nick| !nick.is_empty()) {
                    nicknames
                        .entry(member.user.id())
                        .or_default()
                        .push(nick.clone());
                }
            }
        }
        let mut users: Vec<UserSource> = self
            .app
            .users
            .by_id
            .values()
            .filter(|user| !self.is_blocked(user.id))
            .map(|user| UserSource {
                id: user.id,
                username: self.tag(user),
                friend_alias: crate::social::relationship(self.app, user.id)
                    .filter(|relationship| relationship.r#type == RelationshipType::Friend)
                    .and_then(|relationship| relationship.nickname.clone()),
                global_name: user.global_name.clone(),
                nicknames: nicknames.remove(&user.id).unwrap_or_default(),
            })
            .collect();
        // A stable order whatever the map's.
        users.sort_by_key(|user| user.id);
        users
    }

    /// The users' weights: friends and users with a DM a little ahead.
    fn user_weights(&self) -> HashMap<Snowflake, f64> {
        let mut weights = HashMap::new();
        for (id, relationship) in &self.app.social.relationships {
            if relationship.r#type == RelationshipType::Friend {
                *weights.entry(*id).or_insert(1.0) += FRIEND_BOOST;
            }
        }
        for channel in self.app.channels.by_id.values() {
            if channel.r#type == ChannelType::Dm
                && let Some(recipient) = channel.recipients.first()
            {
                *weights.entry(recipient.id).or_insert(1.0) += OPEN_DM_BOOST;
            }
        }
        weights
    }

    fn group_sources(&self) -> Vec<GroupSource> {
        let mut groups: Vec<GroupSource> = self
            .app
            .channels
            .by_id
            .values()
            .filter(|channel| channel.r#type == ChannelType::GroupDm)
            .map(|channel| GroupSource {
                id: channel.id,
                name: dm_name(self.app, channel),
                member_fields: channel
                    .recipients
                    .iter()
                    .flat_map(|recipient| {
                        let user = self.app.users.get(recipient.id).unwrap_or(recipient);
                        let nickname = crate::social::relationship(self.app, user.id)
                            .and_then(|relationship| relationship.nickname.clone());
                        [
                            Some(user.username.clone()),
                            user.global_name.clone(),
                            nickname,
                        ]
                    })
                    .flatten()
                    .collect(),
            })
            .collect();
        groups.sort_by_key(|group| group.id);
        groups
    }

    /// The guilds' text-like and voice channels (`buildForwardChannelCandidates`).
    fn channel_sources(&self) -> Vec<ChannelSource<'a>> {
        let mut sources: Vec<ChannelSource<'a>> = self
            .app
            .channels
            .by_id
            .values()
            .filter(|channel| channel.guild_id.is_some())
            .filter_map(|channel| {
                let voice = match channel.r#type {
                    ChannelType::GuildText
                    | ChannelType::GuildAnnouncement
                    | ChannelType::GuildForum
                    | ChannelType::GuildMedia => false,
                    ChannelType::GuildVoice => true,
                    _ => return None,
                };
                let can_access =
                    can_view(self.app, channel) && (!voice || self.can_connect(channel));
                Some(ChannelSource {
                    channel,
                    voice,
                    can_access,
                    guild_name: channel.guild_id.and_then(|guild| self.guild_name(guild)),
                    parent_name: channel
                        .parent_id
                        .and_then(|parent| self.channel(parent))
                        .and_then(|parent| parent.name.clone()),
                    has_frecency: self.recent.contains(&channel.id),
                })
            })
            .collect();
        sources.sort_by(|left, right| self.compare_channels(left.channel, right.channel));
        sources
    }

    fn can_connect(&self, channel: &Channel) -> bool {
        self.me.is_some_and(|me| {
            self.app
                .guilds
                .permissions_in(me, channel)
                .contains(Permissions::CONNECT)
        })
    }

    /// Guild order, then `compareChannels` (position, then id).
    fn compare_channels(&self, left: &Channel, right: &Channel) -> Ordering {
        let rank = |channel: &Channel| {
            channel
                .guild_id
                .and_then(|guild| self.guild_rank.get(&guild).copied())
                .unwrap_or(0)
        };
        rank(left)
            .cmp(&rank(right))
            .then_with(|| left.position.unwrap_or(0).cmp(&right.position.unwrap_or(0)))
            .then_with(|| left.id.cmp(&right.id))
    }

    fn guild_sources(&self) -> Vec<(Snowflake, String)> {
        guild_order(self.app)
            .into_iter()
            .filter_map(|id| {
                let record = self.app.guilds.by_id.get(&id)?;
                (!record.guild.name.is_empty()).then(|| (id, record.guild.name.clone()))
            })
            .collect()
    }

    /// A guild's row.
    fn guild_entry(&self, guild_id: Snowflake, name: &str) -> Entry {
        Entry {
            kind: SwitcherRowKind::Guild { guild_id },
            title: name.to_owned(),
            subtitle: None,
        }
    }

    /// The entry of a ranked match (`resolveSearchCandidate`, `rankedToResult`): a user is
    /// titled with the name that matched, unless that is their username, tag or id.
    fn ranked_entry(&self, ranked: &Ranked) -> Option<Entry> {
        match ranked.kind {
            Kind::User => {
                let mut entry = self.user_entry(ranked.id)?;
                let user = self.app.users.get(ranked.id)?;
                let matched = &ranked.matched;
                if !matched.is_empty()
                    && *matched != user.username
                    && *matched != user.id.to_string()
                    && *matched != self.tag(user)
                {
                    entry.title.clone_from(matched);
                }
                Some(entry)
            }
            Kind::GroupDm => self
                .channel(ranked.id)
                .map(|channel| self.group_entry(channel)),
            Kind::Channel => self
                .channel(ranked.id)
                .and_then(|channel| self.channel_entry(channel)),
            Kind::Guild => Some(self.guild_entry(ranked.id, &ranked.matched)),
        }
    }

    /// The row of an entry: its icon, the guild of a channel, its category as subtitle, the
    /// unread state and mentions of its channel.
    fn row(&self, entry: Entry) -> SwitcherRow {
        let app = self.app;
        let channel_id = match entry.kind {
            SwitcherRowKind::User { dm_channel_id, .. } => dm_channel_id,
            SwitcherRowKind::GroupDm { channel_id }
            | SwitcherRowKind::TextChannel { channel_id, .. }
            | SwitcherRowKind::VoiceChannel { channel_id, .. } => Some(channel_id),
            SwitcherRowKind::Guild { .. }
            | SwitcherRowKind::Link { .. }
            | SwitcherRowKind::Account { .. } => None,
        };
        let mut subtitle = entry.subtitle;
        let mut meta = None;
        let icon = match entry.kind {
            SwitcherRowKind::User { user_id, .. } => {
                SwitcherIcon::User(match (&app.session.endpoints, app.users.get(user_id)) {
                    (Some(endpoints), Some(user)) => user_avatar(endpoints, user, AVATAR_SIZE),
                    _ => Avatar::Default(default_avatar_index(user_id)),
                })
            }
            SwitcherRowKind::GroupDm { channel_id } => SwitcherIcon::Group(
                dm_row(app, channel_id).map_or(DmAvatar::Cluster(Vec::new()), |row| row.avatar),
            ),
            SwitcherRowKind::TextChannel { channel_id, .. }
            | SwitcherRowKind::VoiceChannel { channel_id, .. } => {
                let channel = self.channel(channel_id);
                // `getQuickSwitcherResultAccessibilityMetadata`: a channel's subtext is its
                // category, its meta its guild.
                subtitle = channel
                    .and_then(|channel| channel.parent_id)
                    .and_then(|parent| self.channel(parent))
                    .filter(|parent| parent.r#type == ChannelType::GuildCategory)
                    .and_then(|parent| parent.name.clone())
                    .filter(|name| !name.is_empty());
                meta = channel
                    .and_then(|channel| channel.guild_id)
                    .and_then(|guild| self.guild_name(guild));
                SwitcherIcon::Channel(
                    channel.map_or(ChannelIcon::Text, |channel| row_icon(app, channel)),
                )
            }
            SwitcherRowKind::Guild { guild_id } => {
                let icon = app.guilds.by_id.get(&guild_id).and_then(|record| {
                    let endpoints = app.session.endpoints.as_ref()?;
                    guild_icon(endpoints, guild_id, record.guild.icon.as_deref())
                });
                SwitcherIcon::Guild {
                    guild_id,
                    name: entry.title.clone(),
                    icon,
                }
            }
            SwitcherRowKind::Link { .. } | SwitcherRowKind::Account { .. } => SwitcherIcon::Link,
        };
        SwitcherRow {
            kind: entry.kind,
            title: entry.title,
            subtitle,
            icon,
            meta,
            unread: channel_id.is_some_and(|id| crate::read_state::unread(app, id)),
            mentions: channel_id.map_or(0, |id| crate::read_state::mention_count(app, id)),
        }
    }
}

fn display_name(user: &UserPartial) -> String {
    user.global_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&user.username)
        .to_owned()
}

type Sections = Vec<(Option<String>, Vec<Entry>)>;

/// `computeResultsForQuery`: the mode header and the sections.
fn compute(ctx: &Ctx<'_>, query: &str) -> (Option<String>, Sections) {
    let (mode, search) = parse_prefix(query);
    if let Some(mode) = mode {
        let (header, entries) = mode_results(ctx, mode, search);
        return (Some(header), vec![(None, entries)]);
    }
    if search.is_empty() {
        return (None, default_results(ctx));
    }
    let mut entries: Vec<Entry> = link_entry(ctx, query).into_iter().collect();
    entries.extend(general_results(ctx, search));
    (None, vec![(None, entries)])
}

/// The "Switch to" rows (multi-instance spec §6.2): with several accounts, every account but
/// the front one (and the store's own), in rail order; with a query, those whose label or
/// tooltip matches it. The caller leaves them out in a prefix mode.
fn account_entries(app: &App, query: &str) -> Vec<Entry> {
    let machine = &app.machine;
    if machine.accounts.len() < 2 {
        return Vec::new();
    }
    let search = query.trim();
    machine
        .accounts
        .iter()
        .filter(|brief| Some(brief.key) != machine.front && brief.key != app.key())
        .filter(|brief| {
            search.is_empty()
                || score_search_term(&brief.label, search) > 0
                || brief
                    .tooltip
                    .as_deref()
                    .is_some_and(|tooltip| score_search_term(tooltip, search) > 0)
        })
        .map(|brief| Entry {
            kind: SwitcherRowKind::Account { key: brief.key },
            title: tf!("Switch to {accountName}", accountName = brief.label),
            subtitle: brief.tooltip.clone(),
        })
        .collect()
}

/// `generateDefaultResults`.
fn default_results(ctx: &Ctx<'_>) -> Sections {
    let app = ctx.app;
    let mut history: Vec<Snowflake> = Vec::new();
    for visit in &app.switcher.recent_visits {
        if Some(visit.channel_id) != ctx.current_channel && !history.contains(&visit.channel_id) {
            history.push(visit.channel_id);
        }
    }
    history.truncate(HISTORY_LIMIT - 1);
    let previous = ctx.collect(&history, &mut HashSet::new());
    let mut seen: HashSet<Snowflake> = previous
        .iter()
        .take(HISTORY_HIDDEN_FROM_SECTIONS)
        .filter_map(|entry| row_channel(&entry.kind))
        .collect();
    seen.extend(ctx.current_channel);

    let mut sections = Vec::new();
    // `ReadStates.mentionChannelIds`, newest first.
    let mut mentioned: Vec<&Channel> = app
        .channels
        .by_id
        .values()
        .filter(|channel| crate::read_state::mention_count(app, channel.id) > 0)
        .collect();
    mentioned.sort_by_key(|channel| {
        std::cmp::Reverse((channel.last_message_id.unwrap_or(channel.id), channel.id))
    });
    let mentioned: Vec<Snowflake> = mentioned.into_iter().map(|channel| channel.id).collect();
    let mentions = ctx.collect(&mentioned, &mut seen);
    if !mentions.is_empty() {
        sections.push((Some(t(MENTIONS).to_owned()), mentions));
    }
    if let Some(guild_id) = ctx.current_guild {
        let mut unread: Vec<&Channel> = app
            .guilds
            .by_id
            .get(&guild_id)
            .into_iter()
            .flat_map(|record| record.channels.iter())
            .filter_map(|id| ctx.channel(*id))
            .filter(|channel| unread_in_current_guild(ctx, guild_id, channel))
            .collect();
        unread.sort_by(|left, right| ctx.compare_channels(left, right));
        let unread: Vec<Snowflake> = unread.into_iter().map(|channel| channel.id).collect();
        let unread = ctx.collect(&unread, &mut seen);
        if !unread.is_empty() {
            sections.push((Some(t(UNREAD_CHANNELS).to_owned()), unread));
        }
    }
    let cap = if sections.is_empty() {
        PREVIOUS_ALONE
    } else {
        PREVIOUS_WITH_SECTIONS
    };
    let shown: Vec<Entry> = previous.into_iter().take(cap).collect();
    if !shown.is_empty() {
        sections.insert(0, (Some(t(PREVIOUS_CHANNELS).to_owned()), shown));
    }
    sections
}

/// `isUnreadInCurrentCommunity`: a visible text or announcement channel, not muted, unread,
/// whose unread badges show every message. Without the original's unread-badge
/// customisation (an advanced setting, off by default) that level is the guild's
/// (`getGuildMessageNotifications`, INHERIT and NULL resolved to the guild's default): all
/// messages unless the guild notifies only mentions or nothing.
fn unread_in_current_guild(ctx: &Ctx<'_>, guild_id: Snowflake, channel: &Channel) -> bool {
    let app = ctx.app;
    if !matches!(
        channel.r#type,
        ChannelType::GuildText | ChannelType::GuildAnnouncement
    ) || !can_view(app, channel)
    {
        return false;
    }
    if crate::notif_settings::is_muted(app, channel.id)
        || crate::notif_settings::muted_until(app, MuteTarget::Guild(guild_id)).is_some()
        || !crate::read_state::has_unread_messages(app, channel.id)
    {
        return false;
    }
    crate::notif_settings::scope_level(app, GuildKey::Guild(guild_id))
        == MessageNotifications::AllMessages
}

fn row_channel(kind: &SwitcherRowKind) -> Option<Snowflake> {
    match kind {
        SwitcherRowKind::User { dm_channel_id, .. } => *dm_channel_id,
        SwitcherRowKind::GroupDm { channel_id }
        | SwitcherRowKind::TextChannel { channel_id, .. }
        | SwitcherRowKind::VoiceChannel { channel_id, .. } => Some(*channel_id),
        SwitcherRowKind::Guild { .. }
        | SwitcherRowKind::Link { .. }
        | SwitcherRowKind::Account { .. } => None,
    }
}

/// `generateGeneralResults`: users, group DMs, channels and guilds (not the current one), 5
/// of each, 100 of the only kind that matches; one row per result, best first.
fn general_results(ctx: &Ctx<'_>, search: &str) -> Vec<Entry> {
    let users = ctx.user_sources();
    let user_refs: Vec<&UserSource> = users.iter().collect();
    let weights = ctx.user_weights();
    let groups = ctx.group_sources();
    let channels = ctx.channel_sources();
    let guilds = ctx.guild_sources();
    let run = |limit: usize| -> [Vec<Ranked>; 4] {
        [
            search_users(search, &user_refs, &weights, ctx.me, limit),
            search_groups(search, &groups, limit),
            search_channels(search, &channels, false, limit),
            search_guilds(search, &guilds, ctx.current_guild, limit),
        ]
    };
    let mut categories = run(CATEGORY_LIMIT);
    let matching: Vec<usize> = (0..categories.len())
        .filter(|index| !categories[*index].is_empty())
        .collect();
    if let [only] = matching[..] {
        let mut more = run(MODE_LIMIT);
        categories[only] = std::mem::take(&mut more[only]);
    }
    let mut seen = HashSet::new();
    let mut ranked: Vec<Ranked> = categories
        .into_iter()
        .flatten()
        .filter(|ranked| seen.insert((ranked.kind, ranked.id)))
        .collect();
    ranked.sort_by(compare_ranked);
    ranked
        .iter()
        .filter_map(|ranked| ctx.ranked_entry(ranked))
        .collect()
}

/// `generateQueryModeResults`: the header, then the listing (no text) or the matches.
fn mode_results(ctx: &Ctx<'_>, mode: Mode, search: &str) -> (String, Vec<Entry>) {
    let header = match mode {
        Mode::Users { all } => match ctx.current_guild.filter(|_| !all) {
            Some(guild) => tf!(
                "Searching friends and members of {communityName}",
                communityName = ctx.guild_name(guild).unwrap_or_default()
            ),
            None => t(msg!("Searching all users")).to_owned(),
        },
        Mode::Text => t(msg!("Searching text channels")).to_owned(),
        Mode::Voice => t(msg!("Searching voice channels")).to_owned(),
        Mode::Guilds => t(msg!("Searching communities")).to_owned(),
    };
    if search.is_empty() {
        let entries = match mode {
            Mode::Users { .. } => recent_authors(ctx),
            Mode::Text => list_channels(ctx, false),
            Mode::Voice => list_channels(ctx, true),
            Mode::Guilds => ctx
                .guild_sources()
                .iter()
                .map(|(id, name)| ctx.guild_entry(*id, name))
                .collect(),
        };
        return (header, entries);
    }
    let ranked = match mode {
        Mode::Users { all } => {
            let users = ctx.user_sources();
            let community = ctx.current_guild.filter(|_| !all);
            let users: Vec<&UserSource> = users
                .iter()
                .filter(|user| {
                    community.is_none_or(|guild| {
                        ctx.is_friend(user.id)
                            || ctx
                                .app
                                .guilds
                                .by_id
                                .get(&guild)
                                .is_some_and(|record| record.members.contains_key(&user.id))
                    })
                })
                .collect();
            search_users(search, &users, &ctx.user_weights(), ctx.me, MODE_LIMIT)
        }
        Mode::Text => search_channels(search, &ctx.channel_sources(), false, MODE_LIMIT),
        Mode::Voice => search_channels(search, &ctx.channel_sources(), true, MODE_LIMIT),
        Mode::Guilds => search_guilds(search, &ctx.guild_sources(), ctx.current_guild, MODE_LIMIT),
    };
    let entries = ranked
        .iter()
        .filter_map(|ranked| ctx.ranked_entry(ranked))
        .collect();
    (header, entries)
}

/// `listRecentAuthors`: the authors of the current channel's loaded messages, newest first;
/// not the user, not bots, and in a guild only its members.
fn recent_authors(ctx: &Ctx<'_>) -> Vec<Entry> {
    let Some(channel_id) = ctx.current_channel else {
        return Vec::new();
    };
    let guild = ctx.channel(channel_id).and_then(|channel| channel.guild_id);
    let Some(messages) = ctx.app.messages.by_channel.get(&channel_id) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for record in messages.items.values().rev() {
        let author = &record.message.author;
        if Some(author.id) == ctx.me || author.bot || seen.contains(&author.id) {
            continue;
        }
        if let Some(guild) = guild
            && !ctx
                .app
                .guilds
                .by_id
                .get(&guild)
                .is_some_and(|record| record.members.contains_key(&author.id))
        {
            continue;
        }
        seen.insert(author.id);
        if let Some(entry) = ctx.user_entry(author.id) {
            entries.push(entry);
        }
        if entries.len() >= RECENT_AUTHOR_LIMIT {
            break;
        }
    }
    entries
}

/// `listChannels`: the current guild's channels (every guild's from the DM list), text
/// channels at 7 and, outside a guild, voice channels at 6 in a text listing; plus 3 for a
/// recently visited one, capped at 10 (7 for a voice channel); then by guild order and
/// position.
fn list_channels(ctx: &Ctx<'_>, voice: bool) -> Vec<Entry> {
    let sources = ctx.channel_sources();
    let mut pool: Vec<(&ChannelSource<'_>, f64)> = sources
        .iter()
        .filter(|source| source.can_access)
        .filter(|source| !voice || source.voice)
        .filter(|source| voice || !source.voice || ctx.current_guild.is_none())
        .filter(|source| {
            ctx.current_guild
                .is_none_or(|guild| source.channel.guild_id == Some(guild))
        })
        .map(|source| {
            let base = if !voice && source.voice {
                LISTING_VOICE_IN_TEXT_SCORE
            } else {
                LISTING_TEXT_SCORE
            };
            let score = if source.has_frecency {
                (base + FRECENCY_BONUS).min(if base >= 7.0 { 10.0 } else { 7.0 })
            } else {
                base
            };
            (source, score)
        })
        .collect();
    pool.sort_by(|(left, left_score), (right, right_score)| {
        right_score
            .total_cmp(left_score)
            .then_with(|| ctx.compare_channels(left.channel, right.channel))
    });
    pool.into_iter()
        .take(MODE_LIMIT)
        .filter_map(|(source, _)| ctx.channel_entry(source.channel))
        .collect()
}

/// "Go to message" for a link to a channel or a message of this instance (`parseChannelUrl`:
/// the web app's host or the instance's, `/channels/@me[/channel[/message]]` or
/// `/channels/guild/channel[/message]`).
fn link_entry(ctx: &Ctx<'_>, query: &str) -> Option<Entry> {
    let url = Url::parse(query).ok()?;
    let host = url_host(&url)?;
    let session = &ctx.app.session;
    let mut internal = vec![url_host(&session.instance)];
    if let Some(webapp) = session
        .endpoints
        .as_ref()
        .and_then(|endpoints| Url::parse(&endpoints.webapp).ok())
    {
        internal.push(url_host(&webapp));
    }
    if !internal.into_iter().flatten().any(|known| known == host) {
        return None;
    }
    let path = url.path();
    if !path.starts_with("/channels/") {
        return None;
    }
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let id = |segment: &str| -> Option<Snowflake> {
        (!segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit()))
            .then(|| segment.parse::<u64>().ok().map(Snowflake))
            .flatten()
    };
    let (guild_id, channel_id, message_id) = match segments[..] {
        ["channels", "@me"] => (None, None, None),
        ["channels", "@me", channel] => (None, Some(id(channel)?), None),
        ["channels", "@me", channel, message] => (None, Some(id(channel)?), Some(id(message)?)),
        ["channels", guild, channel] => (Some(id(guild)?), Some(id(channel)?), None),
        ["channels", guild, channel, message] => {
            (Some(id(guild)?), Some(id(channel)?), Some(id(message)?))
        }
        _ => return None,
    };
    Some(Entry {
        kind: SwitcherRowKind::Link {
            guild_id,
            channel_id,
            message_id,
        },
        title: t(GO_TO_MESSAGE).to_owned(),
        subtitle: Some(query.to_owned()),
    })
}

/// `host[:port]`, lowered.
fn url_host(url: &Url) -> Option<String> {
    let host = url.host_str()?.to_lowercase();
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diacritic_and_confusable_tables_fold_to_ascii() {
        for (from, to) in DIACRITICS.iter().chain(CONFUSABLES.iter()) {
            assert!(to.is_ascii_lowercase(), "{from} folds to {to}");
            for c in from.chars() {
                assert!(!c.is_ascii_uppercase(), "{c} is matched after lowering");
            }
        }
        assert_eq!(skeleton("Zoë Ｃаfé"), "zoe cafe");
        assert_eq!(strip_marks("e\u{301}"), "e");
    }

    #[test]
    fn whole_query_term_takes_a_dash_for_its_first_space() {
        let mut terms = channel_terms("off topic");
        assert_eq!(consume_best("off-topic", &mut terms, true), 7);
        assert!(terms.is_empty());
    }

    #[test]
    fn prefixes_parse_as_the_original() {
        assert_eq!(
            parse_prefix("@@ ada "),
            (Some(Mode::Users { all: true }), "ada")
        );
        assert_eq!(
            parse_prefix("@ada"),
            (Some(Mode::Users { all: false }), "ada")
        );
        assert_eq!(parse_prefix("#"), (Some(Mode::Text), ""));
        assert_eq!(parse_prefix("! party"), (Some(Mode::Voice), "party"));
        assert_eq!(parse_prefix("*x"), (Some(Mode::Guilds), "x"));
        assert_eq!(parse_prefix("  ada "), (None, "ada"));
    }
}

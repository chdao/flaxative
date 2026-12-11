//! Message search (Text chat spec §6.2 "Search"): the query, the request, the results and
//! the indexing poll, and the search bar's suggestions.
//!
//! The query language is the original's (`fluxer_app/src/features/search/utils/
//! SearchQueryParser.ts`): `key:value` filters with `-` negations, comma lists, quoted
//! values and `"exact phrases"`; a key the original does not know is plain text. [`parse`]
//! needs nothing but the text and the local UTC offset; names (`from:ada`, `in:general`) are
//! resolved against the store when the query becomes a request ([`SearchQuery::to_request`]),
//! as the original resolves them when it searches.
//!
//! The store has no clock (issue #109). Dates the text names (`2024-05-01`) become snowflake
//! bounds from the text alone; dates relative to now (`today`, `last:2d`, `may`) are resolved
//! against the newest message id the store knows, the same stand-in the pending messages use,
//! and are left out while it knows none (as the original leaves out a date it cannot read).

use flaxative_i18n::{msg, t};
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::time::Duration;

use fluxer_proto::models::{
    Channel, Message, SearchHas, SearchRequest, SearchResponse, SearchResults,
};
use fluxer_proto::{ChannelType, FLUXER_EPOCH, Permissions, Snowflake, UserPartial, UserPrivate};
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset, Weekday};

use super::port::{SearchAction, SearchScope, SortBy, SortOrder};
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::channels::Channels;
use crate::effect::ApiRequest;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::{EffectId, TimerId};
use crate::users::Users;

/// Results per page (`RESULTS_PER_PAGE` of `ChannelSearchResultsShared.tsx`).
pub const RESULTS_PER_PAGE: u8 = 25;
/// The last page the server serves (`page` 1–400, `MessageRequestSchemas.ts`).
pub const MAX_PAGE: u32 = 400;
/// Recent searches kept (`SEARCH_HISTORY_LIMIT` of `SearchHistory.ts`).
pub const RECENT_SEARCHES_KEPT: usize = 10;
/// Recent searches offered in the suggestions (`SEARCH_HISTORY_DISPLAY_LIMIT`).
pub const RECENT_SEARCHES_SHOWN: usize = 5;

/// The indexing poll (`utils/ChannelSearchPolling.ts`): 1500 ms, × 1.25 per poll, at most
/// 5000 ms.
const POLL_INITIAL_MS: f64 = 1500.0;
const POLL_BACKOFF: f64 = 1.25;
const POLL_MAX_MS: f64 = 5000.0;

/// Suggestions of one value filter (`MAX_FILTER_VALUE_SUGGESTIONS`).
const MAX_VALUE_SUGGESTIONS: usize = 12;
/// Filter keys listed while typing (`MAX_TYPED_FILTERS`).
const MAX_TYPED_FILTERS: usize = 15;
/// Date words listed while typing a date (`MAX_DATE_WORD_SUGGESTIONS`).
const MAX_DATE_WORDS: usize = 10;
/// Users or channels offered per filter for plain text (`PLAINTEXT_SUGGESTIONS_PER_FILTER`).
const PLAINTEXT_PER_FILTER: usize = 3;
/// The first year a date word may name (`SEARCH_DATE_YEAR_FLOOR`).
const YEAR_FLOOR: i32 = 2015;

const MS_PER_DAY: i64 = 86_400_000;

/// The search bar and the results panel.
#[derive(Clone, Debug, PartialEq)]
pub struct Search {
    /// The query as typed.
    pub text: String,
    /// The results panel is open.
    pub open: bool,
    /// The page shown (1-based); 0 before the first search.
    pub page: u32,
    pub sort_by: SortBy,
    pub sort_order: SortOrder,
    /// The scope menu's choice ("Current community" / "Current DM" by default).
    pub scope: SearchScope,
    /// The last page of results.
    pub results: Option<SearchResults>,
    /// The server is indexing; the search is asked again.
    pub indexing: bool,
    pub loading: Option<EffectId>,
    /// The recent searches by scope, newest first ([`RECENT_SEARCHES_KEPT`] each); kept in
    /// the settings file, so a logout keeps them.
    pub recent: RecentSearches,
    /// The query being searched: the text of the last submit, parsed.
    pub query: Option<SearchQuery>,
    /// The request last sent: the poll asks it again.
    pub request: Option<SearchRequest>,
    /// The indexing poll's timer.
    pub poll: Option<TimerId>,
    /// Polls answered "indexing" since the first one.
    pub poll_count: u32,
    /// The last search failed (the error, for the error state).
    pub error: Option<String>,
    /// The offset dates are read in. The store cannot read the system's time zone; the
    /// runtime sets it (UTC until then).
    pub utc_offset: UtcOffset,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            text: String::new(),
            open: false,
            page: 0,
            sort_by: SortBy::default(),
            sort_order: SortOrder::default(),
            scope: SearchScope::default(),
            results: None,
            indexing: false,
            loading: None,
            recent: RecentSearches::new(),
            query: None,
            request: None,
            poll: None,
            poll_count: 0,
            error: None,
            utc_offset: UtcOffset::UTC,
        }
    }
}

impl Search {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::Search(action)) => self.act(action, ctx, effects),
            CoreEvent::Api(ApiResult::SearchResults { id, response }) => {
                self.answer(*id, response, effects);
            }
            CoreEvent::Timer(id) if self.poll == Some(*id) => {
                self.poll = None;
                if let Some(request) = self.request.clone() {
                    self.loading = Some(effects.api(ApiRequest::SearchMessages(Box::new(request))));
                }
            }
            CoreEvent::EffectFailed { id, error } if self.loading == Some(*id) => {
                self.loading = None;
                self.indexing = false;
                self.poll = None;
                self.error = Some(error.to_string());
            }
            _ => {}
        }
    }

    fn act(&mut self, action: &SearchAction, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        match action {
            SearchAction::Edit(text) => text.clone_into(&mut self.text),
            SearchAction::Submit => {
                let text = self.text.trim().to_owned();
                if text.is_empty() {
                    return;
                }
                // `SearchHistory.add` keys by the search context; without a channel there is
                // none and nothing is remembered.
                let view = View::from_ctx(ctx);
                if let Some(channel) = view.selected_channel() {
                    let ts = view
                        .now()
                        .map_or(0, |now| u64::try_from(unix_millis(now)).unwrap_or(0));
                    remember(&mut self.recent, RecentSearchScope::of(channel), &text, ts);
                }
                self.query = Some(parse(&text, self.utc_offset));
                self.open = true;
                self.search(ctx, 1, None, effects);
            }
            SearchAction::ClearRecent => {
                let view = View::from_ctx(ctx);
                if let Some(channel) = view.selected_channel() {
                    self.recent.remove(&RecentSearchScope::of(channel));
                }
            }
            SearchAction::Page(page) => {
                if self.query.is_some() && (1..=MAX_PAGE).contains(page) {
                    self.search(ctx, *page, None, effects);
                }
            }
            SearchAction::Sort(by, order) => {
                if (self.sort_by, self.sort_order) == (*by, *order) {
                    return;
                }
                self.sort_by = *by;
                self.sort_order = *order;
                if self.query.is_some() {
                    self.search(ctx, 1, None, effects);
                }
            }
            SearchAction::Scope(scope) => {
                if self.scope == *scope {
                    return;
                }
                self.scope = *scope;
                if self.query.is_some() {
                    self.search(ctx, 1, Some(*scope), effects);
                }
            }
            SearchAction::Close => {
                // Results and the poll end with the panel; the text, the menus' choices and
                // the history stay.
                *self = Self {
                    text: std::mem::take(&mut self.text),
                    recent: std::mem::take(&mut self.recent),
                    sort_by: self.sort_by,
                    sort_order: self.sort_order,
                    scope: self.scope,
                    utc_offset: self.utc_offset,
                    ..Self::default()
                };
            }
        }
    }

    /// Asks for `page` of the current query.
    fn search(
        &mut self,
        ctx: &ChatCtx<'_>,
        page: u32,
        scope_override: Option<SearchScope>,
        effects: &mut Effects<'_>,
    ) {
        let Some(query) = &self.query else {
            return;
        };
        let view = View::from_ctx(ctx);
        let (request, scope) = query.build(&view, page, self, scope_override);
        self.scope = scope;
        self.page = page;
        self.indexing = false;
        self.poll = None;
        self.poll_count = 0;
        self.error = None;
        self.loading = Some(effects.api(ApiRequest::SearchMessages(Box::new(request.clone()))));
        self.request = Some(request);
    }

    fn answer(&mut self, id: EffectId, response: &SearchResponse, effects: &mut Effects<'_>) {
        // An answer nobody waits for (the panel was closed, or a newer query, sort, page or
        // scope asked again before it came) is dropped (#353).
        if self.loading != Some(id) {
            return;
        }
        self.loading = None;
        match response {
            SearchResponse::Results(results) => {
                self.page = results.page.max(1);
                self.results = Some(results.clone());
                self.indexing = false;
                self.poll = None;
                self.poll_count = 0;
                self.error = None;
            }
            SearchResponse::Indexing => {
                if self.indexing {
                    self.poll_count = self.poll_count.saturating_add(1);
                } else {
                    self.indexing = true;
                    self.poll_count = 0;
                }
                self.poll = Some(effects.schedule(indexing_poll_interval(self.poll_count)));
            }
        }
    }
}

/// Whose recent searches a search belongs to (`getChannelSearchContextId` of
/// `ChannelSearch.ts`): the guild's for a guild channel, the channel's own for a DM or a
/// group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RecentSearchScope {
    Guild(Snowflake),
    Channel(Snowflake),
}

impl RecentSearchScope {
    /// The scope of a search made in `channel`.
    #[must_use]
    pub fn of(channel: &Channel) -> Self {
        channel
            .guild_id
            .map_or(Self::Channel(channel.id), Self::Guild)
    }
}

/// One recent search (`SearchHistoryEntry`; the original's `hints` are not kept).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentSearch {
    /// The query, trimmed.
    pub query: String,
    /// When it was made, in Unix milliseconds (the store's stand-in for now, 0 when it has
    /// none).
    pub ts: u64,
}

/// The recent searches by scope, newest first.
pub type RecentSearches = BTreeMap<RecentSearchScope, Vec<RecentSearch>>;

/// Puts `query` first in `scope`'s recent searches, without a duplicate, keeping
/// [`RECENT_SEARCHES_KEPT`] (`SearchHistory.add`).
fn remember(recent: &mut RecentSearches, scope: RecentSearchScope, query: &str, ts: u64) {
    let list = recent.entry(scope).or_default();
    list.retain(|known| known.query != query);
    list.insert(
        0,
        RecentSearch {
            query: query.to_owned(),
            ts,
        },
    );
    list.truncate(RECENT_SEARCHES_KEPT);
}

/// What the settings file held, under the rules [`remember`] keeps: queries trimmed, empty
/// ones and repeats (after the first) dropped, [`RECENT_SEARCHES_KEPT`] per scope, empty
/// scopes dropped.
#[must_use]
pub fn normalized_recent_searches(recent: RecentSearches) -> RecentSearches {
    recent
        .into_iter()
        .filter_map(|(scope, list)| {
            let mut kept: Vec<RecentSearch> = Vec::new();
            for entry in list {
                let query = entry.query.trim();
                if query.is_empty() || kept.iter().any(|known| known.query == query) {
                    continue;
                }
                kept.push(RecentSearch {
                    query: query.to_owned(),
                    ts: entry.ts,
                });
                if kept.len() == RECENT_SEARCHES_KEPT {
                    break;
                }
            }
            (!kept.is_empty()).then_some((scope, kept))
        })
        .collect()
}

/// How long the `poll_count`th indexing poll waits (`getChannelSearchIndexingPollInterval`):
/// 1500 ms × 1.25ⁿ, at most 5000 ms, in whole milliseconds as `setTimeout` takes them.
#[must_use]
pub fn indexing_poll_interval(poll_count: u32) -> Duration {
    let exponent = i32::try_from(poll_count.min(64)).unwrap_or(64);
    let millis = (POLL_INITIAL_MS * POLL_BACKOFF.powi(exponent)).min(POLL_MAX_MS);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "between 1500 and 5000; truncated as `setTimeout` does"
    )]
    let millis = millis as u64;
    Duration::from_millis(millis)
}

// ---------------------------------------------------------------------------------------------
// The query.

/// A parsed query (`MessageSearchParams` of `SearchUtils.ts`, before names are resolved).
/// Lists keep the order the text gives, without duplicates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    /// The words that are not filters, spaces collapsed.
    pub content: Option<String>,
    /// `"quoted phrases"` outside filters.
    pub exact_phrases: Vec<String>,
    /// `any:a,b`.
    pub contents: Vec<String>,
    /// `from:` users, as typed (a tag, a username, an id or `@me`).
    pub from: Vec<String>,
    pub exclude_from: Vec<String>,
    /// `mentions:` users, as typed.
    pub mentions: Vec<String>,
    pub exclude_mentions: Vec<String>,
    /// `mentions:everyone` or `mentions:here`.
    pub mention_everyone: bool,
    /// `in:` channels, by name as typed.
    pub channels: Vec<String>,
    pub exclude_channels: Vec<String>,
    pub has: Vec<SearchHas>,
    pub exclude_has: Vec<SearchHas>,
    pub pinned: Option<bool>,
    /// `author-type:` (`user`, `bot`, `webhook`).
    pub author_type: Vec<String>,
    /// `sort:`. The sort menu decides the request's order, as in the original.
    pub sort_by: Option<SortBy>,
    /// `order:`, as `sort_by`.
    pub sort_order: Option<SortOrder>,
    /// `mature:`.
    pub include_nsfw: Option<bool>,
    pub embed_type: Vec<String>,
    pub exclude_embed_type: Vec<String>,
    pub embed_provider: Vec<String>,
    pub exclude_embed_provider: Vec<String>,
    /// `link:` hostnames.
    pub link_hostname: Vec<String>,
    pub exclude_link_hostname: Vec<String>,
    /// `filename:`.
    pub attachment_filename: Vec<String>,
    pub exclude_attachment_filename: Vec<String>,
    /// `ext:`, without the leading dot.
    pub attachment_extension: Vec<String>,
    pub exclude_attachment_extension: Vec<String>,
    /// `scope:`.
    pub scope: Option<SearchScope>,
    /// Date and id bounds, in the order typed; a later one overrides an earlier one.
    pub dates: Vec<DateFilter>,
    /// The offset the dates were typed in.
    pub utc_offset: UtcOffset,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            content: None,
            exact_phrases: Vec::new(),
            contents: Vec::new(),
            from: Vec::new(),
            exclude_from: Vec::new(),
            mentions: Vec::new(),
            exclude_mentions: Vec::new(),
            mention_everyone: false,
            channels: Vec::new(),
            exclude_channels: Vec::new(),
            has: Vec::new(),
            exclude_has: Vec::new(),
            pinned: None,
            author_type: Vec::new(),
            sort_by: None,
            sort_order: None,
            include_nsfw: None,
            embed_type: Vec::new(),
            exclude_embed_type: Vec::new(),
            embed_provider: Vec::new(),
            exclude_embed_provider: Vec::new(),
            link_hostname: Vec::new(),
            exclude_link_hostname: Vec::new(),
            attachment_filename: Vec::new(),
            exclude_attachment_filename: Vec::new(),
            attachment_extension: Vec::new(),
            exclude_attachment_extension: Vec::new(),
            scope: None,
            dates: Vec::new(),
            utc_offset: UtcOffset::UTC,
        }
    }
}

/// A date or id filter (`before:`, `after:`, `during:`/`on:`, a `..` range, `last:`,
/// `beforeid:`, `afterid:`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateFilter {
    /// Before the start of the period.
    Before(DateSpec),
    /// After the end of the period.
    After(DateSpec),
    /// Within the period.
    During(DateSpec),
    /// `a..b` under any date key: from the start of `a` to the end of `b`.
    Between(DateSpec, DateSpec),
    /// `last:2d`: newer than this long ago.
    Last {
        millis: u64,
    },
    BeforeId(Snowflake),
    AfterId(Snowflake),
}

/// A date of a date filter: a period the text names, or one relative to now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateSpec {
    /// From `start_ms` to `end_ms` (Unix milliseconds).
    Period {
        start_ms: i64,
        end_ms: i64,
    },
    /// An instant (a date with a time of day), in Unix milliseconds, with the offset it was
    /// typed in (its own, else the local one): `during:` ends with its day in that offset.
    Instant {
        at_ms: i64,
        offset: UtcOffset,
    },
    Now,
    Today,
    Yesterday,
    /// `week`: this week, from Monday.
    ThisWeek,
    /// `month`.
    ThisMonth,
    /// `year`.
    ThisYear,
    /// A month name: that month this year.
    Month(Month),
    /// A weekday name: that day this week.
    Weekday(Weekday),
}

/// A period in Unix milliseconds, with the offset whose day ends an instant's `during:`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Period {
    start: i64,
    end: i64,
    zone: UtcOffset,
}

impl DateSpec {
    /// The period, with `now` for the relative ones (`resolveSearchDatePeriod`).
    fn resolve(self, now: Option<OffsetDateTime>, offset: UtcOffset) -> Option<Period> {
        match self {
            Self::Period { start_ms, end_ms } => {
                return Some(Period {
                    start: start_ms,
                    end: end_ms,
                    zone: offset,
                });
            }
            Self::Instant { at_ms, offset } => {
                return Some(Period {
                    start: at_ms,
                    end: at_ms,
                    zone: offset,
                });
            }
            _ => {}
        }
        // A `now` the offset moves past the calendar's end has no day.
        let now = now?.checked_to_offset(offset)?;
        let today = now.date();
        let span = |start: Date, end: Option<Date>| {
            Some(Period {
                start: start_of(start, offset),
                end: start_of(end?, offset),
                zone: offset,
            })
        };
        match self {
            Self::Period { .. } | Self::Instant { .. } => None,
            Self::Now => {
                let at = unix_millis(now);
                Some(Period {
                    start: at,
                    end: at,
                    zone: offset,
                })
            }
            Self::Today => day_period(today, offset),
            Self::Yesterday => day_period(today.previous_day()?, offset),
            Self::ThisWeek => {
                let monday = week_start(today)?;
                span(monday, add_days(monday, 7))
            }
            Self::ThisMonth => {
                let first = today.replace_day(1).ok()?;
                span(first, next_month(first))
            }
            Self::ThisYear => {
                let first = Date::from_calendar_date(today.year(), Month::January, 1).ok()?;
                span(
                    first,
                    Date::from_calendar_date(today.year() + 1, Month::January, 1).ok(),
                )
            }
            Self::Month(month) => {
                let first = Date::from_calendar_date(today.year(), month, 1).ok()?;
                span(first, next_month(first))
            }
            Self::Weekday(weekday) => {
                let monday = week_start(today)?;
                day_period(
                    add_days(monday, i64::from(weekday.number_days_from_monday()))?,
                    offset,
                )
            }
        }
    }
}

impl SearchQuery {
    /// `min_id` and `max_id` of the date filters, in order, a later one overriding an
    /// earlier one (`parseQuery`). Relative dates need `now`; without it they are left out.
    #[must_use]
    pub fn id_bounds(&self, now: Option<OffsetDateTime>) -> (Option<Snowflake>, Option<Snowflake>) {
        let (mut min, mut max) = (None, None);
        let resolve = |spec: DateSpec| spec.resolve(now, self.utc_offset);
        for filter in &self.dates {
            match *filter {
                DateFilter::Before(spec) => {
                    if let Some(period) = resolve(spec) {
                        max = Some(snowflake_at(period.start));
                    }
                }
                DateFilter::After(spec) => {
                    if let Some(period) = resolve(spec) {
                        min = Some(snowflake_at(period.end));
                    }
                }
                DateFilter::During(spec) => {
                    if let Some(period) = resolve(spec) {
                        min = Some(snowflake_at(period.start));
                        max = during_upper_bound(period).map(snowflake_at);
                    }
                }
                DateFilter::Between(lower, upper) => {
                    if let (Some(lower), Some(upper)) = (resolve(lower), resolve(upper)) {
                        min = Some(snowflake_at(lower.start));
                        max = Some(snowflake_at(upper.end));
                    }
                }
                DateFilter::Last { millis } => {
                    if let Some(now) = now {
                        let ago = i64::try_from(millis).unwrap_or(i64::MAX);
                        min = Some(snowflake_at(unix_millis(now).saturating_sub(ago)));
                    }
                }
                DateFilter::BeforeId(id) => max = Some(id),
                DateFilter::AfterId(id) => min = Some(id),
            }
        }
        (min, max)
    }

    /// The request for `page` of this query, searched from the selected channel with the
    /// scope and sort menus' choices (`buildSearchParams`, `toApiParams`).
    #[must_use]
    pub fn to_request(&self, app: &App, page: u32) -> SearchRequest {
        self.build(&View::from_app(app), page, &app.chat.search, None)
            .0
    }

    /// The request, and the scope it searches (which becomes the menu's).
    fn build(
        &self,
        view: &View<'_>,
        page: u32,
        search: &Search,
        scope_override: Option<SearchScope>,
    ) -> (SearchRequest, SearchScope) {
        let context = view.selected_channel();
        let guild_id = context.and_then(|channel| channel.guild_id);
        let scope = resolve_scope(
            scope_options(context),
            search.scope,
            self.scope,
            scope_override,
        );
        let users = |names: &[String]| -> Vec<Snowflake> {
            unique(names.iter().filter_map(|name| view.resolve_user(name)))
        };
        let channels = |names: &[String]| -> Vec<Snowflake> {
            unique(
                names
                    .iter()
                    .filter_map(|name| view.resolve_channel(name, guild_id)),
            )
        };
        let (min_id, max_id) = self.id_bounds(view.now());
        let channel_id = channels(&self.channels);
        let request = SearchRequest {
            hits_per_page: Some(RESULTS_PER_PAGE),
            page: Some(page.clamp(1, MAX_PAGE)),
            max_id,
            min_id,
            content: self.content.clone(),
            contents: self.contents.clone(),
            exact_phrases: self.exact_phrases.clone(),
            channel_ids: channel_id.clone(),
            channel_id,
            exclude_channel_id: channels(&self.exclude_channels),
            author_type: self.author_type.clone(),
            exclude_author_type: Vec::new(),
            author_id: users(&self.from),
            exclude_author_id: users(&self.exclude_from),
            mentions: users(&self.mentions),
            exclude_mentions: users(&self.exclude_mentions),
            mention_everyone: self.mention_everyone.then_some(true),
            pinned: self.pinned,
            has: self.has.clone(),
            exclude_has: self.exclude_has.clone(),
            embed_type: self.embed_type.clone(),
            exclude_embed_type: self.exclude_embed_type.clone(),
            embed_provider: self.embed_provider.clone(),
            exclude_embed_provider: self.exclude_embed_provider.clone(),
            link_hostname: self.link_hostname.clone(),
            exclude_link_hostname: self.exclude_link_hostname.clone(),
            attachment_filename: self.attachment_filename.clone(),
            exclude_attachment_filename: self.exclude_attachment_filename.clone(),
            attachment_extension: self.attachment_extension.clone(),
            exclude_attachment_extension: self.exclude_attachment_extension.clone(),
            // `applySortModeToParams`: the menu's sort always wins over `sort:`/`order:`.
            sort_by: Some(search.sort_by),
            sort_order: Some(search.sort_order),
            include_nsfw: self.include_nsfw,
            scope: Some(scope),
            context_channel_id: context.map(|channel| channel.id),
            context_guild_id: guild_id,
        };
        (request, scope)
    }
}

fn unique<T: PartialEq>(items: impl Iterator<Item = T>) -> Vec<T> {
    let mut out = Vec::new();
    for item in items {
        push_unique(&mut out, item);
    }
    out
}

fn push_unique<T: PartialEq>(list: &mut Vec<T>, item: T) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// The scopes the scope menu offers from `channel` (`getScopeOptionsForChannel`).
fn scope_options(channel: Option<&Channel>) -> &'static [SearchScope] {
    const DM: &[SearchScope] = &[
        SearchScope::Current,
        SearchScope::AllDms,
        SearchScope::OpenDms,
        SearchScope::All,
        SearchScope::OpenDmsAndAllGuilds,
    ];
    const GUILD: &[SearchScope] = &[
        SearchScope::Current,
        SearchScope::AllGuilds,
        SearchScope::AllDms,
        SearchScope::OpenDms,
        SearchScope::All,
        SearchScope::OpenDmsAndAllGuilds,
    ];
    if channel.is_some_and(|channel| is_dm(channel.r#type)) {
        DM
    } else {
        GUILD
    }
}

/// `resolveSearchScope`: the menu's new choice, else the query's `scope:`, else the menu's
/// current one, each only if the channel offers it.
fn resolve_scope(
    options: &[SearchScope],
    active: SearchScope,
    parsed: Option<SearchScope>,
    scope_override: Option<SearchScope>,
) -> SearchScope {
    if let Some(scope) = scope_override.filter(|scope| options.contains(scope)) {
        return scope;
    }
    if scope_override.is_none()
        && let Some(scope) = parsed.filter(|scope| options.contains(scope))
    {
        return scope;
    }
    if options.contains(&active) {
        active
    } else {
        SearchScope::Current
    }
}

fn is_dm(kind: ChannelType) -> bool {
    matches!(
        kind,
        ChannelType::Dm | ChannelType::GroupDm | ChannelType::DmPersonalNotes
    )
}

// ---------------------------------------------------------------------------------------------
// The parser (`SearchQueryParser.ts`).

/// The filter keys the original knows (`KNOWN_KEYS`); `-` before a key negates it.
const KNOWN_KEYS: &[&str] = &[
    "from",
    "-from",
    "mentions",
    "-mentions",
    "in",
    "-in",
    "before",
    "during",
    "on",
    "after",
    "has",
    "-has",
    "pinned",
    "author-type",
    "sort",
    "order",
    "mature",
    "embed-type",
    "-embed-type",
    "embed-provider",
    "-embed-provider",
    "link",
    "-link",
    "filename",
    "-filename",
    "ext",
    "-ext",
    "last",
    "beforeid",
    "afterid",
    "any",
    "scope",
];

/// The quote characters (`QUOTE_CHARS`).
fn is_quote(ch: char) -> bool {
    matches!(
        ch,
        '"' | '\u{201c}' | '\u{201d}' | '\u{201f}' | '\u{2033}' | '\u{ab}' | '\u{bb}'
    )
}

/// One `key:value` of the text.
#[derive(Debug)]
struct Token {
    key: String,
    exclude: bool,
    value: String,
}

struct KeyMatch {
    key: String,
    exclude: bool,
    value_start: usize,
}

/// `matchFilterKeyAt`: a known key and its colon at `index`.
fn match_key_at(chars: &[char], index: usize) -> Option<KeyMatch> {
    let exclude = chars.get(index) == Some(&'-');
    let key_start = if exclude { index + 1 } else { index };
    let mut cursor = key_start;
    while cursor < chars.len() && chars[cursor] != ':' && chars[cursor] != ' ' {
        cursor += 1;
    }
    if cursor >= chars.len() || chars[cursor] != ':' || cursor == key_start {
        return None;
    }
    let key = chars[key_start..cursor]
        .iter()
        .collect::<String>()
        .to_lowercase();
    KNOWN_KEYS.contains(&key.as_str()).then_some(KeyMatch {
        key,
        exclude,
        value_start: cursor + 1,
    })
}

/// `tokenize`: the filters, the loose words (spaces collapsed) and the `"phrases"`.
fn tokenize(query: &str) -> (Vec<Token>, String, Vec<String>) {
    let chars: Vec<char> = query.chars().collect();
    let n = chars.len();
    let mut tokens = Vec::new();
    let mut consumed: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while i < n {
        if chars[i] == ' ' {
            i += 1;
            continue;
        }
        let Some(found) = match_key_at(&chars, i) else {
            i += 1;
            continue;
        };
        let mut j = found.value_start;
        while j < n && chars[j] == ' ' {
            j += 1;
        }
        let absorbed_spaces = j > found.value_start;
        if j >= n || (absorbed_spaces && match_key_at(&chars, j).is_some()) {
            // A key without a value: out of the text, nothing to filter on.
            consumed.push(i..found.value_start);
            i = found.value_start;
            continue;
        }
        let mut end = j;
        let mut in_quotes = false;
        let mut escaped = false;
        while end < n {
            let ch = chars[end];
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if is_quote(ch) {
                in_quotes = !in_quotes;
            } else if !in_quotes && ch == ' ' {
                break;
            }
            end += 1;
        }
        tokens.push(Token {
            key: found.key,
            exclude: found.exclude,
            value: chars[j..end].iter().collect(),
        });
        consumed.push(i..end);
        i = end;
    }
    let mut remaining = Vec::new();
    let mut position = 0;
    for span in &consumed {
        if span.start > position {
            remaining.extend_from_slice(&chars[position..span.start]);
        }
        position = span.end;
    }
    if position < n {
        remaining.extend_from_slice(&chars[position..]);
    }
    let mut phrases = Vec::new();
    let mut content = String::new();
    let mut ri = 0;
    while ri < remaining.len() {
        if is_quote(remaining[ri]) {
            ri += 1;
            let mut phrase = String::new();
            let mut escaped = false;
            while ri < remaining.len() {
                let ch = remaining[ri];
                ri += 1;
                if escaped {
                    phrase.push(ch);
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if is_quote(ch) {
                    break;
                } else {
                    phrase.push(ch);
                }
            }
            let phrase = phrase.trim();
            if !phrase.is_empty() {
                phrases.push(phrase.to_owned());
            }
        } else {
            content.push(remaining[ri]);
            ri += 1;
        }
    }
    (tokens, normalize_spaces(&content), phrases)
}

fn normalize_spaces(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `splitCSV`: comma-separated items, each optionally quoted, `\` escaping.
fn split_csv(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut items = Vec::new();
    let mut i = 0;
    while i < n {
        while i < n && (chars[i].is_whitespace() || chars[i] == ',') {
            i += 1;
        }
        if i >= n {
            break;
        }
        let quoted = is_quote(chars[i]);
        if quoted {
            i += 1;
        }
        let mut buffer = String::new();
        let mut escaped = false;
        while i < n {
            let ch = chars[i];
            if escaped {
                buffer.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if quoted && is_quote(ch) {
                i += 1;
                break;
            } else if !quoted && ch == ',' {
                break;
            } else {
                buffer.push(ch);
            }
            i += 1;
        }
        items.push(buffer.trim().to_owned());
        while i < n && chars[i] != ',' {
            i += 1;
        }
        if i < n {
            i += 1;
        }
    }
    items.retain(|item| !item.is_empty());
    items
}

/// `normalizeHasValue`: the `has:` names, with `forward` for a forward (`snapshot`).
fn has_value(value: &str) -> Option<SearchHas> {
    Some(match value.to_lowercase().as_str() {
        "image" => SearchHas::Image,
        "sound" => SearchHas::Sound,
        "video" => SearchHas::Video,
        "file" => SearchHas::File,
        "sticker" => SearchHas::Sticker,
        "embed" => SearchHas::Embed,
        "link" => SearchHas::Link,
        "poll" => SearchHas::Poll,
        "snapshot" | "forward" => SearchHas::Snapshot,
        _ => return None,
    })
}

fn scope_value(value: &str) -> Option<SearchScope> {
    Some(match value {
        "current" => SearchScope::Current,
        "open_dms" => SearchScope::OpenDms,
        "all_dms" => SearchScope::AllDms,
        "all_guilds" => SearchScope::AllGuilds,
        "all" => SearchScope::All,
        "open_dms_and_all_guilds" => SearchScope::OpenDmsAndAllGuilds,
        _ => return None,
    })
}

/// Parses the search bar's text (`parseQuery`). Dates are read in `utc_offset`. Never fails:
/// an unreadable filter value is left out, an unknown key stays text.
#[must_use]
pub fn parse(text: &str, utc_offset: UtcOffset) -> SearchQuery {
    let (tokens, content, exact_phrases) = tokenize(text);
    let mut query = SearchQuery {
        content: (!content.is_empty()).then_some(content),
        exact_phrases,
        utc_offset,
        ..SearchQuery::default()
    };
    for token in tokens {
        let key = if token.key == "on" {
            "during"
        } else {
            token.key.as_str()
        };
        let exclude = key.starts_with('-') || token.exclude;
        let key = key.trim_start_matches('-');
        apply_token(&mut query, key, exclude, &token.value);
    }
    query
}

/// Adds `item` to the list or, negated, to its exclusion list.
fn pick(include: &mut Vec<String>, excluded: &mut Vec<String>, exclude: bool, item: String) {
    push_unique(if exclude { excluded } else { include }, item);
}

/// One filter of [`parse`] (the `switch` of `parseQuery`).
fn apply_token(query: &mut SearchQuery, key: &str, exclude: bool, value: &str) {
    let lowered = value.trim().to_lowercase();
    let comma_items = || {
        value
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
    };
    match key {
        "from" => {
            for name in split_csv(value) {
                pick(&mut query.from, &mut query.exclude_from, exclude, name);
            }
        }
        "mentions" => {
            for name in split_csv(value) {
                let lower = name.to_lowercase();
                if lower == "everyone" || lower == "here" {
                    query.mention_everyone = true;
                } else {
                    pick(
                        &mut query.mentions,
                        &mut query.exclude_mentions,
                        exclude,
                        name,
                    );
                }
            }
        }
        "in" => {
            for name in split_csv(value) {
                pick(
                    &mut query.channels,
                    &mut query.exclude_channels,
                    exclude,
                    name,
                );
            }
        }
        "has" => {
            for has in comma_items().filter_map(has_value) {
                push_unique(
                    if exclude {
                        &mut query.exclude_has
                    } else {
                        &mut query.has
                    },
                    has,
                );
            }
        }
        "pinned" => match lowered.as_str() {
            "true" | "yes" | "1" => query.pinned = Some(true),
            "false" | "no" | "0" => query.pinned = Some(false),
            _ => {}
        },
        "author-type" => {
            for item in comma_items().map(str::to_lowercase) {
                if matches!(item.as_str(), "user" | "bot" | "webhook") {
                    push_unique(&mut query.author_type, item);
                }
            }
        }
        "sort" => match lowered.as_str() {
            "timestamp" => query.sort_by = Some(SortBy::Timestamp),
            "relevance" => query.sort_by = Some(SortBy::Relevance),
            _ => {}
        },
        "order" => match lowered.as_str() {
            "asc" => query.sort_order = Some(SortOrder::Asc),
            "desc" => query.sort_order = Some(SortOrder::Desc),
            _ => {}
        },
        "mature" => match lowered.as_str() {
            "true" => query.include_nsfw = Some(true),
            "false" => query.include_nsfw = Some(false),
            _ => {}
        },
        "embed-type" => {
            for item in split_csv(value).iter().map(|item| item.to_lowercase()) {
                if matches!(item.as_str(), "image" | "video" | "sound" | "article") {
                    pick(
                        &mut query.embed_type,
                        &mut query.exclude_embed_type,
                        exclude,
                        item,
                    );
                }
            }
        }
        "embed-provider" => {
            for item in split_csv(value) {
                pick(
                    &mut query.embed_provider,
                    &mut query.exclude_embed_provider,
                    exclude,
                    item,
                );
            }
        }
        "link" => {
            for item in split_csv(value) {
                pick(
                    &mut query.link_hostname,
                    &mut query.exclude_link_hostname,
                    exclude,
                    item,
                );
            }
        }
        "filename" => {
            for item in split_csv(value) {
                pick(
                    &mut query.attachment_filename,
                    &mut query.exclude_attachment_filename,
                    exclude,
                    item,
                );
            }
        }
        "ext" => {
            for item in split_csv(value) {
                let item = item.strip_prefix('.').unwrap_or(&item).to_owned();
                pick(
                    &mut query.attachment_extension,
                    &mut query.exclude_attachment_extension,
                    exclude,
                    item,
                );
            }
        }
        "scope" => {
            if let Some(scope) = split_csv(value)
                .iter()
                .find_map(|item| scope_value(&item.trim().to_lowercase()))
            {
                query.scope = Some(scope);
            }
        }
        "last" => {
            if let Some(millis) = parse_duration(value) {
                query.dates.push(DateFilter::Last { millis });
            }
        }
        "beforeid" => {
            if let Ok(id) = value.trim().parse() {
                query.dates.push(DateFilter::BeforeId(id));
            }
        }
        "afterid" => {
            if let Ok(id) = value.trim().parse() {
                query.dates.push(DateFilter::AfterId(id));
            }
        }
        "any" => {
            for item in split_csv(value) {
                push_unique(&mut query.contents, item);
            }
        }
        "before" | "after" | "during" => {
            if let Some(filter) = date_filter(key, value, query.utc_offset) {
                query.dates.push(filter);
            }
        }
        _ => {}
    }
}

/// `parseDuration`: `<n>ms|s|m|h|d|w`.
fn parse_duration(input: &str) -> Option<u64> {
    let input = input.trim().to_lowercase();
    let split = input.find(|ch: char| !ch.is_ascii_digit())?;
    let (number, unit) = input.split_at(split);
    if number.is_empty() {
        return None;
    }
    let number: u64 = number.parse().ok()?;
    let unit_ms: u64 = match unit {
        "ms" => 1,
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        "w" => 604_800_000,
        _ => return None,
    };
    number.checked_mul(unit_ms)
}

fn date_filter(key: &str, value: &str, offset: UtcOffset) -> Option<DateFilter> {
    if value.contains("..") {
        let mut parts = value.split("..");
        let lower = date_spec(parts.next()?, offset)?;
        let upper = date_spec(parts.next()?, offset)?;
        return Some(DateFilter::Between(lower, upper));
    }
    let spec = date_spec(value, offset)?;
    Some(match key {
        "before" => DateFilter::Before(spec),
        "after" => DateFilter::After(spec),
        _ => DateFilter::During(spec),
    })
}

const MONTHS: [(&str, Month); 12] = [
    ("january", Month::January),
    ("february", Month::February),
    ("march", Month::March),
    ("april", Month::April),
    ("may", Month::May),
    ("june", Month::June),
    ("july", Month::July),
    ("august", Month::August),
    ("september", Month::September),
    ("october", Month::October),
    ("november", Month::November),
    ("december", Month::December),
];

const WEEKDAYS: [(&str, Weekday); 7] = [
    ("monday", Weekday::Monday),
    ("tuesday", Weekday::Tuesday),
    ("wednesday", Weekday::Wednesday),
    ("thursday", Weekday::Thursday),
    ("friday", Weekday::Friday),
    ("saturday", Weekday::Saturday),
    ("sunday", Weekday::Sunday),
];

/// `resolveSearchDatePeriod`: a date word, else an ISO or compact date (and time).
fn date_spec(input: &str, offset: UtcOffset) -> Option<DateSpec> {
    let word = input.trim().to_lowercase();
    if word.is_empty() {
        return None;
    }
    let relative = match word.as_str() {
        "now" => Some(DateSpec::Now),
        "today" => Some(DateSpec::Today),
        "yesterday" => Some(DateSpec::Yesterday),
        "week" => Some(DateSpec::ThisWeek),
        "month" => Some(DateSpec::ThisMonth),
        "year" => Some(DateSpec::ThisYear),
        _ => MONTHS
            .iter()
            .find(|(name, _)| *name == word)
            .map(|(_, month)| DateSpec::Month(*month))
            .or_else(|| {
                WEEKDAYS
                    .iter()
                    .find(|(name, _)| *name == word)
                    .map(|(_, weekday)| DateSpec::Weekday(*weekday))
            }),
    };
    if relative.is_some() {
        return relative;
    }
    // A year word: the whole year. (The original also refuses a year after the current one;
    // the store has no clock, so such a year is the whole year here.)
    if word.len() == 4 && word.bytes().all(|byte| byte.is_ascii_digit()) {
        let year: i32 = word.parse().ok()?;
        if year >= YEAR_FLOOR {
            let first = Date::from_calendar_date(year, Month::January, 1).ok()?;
            let next = Date::from_calendar_date(year + 1, Month::January, 1).ok()?;
            return Some(DateSpec::Period {
                start_ms: start_of(first, offset),
                end_ms: start_of(next, offset),
            });
        }
    }
    let (at, has_time) = parse_date_time(input.trim(), offset)?;
    if has_time {
        return Some(DateSpec::Instant {
            at_ms: unix_millis(at),
            offset: at.offset(),
        });
    }
    let period = day_period(at.date(), at.offset())?;
    Some(DateSpec::Period {
        start_ms: period.start,
        end_ms: period.end,
    })
}

/// An ISO 8601 date with an optional time and offset (`DateTime.fromISO` with `setZone`, `_`
/// or a space for the `T`), or the compact `YYYYMMDD[THHMM[SS]]` form; with whether it
/// names a time of day (`EXPLICIT_CLOCK_TIME_RE`). Week and ordinal dates are not read.
fn parse_date_time(input: &str, local: UtcOffset) -> Option<(OffsetDateTime, bool)> {
    let input = input.replacen('_', "T", 1).replacen(' ', "T", 1);
    let (date_part, time_part) = match input.split_once(['T', 't']) {
        Some((date, time)) => (date, Some(time)),
        None => (input.as_str(), None),
    };
    let date = parse_date(date_part)?;
    let Some(time_part) = time_part else {
        return Some((
            PrimitiveDateTime::new(date, Time::MIDNIGHT).assume_offset(local),
            false,
        ));
    };
    let (clock, offset) = split_offset(time_part)?;
    let time = parse_clock(clock)?;
    Some((
        PrimitiveDateTime::new(date, time).assume_offset(offset.unwrap_or(local)),
        true,
    ))
}

fn digits(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_date(text: &str) -> Option<Date> {
    let bytes = text.as_bytes();
    let (year, month, day) = match bytes.len() {
        // 2024-05-01
        10 if bytes[4] == b'-' && bytes[7] == b'-' => (
            digits(text.get(0..4)?)?,
            digits(text.get(5..7)?)?,
            digits(text.get(8..10)?)?,
        ),
        // 2024-05: its first day.
        7 if bytes[4] == b'-' => (digits(text.get(0..4)?)?, digits(text.get(5..7)?)?, 1),
        // 20240501
        8 => (
            digits(text.get(0..4)?)?,
            digits(text.get(4..6)?)?,
            digits(text.get(6..8)?)?,
        ),
        // 2010: the 1st of January (a year from 2015 is a year word).
        4 => (digits(text)?, 1, 1),
        _ => return None,
    };
    let month = Month::try_from(u8::try_from(month).ok()?).ok()?;
    Date::from_calendar_date(i32::try_from(year).ok()?, month, u8::try_from(day).ok()?).ok()
}

/// The time of day and its offset: `Z`, `±HH`, `±HHMM` or `±HH:MM` at the end.
fn split_offset(text: &str) -> Option<(&str, Option<UtcOffset>)> {
    if let Some(clock) = text.strip_suffix(['Z', 'z']) {
        return Some((clock, Some(UtcOffset::UTC)));
    }
    let Some(sign_at) = text.rfind(['+', '-']) else {
        return Some((text, None));
    };
    let (clock, zone) = text.split_at(sign_at);
    let negative = zone.starts_with('-');
    let zone = zone[1..].replace(':', "");
    let (hours, minutes) = match zone.len() {
        2 => (digits(&zone)?, 0),
        4 => (digits(zone.get(..2)?)?, digits(zone.get(2..)?)?),
        _ => return None,
    };
    let seconds = i32::try_from(hours * 3600 + minutes * 60).ok()?;
    let offset = UtcOffset::from_whole_seconds(if negative { -seconds } else { seconds }).ok()?;
    Some((clock, Some(offset)))
}

/// `HH`, `HH:MM`, `HH:MM:SS[.fff]` or the compact `HHMM[SS]`.
fn parse_clock(text: &str) -> Option<Time> {
    let (whole, fraction) = match text.split_once(['.', ',']) {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };
    let parts: Vec<&str> = if whole.contains(':') {
        whole.split(':').collect()
    } else {
        match whole.len() {
            2 => vec![whole],
            4 => vec![whole.get(..2)?, whole.get(2..)?],
            6 => vec![whole.get(..2)?, whole.get(2..4)?, whole.get(4..)?],
            _ => return None,
        }
    };
    if parts.len() > 3 || parts.iter().any(|part| part.len() != 2) {
        return None;
    }
    let field = |index: usize| parts.get(index).map_or(Some(0), |part| digits(part));
    let millis = match fraction {
        Some(fraction) => {
            let fraction: String = fraction.chars().take(3).collect();
            let scale = 10u32.pow(3 - u32::try_from(fraction.chars().count()).ok()?);
            digits(&fraction)? * scale
        }
        None => 0,
    };
    Time::from_hms_milli(
        u8::try_from(field(0)?).ok()?,
        u8::try_from(field(1)?).ok()?,
        u8::try_from(field(2)?).ok()?,
        u16::try_from(millis).ok()?,
    )
    .ok()
}

fn unix_millis(at: OffsetDateTime) -> i64 {
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MAX)
}

/// Unix milliseconds of the start of `date` in `offset`.
fn start_of(date: Date, offset: UtcOffset) -> i64 {
    unix_millis(PrimitiveDateTime::new(date, Time::MIDNIGHT).assume_offset(offset))
}

fn day_period(date: Date, offset: UtcOffset) -> Option<Period> {
    let start = start_of(date, offset);
    Some(Period {
        start,
        end: start.checked_add(MS_PER_DAY)?,
        zone: offset,
    })
}

fn add_days(date: Date, days: i64) -> Option<Date> {
    date.checked_add(time::Duration::days(days))
}

fn next_month(first: Date) -> Option<Date> {
    let (year, month) = if first.month() == Month::December {
        (first.year() + 1, Month::January)
    } else {
        (first.year(), first.month().next())
    };
    Date::from_calendar_date(year, month, 1).ok()
}

/// The Monday of `date`'s week. (The original uses the locale's first day of the week; the
/// store has no locale, so weeks are ISO weeks.)
fn week_start(date: Date) -> Option<Date> {
    add_days(date, -i64::from(date.weekday().number_days_from_monday()))
}

/// `resolveDuringUpperBound`: the end of the period, or for an instant the end of its day in
/// its zone (Luxon's `setZone` keeps the parsed zone). An instant whose day lies past the
/// calendar's end in that zone has no upper bound.
fn during_upper_bound(period: Period) -> Option<i64> {
    if period.end > period.start {
        return Some(period.end);
    }
    let at = OffsetDateTime::from_unix_timestamp_nanos(i128::from(period.start) * 1_000_000)
        .ok()?
        .checked_to_offset(period.zone)?;
    day_period(at.date(), period.zone).map(|day| day.end)
}

/// The smallest id of a millisecond (`fromTimestamp`); 0 before 2015.
fn snowflake_at(unix_millis: i64) -> Snowflake {
    let epoch = i64::try_from(FLUXER_EPOCH).unwrap_or(i64::MAX);
    let since_epoch = u64::try_from(unix_millis.saturating_sub(epoch)).unwrap_or(0);
    Snowflake(since_epoch.min(u64::MAX >> 22) << 22)
}

// ---------------------------------------------------------------------------------------------
// What the search reads of the store.

/// The parts of the store the search reads, from the [`App`] (selectors) or the reducers'
/// [`ChatCtx`].
struct View<'a> {
    me: Option<&'a UserPrivate>,
    guilds: &'a Guilds,
    channels: &'a Channels,
    users: &'a Users,
    selected: Option<Snowflake>,
}

impl<'a> View<'a> {
    fn from_app(app: &'a App) -> Self {
        Self {
            me: app.session.user(),
            guilds: &app.guilds,
            channels: &app.channels,
            users: &app.users,
            selected: app.ui.selected_channel,
        }
    }

    fn from_ctx(ctx: &ChatCtx<'a>) -> Self {
        Self {
            me: Some(ctx.me),
            guilds: ctx.guilds,
            channels: ctx.channels,
            users: ctx.users,
            selected: ctx.ui.selected_channel,
        }
    }

    fn selected_channel(&self) -> Option<&'a Channel> {
        self.selected.and_then(|id| self.channels.by_id.get(&id))
    }

    /// The store's stand-in for now: the time of the newest message id it knows.
    fn now(&self) -> Option<OffsetDateTime> {
        let newest = self
            .channels
            .by_id
            .values()
            .filter_map(|channel| channel.last_message_id)
            .max()?;
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(newest.timestamp_millis()) * 1_000_000)
            .ok()
    }

    /// `tryResolveUser`: an id, `@me`, or a tag or username of a known user.
    fn resolve_user(&self, name: &str) -> Option<Snowflake> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        if let Ok(id) = name.parse::<Snowflake>() {
            return Some(id);
        }
        if name.eq_ignore_ascii_case("@me") {
            return self.me.map(|me| me.id);
        }
        let is_tag = name.split_once('#').is_some_and(|(user, discriminator)| {
            is_bare_username(user)
                && discriminator.len() == 4
                && discriminator.bytes().all(|byte| byte.is_ascii_digit())
        });
        if !is_tag && !is_bare_username(name) {
            return None;
        }
        // `getUserByTag`.
        let matches = |username: &str, discriminator: &str, bot: bool| {
            format!("{username}#{discriminator}") == name
                || (!shows_discriminator(discriminator, bot) && username.eq_ignore_ascii_case(name))
        };
        if let Some(me) = self.me
            && matches(&me.username, &me.discriminator, false)
        {
            return Some(me.id);
        }
        self.users
            .by_id
            .values()
            .filter(|user| matches(&user.username, &user.discriminator, user.bot))
            .map(|user| user.id)
            .min()
    }

    /// `tryResolveChannel`: a channel of the guild by name (exact, then partial), or outside
    /// a guild a private channel by its display name.
    fn resolve_channel(&self, name: &str, guild_id: Option<Snowflake>) -> Option<Snowflake> {
        let target = name.to_lowercase();
        let candidates: Vec<(&Channel, String)> = match guild_id {
            Some(guild_id) => sorted(
                self.channels
                    .by_id
                    .values()
                    .filter(|channel| channel.guild_id == Some(guild_id)),
            )
            .into_iter()
            .map(|channel| (channel, channel.name.clone().unwrap_or_default()))
            .collect(),
            None => sorted(self.private_channels())
                .into_iter()
                .map(|channel| (channel, self.dm_search_name(channel)))
                .collect(),
        };
        candidates
            .iter()
            .find(|(_, display)| display.to_lowercase() == target)
            .or_else(|| {
                candidates
                    .iter()
                    .find(|(_, display)| display.to_lowercase().contains(&target))
            })
            .map(|(channel, _)| channel.id)
    }

    fn private_channels(&self) -> impl Iterator<Item = &'a Channel> {
        self.channels
            .by_id
            .values()
            .filter(|channel| channel.guild_id.is_none() && is_dm(channel.r#type))
    }

    /// `resolveSearchChannelDisplayName`: a DM by its recipient's tag, others by name.
    fn dm_search_name(&self, channel: &Channel) -> String {
        if channel.r#type == ChannelType::Dm {
            return channel
                .recipients
                .first()
                .map(|recipient| {
                    self.users
                        .get(recipient.id)
                        .map_or_else(|| user_tag(recipient), user_tag)
                })
                .unwrap_or_default();
        }
        channel
            .name
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_owned()
    }

    /// The suggestion label of a private channel (`resolveChannelSuggestionDisplayName`).
    fn dm_display_name(&self, channel: &Channel) -> String {
        match channel.r#type {
            // The client's own capitals (the original's message is "Personal notes").
            ChannelType::DmPersonalNotes => t(msg!("Personal Notes")).to_owned(),
            ChannelType::GroupDm => channel
                .name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map_or_else(
                    || {
                        channel
                            .recipients
                            .iter()
                            .map(|recipient| recipient.username.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    },
                    str::to_owned,
                ),
            _ => self.dm_search_name(channel),
        }
    }
}

/// Channels by position, then id.
fn sorted<'a>(channels: impl Iterator<Item = &'a Channel>) -> Vec<&'a Channel> {
    let mut channels: Vec<&Channel> = channels.collect();
    channels.sort_by_key(|channel| (channel.position.unwrap_or(i32::MAX), channel.id));
    channels
}

/// `BARE_USERNAME_RE`.
fn is_bare_username(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// `shouldShowDiscriminator` on an instance with unique usernames: bots and non-zero
/// discriminators show it.
fn shows_discriminator(discriminator: &str, bot: bool) -> bool {
    bot || !discriminator.bytes().all(|byte| byte == b'0')
}

/// `formatUserTag`.
fn user_tag(user: &UserPartial) -> String {
    if shows_discriminator(&user.discriminator, user.bot) {
        format!("{}#{}", user.username, user.discriminator)
    } else {
        user.username.clone()
    }
}

// ---------------------------------------------------------------------------------------------
// The results panel.

/// What the results panel shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchResultsState {
    /// No search (the panel is closed).
    #[default]
    Idle,
    /// The search is on its way.
    Loading,
    /// "Indexing channel": the server is indexing, the search is asked again.
    Indexing,
    /// "No results".
    Empty,
    /// The search failed ([`Search::error`]).
    Error,
    /// A page of results.
    Results,
}

/// A run of consecutive results in one channel; the panel heads each with the channel.
#[derive(Clone, Debug, PartialEq)]
pub struct ResultGroup {
    pub channel_id: Snowflake,
    /// The channel, from the response or the store; `None` for a channel neither knows.
    pub channel: Option<Channel>,
    pub messages: Vec<Message>,
}

/// The results panel's model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchResultsModel {
    /// "{total} results".
    pub total: u32,
    /// The page shown (1-based), 0 before results.
    pub page: u32,
    /// Pages in all (at least 1 with results, at most [`MAX_PAGE`]).
    pub pages: u32,
    pub groups: Vec<ResultGroup>,
    pub state: SearchResultsState,
}

/// The results panel (`ChannelSearchResults.tsx`): the state, the counts and the results
/// grouped in runs of the same channel.
#[must_use]
pub fn search_results(app: &App) -> SearchResultsModel {
    let search = &app.chat.search;
    if !search.open {
        return SearchResultsModel::default();
    }
    let state = if search.indexing {
        SearchResultsState::Indexing
    } else if search.loading.is_some() {
        SearchResultsState::Loading
    } else if search.error.is_some() {
        SearchResultsState::Error
    } else {
        match &search.results {
            Some(results) if results.messages.is_empty() => SearchResultsState::Empty,
            Some(_) => SearchResultsState::Results,
            None => SearchResultsState::Idle,
        }
    };
    let Some(results) = &search.results else {
        return SearchResultsModel {
            state,
            ..SearchResultsModel::default()
        };
    };
    let per_page = if results.hits_per_page == 0 {
        u32::from(RESULTS_PER_PAGE)
    } else {
        results.hits_per_page
    };
    let pages = results.total.div_ceil(per_page).clamp(1, MAX_PAGE);
    let groups = if state == SearchResultsState::Results {
        group_runs(app, results)
    } else {
        Vec::new()
    };
    SearchResultsModel {
        total: results.total,
        page: results.page.max(1),
        pages,
        groups,
        state,
    }
}

fn group_runs(app: &App, results: &SearchResults) -> Vec<ResultGroup> {
    let channel = |id: Snowflake| {
        results
            .channels
            .iter()
            .chain(&results.threads)
            .find(|channel| channel.id == id)
            .or_else(|| app.channels.by_id.get(&id))
            .cloned()
    };
    let mut groups: Vec<ResultGroup> = Vec::new();
    for message in &results.messages {
        match groups.last_mut() {
            Some(group) if group.channel_id == message.channel_id => {
                group.messages.push(message.clone());
            }
            _ => groups.push(ResultGroup {
                channel_id: message.channel_id,
                channel: channel(message.channel_id),
                messages: vec![message.clone()],
            }),
        }
    }
    groups
}

// ---------------------------------------------------------------------------------------------
// The suggestions popout (`useMessageSearchAutocomplete.ts`).

/// A section of the search bar's popout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SuggestionKind {
    /// "Search filters".
    Filters,
    /// "Recent searches".
    Recent,
    /// "Users" (`from:`, `mentions:`).
    Users,
    /// "Channels" (`in:`).
    Channels,
    /// "Date options".
    Dates,
    /// "Values" of a filter with fixed values (`has:`, `pinned:`, …).
    Values,
}

/// One row of the popout. Choosing it replaces `replace` (a byte range of the text) with
/// `insert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub label: String,
    /// The hint beside the label.
    pub detail: Option<String>,
    pub insert: String,
    pub replace: Range<usize>,
    /// The user or channel the row names.
    pub id: Option<Snowflake>,
}

/// One section of the popout, in the order shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuggestionSection {
    pub kind: SuggestionKind,
    pub items: Vec<Suggestion>,
}

/// A filter of the popout (`getSearchFilterOptions`).
struct FilterOption {
    syntax: &'static str,
    detail: &'static str,
    values: &'static [(&'static str, Option<&'static str>)],
}

const HAS_VALUES: &[(&str, Option<&str>)] = &[
    ("image", Some(msg!("an uploaded image file"))),
    ("video", Some(msg!("an uploaded video file"))),
    ("link", Some(msg!("a URL typed in the message text"))),
    ("file", Some(msg!("any uploaded attachment"))),
    (
        "embed",
        Some(msg!("a rich embed or link preview (not an uploaded file)")),
    ),
    ("sound", Some(msg!("an uploaded audio file"))),
    ("poll", Some(msg!("a poll"))),
    ("sticker", Some(msg!("a sticker"))),
    ("forward", Some(msg!("a forwarded message"))),
];

const fn filter(
    syntax: &'static str,
    detail: &'static str,
    values: &'static [(&'static str, Option<&'static str>)],
) -> FilterOption {
    FilterOption {
        syntax,
        detail,
        values,
    }
}

const FILTERS: &[FilterOption] = &[
    filter("from:", msg!("a user"), &[]),
    filter("-from:", msg!("exclude a user"), &[]),
    filter("mentions:", msg!("a user"), &[]),
    filter("-mentions:", msg!("exclude a user"), &[]),
    filter(
        "has:",
        msg!("image, video, link, file, embed, sound, poll, sticker, or forward"),
        HAS_VALUES,
    ),
    filter(
        "-has:",
        msg!("exclude image, video, link, file, embed, sound, poll, sticker, or forward"),
        HAS_VALUES,
    ),
    filter("before:", msg!("a date or date range"), &[]),
    filter("on:", msg!("a date or date range"), &[]),
    filter("during:", msg!("a date or date range"), &[]),
    filter("after:", msg!("a date or date range"), &[]),
    filter("in:", msg!("a channel"), &[]),
    filter("-in:", msg!("exclude a channel"), &[]),
    filter(
        "pinned:",
        msg!("true or false"),
        &[("true", None), ("false", None)],
    ),
    filter(
        "author-type:",
        msg!("user, bot, or webhook"),
        &[("user", None), ("bot", None), ("webhook", None)],
    ),
    filter("link:", msg!("a hostname, e.g. example.com"), &[]),
    filter("-link:", msg!("exclude a hostname, e.g. example.com"), &[]),
    filter("filename:", msg!("part of an attachment filename"), &[]),
    filter(
        "-filename:",
        msg!("exclude part of an attachment filename"),
        &[],
    ),
    filter("ext:", msg!("a file extension, e.g. png"), &[]),
    filter("-ext:", msg!("exclude a file extension, e.g. png"), &[]),
    filter(
        "sort:",
        msg!("timestamp or relevance"),
        &[("timestamp", Some(msg!("Default"))), ("relevance", None)],
    ),
    filter(
        "order:",
        msg!("asc or desc"),
        &[("desc", Some(msg!("Default"))), ("asc", None)],
    ),
];

/// The filters listed first (`INLINE_FILTER_KEYS`).
const INLINE_FILTERS: &[&str] = &["from:", "in:", "has:", "mentions:"];

impl FilterOption {
    /// The key the original matches a partial word against (`authorType` for
    /// `author-type:`).
    fn key(&self) -> &'static str {
        if self.syntax == "author-type:" {
            "authorType"
        } else {
            self.syntax.trim_end_matches(':')
        }
    }

    fn negated(&self) -> bool {
        self.syntax.starts_with('-')
    }

    fn base(&self) -> &'static str {
        self.syntax.trim_start_matches('-').trim_end_matches(':')
    }

    /// `isSearchFilterOptionEligible` (`MessageSearchBarUtils.ts:47-54`): a filter only a
    /// community has (`requiresGuild`: `in:` and `-in:`, `SearchUtils.ts:372-389`, both
    /// `dmEligible`) is offered outside one only while personal information is not masked
    /// (`useMessageSearchAutocomplete.ts:160`; streaming privacy, #1244).
    fn eligible(&self, in_guild: bool, hide_personal_information: bool) -> bool {
        self.base() != "in" || in_guild || !hide_personal_information
    }

    fn suggestion(&self, replace: Range<usize>) -> Suggestion {
        Suggestion {
            label: self.syntax.to_owned(),
            detail: Some(t(self.detail).to_owned()),
            insert: self.syntax.to_owned(),
            replace,
            id: None,
        }
    }
}

/// The search bar's popout for `text` with the cursor at byte `cursor` (clamped to the text
/// and to a character boundary): the sections of `useMessageSearchAutocomplete`, for the word
/// before the cursor.
#[must_use]
pub fn search_suggestions(app: &App, text: &str, cursor: usize) -> Vec<SuggestionSection> {
    let mut cursor = cursor.min(text.len());
    while !text.is_char_boundary(cursor) {
        cursor -= 1;
    }
    let word_start = text[..cursor]
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map_or(0, |(index, ch)| index + ch.len_utf8());
    let word = &text[word_start..cursor];
    let replace = word_start..cursor;
    let view = View::from_app(app);
    let search = &app.chat.search;
    let scope = resolve_scope(
        scope_options(view.selected_channel()),
        search.scope,
        None,
        None,
    );
    let in_guild = view
        .selected_channel()
        .is_some_and(|channel| channel.guild_id.is_some());
    let hide_personal_information = crate::settings::streamer::masks(app).personal_information;
    let eligible = |filter: &FilterOption| filter.eligible(in_guild, hide_personal_information);
    let mut sections = Vec::new();
    let mut section = |kind: SuggestionKind, items: Vec<Suggestion>| {
        if !items.is_empty() {
            sections.push(SuggestionSection { kind, items });
        }
    };

    if let Some(filter) = FILTERS
        .iter()
        .find(|filter| word.starts_with(filter.syntax))
    {
        // An ineligible filter opens nothing (`useMessageSearchAutocomplete.ts:659-663`).
        if !eligible(filter) {
            return sections;
        }
        let term = &word[filter.syntax.len()..];
        let row = |value: &str, label: String, detail: Option<String>, id| Suggestion {
            label,
            detail,
            insert: format!("{}{} ", filter.syntax, quote_if_spaced(value)),
            replace: replace.clone(),
            id,
        };
        let (kind, items) = match filter.base() {
            "before" | "after" | "on" | "during" => (
                SuggestionKind::Dates,
                date_words(term.trim(), view.now(), search.utc_offset)
                    .into_iter()
                    .map(|(value, label)| row(&value, label, None, None))
                    .collect(),
            ),
            "from" | "mentions" => (
                SuggestionKind::Users,
                user_candidates(&view, scope, term, MAX_VALUE_SUGGESTIONS)
                    .into_iter()
                    .map(|user| {
                        let tag = user_tag(user);
                        row(&tag, tag.clone(), user.global_name.clone(), Some(user.id))
                    })
                    .collect(),
            ),
            "in" => (
                SuggestionKind::Channels,
                channel_candidates(&view, scope, term, MAX_VALUE_SUGGESTIONS)
                    .into_iter()
                    .map(|(channel, name)| row(&name, name.clone(), None, Some(channel.id)))
                    .collect(),
            ),
            _ => {
                let term = term.to_lowercase();
                (
                    SuggestionKind::Values,
                    filter
                        .values
                        .iter()
                        .filter(|(value, detail)| {
                            value.contains(term.as_str())
                                || detail.is_some_and(|detail| {
                                    t(detail).to_lowercase().contains(term.as_str())
                                })
                        })
                        .map(|(value, detail)| {
                            row(
                                value,
                                (*value).to_owned(),
                                detail.map(|detail| t(detail).to_owned()),
                                None,
                            )
                        })
                        .collect(),
                )
            }
        };
        section(kind, items);
        return sections;
    }

    let inline_filters = || {
        INLINE_FILTERS
            .iter()
            .filter_map(|syntax| FILTERS.iter().find(|filter| filter.syntax == *syntax))
            .filter(|filter| eligible(filter))
    };

    if word.is_empty() {
        // The filters (the inline ones first, no negations), then the recent searches.
        let items = inline_filters()
            .chain(FILTERS.iter().filter(|filter| {
                !filter.negated() && !INLINE_FILTERS.contains(&filter.syntax) && eligible(filter)
            }))
            .map(|filter| filter.suggestion(replace.clone()))
            .collect();
        section(SuggestionKind::Filters, items);
        let recent = view
            .selected_channel()
            .and_then(|channel| search.recent.get(&RecentSearchScope::of(channel)))
            .into_iter()
            .flatten()
            .take(RECENT_SEARCHES_SHOWN)
            .map(|entry| &entry.query)
            .map(|query| Suggestion {
                label: query.clone(),
                detail: None,
                insert: query.clone(),
                replace: 0..text.len(),
                id: None,
            })
            .collect();
        section(SuggestionKind::Recent, recent);
        return sections;
    }

    let partial = FILTERS
        .iter()
        .any(|filter| filter.syntax.contains(word) || filter.key().contains(word));
    if partial {
        let lower = word.to_lowercase();
        let items = FILTERS
            .iter()
            .filter(|filter| eligible(filter))
            .filter(|filter| {
                if lower.starts_with('-') {
                    filter.negated() && (lower == "-" || lower.starts_with(filter.syntax))
                } else {
                    !filter.negated() && filter.syntax.contains(lower.as_str())
                }
            })
            .take(MAX_TYPED_FILTERS)
            .map(|filter| filter.suggestion(replace.clone()))
            .collect();
        section(SuggestionKind::Filters, items);
        return sections;
    }

    // Plain text: the users and channels it could name, else the inline filters.
    let term = word.trim();
    let mut users = Vec::new();
    let mut channels = Vec::new();
    for syntax in ["from:", "in:", "mentions:"] {
        let row = |value: &str, id: Snowflake| Suggestion {
            label: value.to_owned(),
            detail: Some(syntax.to_owned()),
            insert: format!("{syntax}{} ", quote_if_spaced(value)),
            replace: replace.clone(),
            id: Some(id),
        };
        if syntax == "in:" {
            if FILTERS
                .iter()
                .find(|filter| filter.syntax == syntax)
                .is_some_and(|filter| !eligible(filter))
            {
                continue;
            }
            for (channel, name) in channel_candidates(&view, scope, term, PLAINTEXT_PER_FILTER) {
                channels.push(row(&name, channel.id));
            }
        } else {
            for user in user_candidates(&view, scope, term, PLAINTEXT_PER_FILTER) {
                users.push(row(&user_tag(user), user.id));
            }
        }
    }
    if users.is_empty() && channels.is_empty() {
        let items = inline_filters()
            .map(|filter| filter.suggestion(replace.clone()))
            .collect();
        section(SuggestionKind::Filters, items);
    } else {
        section(SuggestionKind::Users, users);
        section(SuggestionKind::Channels, channels);
    }
    sections
}

fn quote_if_spaced(value: &str) -> String {
    if value.chars().any(char::is_whitespace) {
        format!("\"{}\"", value.replace('"', "\\\""))
    } else {
        value.to_owned()
    }
}

/// How well `candidate` matches `term` (`matchSorter`, simplified): 0 equal, 1 prefix, 2 a
/// word of it starts with the term, 3 contains it; `None` otherwise. An empty term matches
/// everything.
fn match_rank(candidate: &str, term: &str) -> Option<u8> {
    if term.is_empty() {
        return Some(3);
    }
    let candidate = candidate.to_lowercase();
    let term = term.to_lowercase();
    if candidate == term {
        Some(0)
    } else if candidate.starts_with(&term) {
        Some(1)
    } else if candidate
        .split(|ch: char| !ch.is_alphanumeric())
        .any(|word| word.starts_with(&term))
    {
        Some(2)
    } else if candidate.contains(&term) {
        Some(3)
    } else {
        None
    }
}

/// The users a `from:`/`mentions:` term can mean (`resolveUserSuggestions`): with a
/// community scope the known members of the community (or of all of them), otherwise the
/// user and the DM's recipients; best matches first.
fn user_candidates<'a>(
    view: &View<'a>,
    scope: SearchScope,
    term: &str,
    limit: usize,
) -> Vec<&'a UserPartial> {
    let guild_id = view.selected_channel().and_then(|channel| channel.guild_id);
    let guild_ids: Vec<Snowflake> = match scope {
        SearchScope::Current => guild_id.into_iter().collect(),
        SearchScope::AllGuilds | SearchScope::All | SearchScope::OpenDmsAndAllGuilds => {
            let mut ids: Vec<Snowflake> = view.guilds.by_id.keys().copied().collect();
            ids.sort_unstable();
            ids
        }
        SearchScope::AllDms | SearchScope::OpenDms => Vec::new(),
    };
    let mut ids: Vec<Snowflake> = Vec::new();
    if guild_ids.is_empty() {
        ids.extend(view.me.map(|me| me.id));
        if let Some(channel) = view.selected_channel() {
            ids.extend(channel.recipients.iter().map(|recipient| recipient.id));
        }
    } else {
        for guild_id in guild_ids {
            if let Some(record) = view.guilds.by_id.get(&guild_id) {
                let mut members: Vec<Snowflake> = record.members.keys().copied().collect();
                members.sort_unstable();
                ids.extend(members);
            }
        }
    }
    let mut seen = HashSet::new();
    let mut ranked: Vec<(u8, usize, &UserPartial)> = ids
        .into_iter()
        .filter(|id| seen.insert(*id))
        .filter_map(|id| view.users.get(id))
        .enumerate()
        .filter_map(|(order, user)| {
            let rank = [
                match_rank(&user.username, term),
                match_rank(&user_tag(user), term),
            ]
            .into_iter()
            .flatten()
            .min()?;
            Some((rank, order, user))
        })
        .collect();
    ranked.sort_by_key(|(rank, order, _)| (*rank, *order));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, user)| user)
        .collect()
}

/// The channels an `in:` term can mean (`resolveChannelSuggestions`,
/// `getChannelSuggestionSearchPlan`): the selected channel first, then the best matches.
fn channel_candidates<'a>(
    view: &View<'a>,
    scope: SearchScope,
    term: &str,
    limit: usize,
) -> Vec<(&'a Channel, String)> {
    let selected = view.selected_channel();
    let guild_id = selected.and_then(|channel| channel.guild_id);
    // Which DMs: the current one, all of them (every DM here is open), or none.
    let (current_dm, all_dms) = match scope {
        SearchScope::Current => (guild_id.is_none(), false),
        SearchScope::AllDms
        | SearchScope::OpenDms
        | SearchScope::All
        | SearchScope::OpenDmsAndAllGuilds => (false, true),
        SearchScope::AllGuilds => (false, false),
    };
    // Which guilds: the current one, all of them (`None`), or none.
    let guilds: Option<Option<Snowflake>> = match scope {
        SearchScope::Current => guild_id.map(Some),
        SearchScope::AllGuilds | SearchScope::All | SearchScope::OpenDmsAndAllGuilds => Some(None),
        SearchScope::AllDms | SearchScope::OpenDms => None,
    };
    let mut candidates: Vec<(&Channel, String)> = Vec::new();
    if current_dm {
        if let Some(channel) = selected.filter(|channel| channel.guild_id.is_none()) {
            candidates.push((channel, view.dm_display_name(channel)));
        }
    } else if all_dms {
        for channel in sorted(view.private_channels()) {
            candidates.push((channel, view.dm_display_name(channel)));
        }
    }
    if let Some(only) = guilds {
        let me = view.me.map(|me| me.id);
        let readable = Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY;
        let searchable = |channel: &&Channel| {
            channel.guild_id.is_some()
                && only.is_none_or(|guild| channel.guild_id == Some(guild))
                && matches!(
                    channel.r#type,
                    ChannelType::GuildText
                        | ChannelType::GuildVoice
                        | ChannelType::GuildAnnouncement
                )
                && me.is_some_and(|me| view.guilds.permissions_in(me, channel).contains(readable))
        };
        for channel in sorted(view.channels.by_id.values().filter(searchable)) {
            candidates.push((channel, channel.name.clone().unwrap_or_default()));
        }
    }
    let mut ranked: Vec<(bool, u8, usize, (&Channel, String))> = candidates
        .into_iter()
        .filter(|(_, name)| !name.is_empty())
        .enumerate()
        .filter_map(|(order, (channel, name))| {
            let rank = match_rank(&name, term)?;
            let current = selected.is_some_and(|selected| selected.id == channel.id);
            Some((!current, rank, order, (channel, name)))
        })
        .collect();
    ranked.sort_by_key(|(not_current, rank, order, _)| (*not_current, *rank, *order));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, _, row)| row)
        .collect()
}

/// Date rows for a date filter, `(value, label)`: with nothing typed today, yesterday and
/// now; otherwise the date words that match (`matchSearchDateWords`; the years need the
/// store's stand-in for now).
fn date_words(term: &str, now: Option<OffsetDateTime>, offset: UtcOffset) -> Vec<(String, String)> {
    if term.is_empty() {
        return vec![
            ("today".to_owned(), t(msg!("Today")).to_owned()),
            ("yesterday".to_owned(), t(msg!("Yesterday")).to_owned()),
            ("now".to_owned(), t(msg!("now")).to_owned()),
        ];
    }
    let mut words: Vec<String> = ["today", "yesterday", "week", "month", "year"]
        .iter()
        .map(|word| (*word).to_owned())
        .collect();
    if let Some(now) = now {
        let year = now.checked_to_offset(offset).unwrap_or(now).year();
        words.extend((YEAR_FLOOR..=year).rev().map(|year| year.to_string()));
    }
    words.extend(MONTHS.iter().map(|(name, _)| (*name).to_owned()));
    words.extend(WEEKDAYS.iter().map(|(name, _)| (*name).to_owned()));
    let needle = term.to_lowercase();
    let mut ranked: Vec<(u8, usize, String)> = words
        .into_iter()
        .enumerate()
        .filter_map(|(order, word)| {
            let rank = if word == needle {
                0
            } else if word.starts_with(&needle) {
                1
            } else if fuzzy(&needle, &word) {
                2
            } else {
                return None;
            };
            Some((rank, order, word))
        })
        .collect();
    ranked.sort_by_key(|(rank, order, _)| (*rank, *order));
    ranked
        .into_iter()
        .take(MAX_DATE_WORDS)
        .map(|(_, _, word)| (word.clone(), word))
        .collect()
}

/// `fuzzySearch`: the needle's characters appear in order in the haystack.
fn fuzzy(needle: &str, haystack: &str) -> bool {
    if needle.len() >= haystack.len() {
        return needle == haystack;
    }
    let mut chars = haystack.chars();
    needle.chars().all(|wanted| chars.any(|ch| ch == wanted))
}

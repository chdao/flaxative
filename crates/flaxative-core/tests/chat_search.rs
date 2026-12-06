//! Message search (Text chat plan, Task 17; spec §6.2 "Search"): the query parser, the
//! request it becomes, the results panel's model, the indexing poll, the recent searches and
//! the search bar's suggestions.

use flaxative_core::chat::SearchAction;
use flaxative_core::chat::search::{
    DateFilter, DateSpec, RecentSearchScope, ResultGroup, SearchQuery, SearchResultsState,
    SuggestionKind, parse, search_results, search_suggestions,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    UserAction,
};
use fluxer_proto::models::{
    SearchHas, SearchRequest, SearchResponse, SearchResults, SearchScope, SearchSortBy,
    SearchSortOrder,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use time::UtcOffset;
use time::macros::{datetime, offset};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SEARCH_RESULTS: &str = include_str!("../../../fixtures/rest/search_results.json");
const SEARCH_INDEXING: &str = include_str!("../../../fixtures/rest/search_indexing.json");

/// The guild of the `READY` fixture.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Guild text channels of the `READY` fixture.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// The DM with ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

/// Milliseconds since the Unix epoch of 2015-01-01, the Fluxer epoch.
const FLUXER_EPOCH: i64 = 1_420_070_400_000;

/// The smallest id of a millisecond, as the original's `fromTimestamp`.
fn snowflake_at(unix_millis: i64) -> Snowflake {
    let since_epoch = u64::try_from(unix_millis - FLUXER_EPOCH).expect("after 2015");
    Snowflake(since_epoch << 22)
}

fn millis(at: time::OffsetDateTime) -> i64 {
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).expect("in range")
}

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// Logged in, `READY` received, the guild's `#general` selected.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app
}

fn search(action: SearchAction) -> CoreEvent {
    CoreEvent::User(UserAction::Search(action))
}

/// The one search request among `effects`.
fn search_request(effects: &[Effect]) -> &SearchRequest {
    let requests: Vec<&SearchRequest> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::SearchMessages(request),
                ..
            } => Some(&**request),
            _ => None,
        })
        .collect();
    match requests.as_slice() {
        [request] => request,
        other => panic!("expected one search request, got {other:?} in {effects:?}"),
    }
}

/// The poll timer among `effects`, and how long it waits.
fn poll_timer(effects: &[Effect]) -> (flaxative_core::TimerId, u128) {
    let timers: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, after.as_millis())),
            _ => None,
        })
        .collect();
    match timers.as_slice() {
        [timer] => *timer,
        other => panic!("expected one timer, got {other:?} in {effects:?}"),
    }
}

fn results_fixture() -> SearchResults {
    match serde_json::from_str::<SearchResponse>(SEARCH_RESULTS).expect("search_results fixture") {
        SearchResponse::Results(results) => results,
        SearchResponse::Indexing => panic!("the results fixture is not indexing"),
    }
}

/// `response` as the answer to the search on its way (none: an answer nobody waits for).
fn answer(app: &App, response: SearchResponse) -> CoreEvent {
    CoreEvent::Api(ApiResult::SearchResults {
        id: app.chat.search.loading.unwrap_or(EffectId(0)),
        response: Box::new(response),
    })
}

fn indexing_fixture() -> SearchResponse {
    serde_json::from_str(SEARCH_INDEXING).expect("search_indexing fixture")
}

/// A copy of the fixture's message with another id, in another channel.
fn message(id: u64, channel_id: Snowflake) -> Message {
    let mut message = results_fixture().messages[0].clone();
    message.id = Snowflake(id);
    message.channel_id = channel_id;
    message
}

fn submit(app: &mut App, text: &str) -> Vec<Effect> {
    app.apply(search(SearchAction::Edit(text.to_owned())));
    app.apply(search(SearchAction::Submit))
}

fn query(build: impl FnOnce(&mut SearchQuery)) -> SearchQuery {
    let mut query = SearchQuery::default();
    build(&mut query);
    query
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

/// A whole day of the UTC calendar.
fn utc_day(start: time::OffsetDateTime) -> DateSpec {
    DateSpec::Period {
        start_ms: millis(start),
        end_ms: millis(start + time::Duration::DAY),
    }
}

#[test]
fn parse_cases() {
    let may_first = datetime!(2024-05-01 00:00 UTC);
    let cases: Vec<(&str, SearchQuery)> = vec![
        (
            "release checklist",
            query(|q| q.content = Some("release checklist".to_owned())),
        ),
        (
            "  spaced    out  ",
            query(|q| q.content = Some("spaced out".to_owned())),
        ),
        (
            "from:ada hello",
            query(|q| {
                q.from = strings(&["ada"]);
                q.content = Some("hello".to_owned());
            }),
        ),
        ("-from:ada", query(|q| q.exclude_from = strings(&["ada"]))),
        ("FROM:ada", query(|q| q.from = strings(&["ada"]))),
        ("from:ada,@me", query(|q| q.from = strings(&["ada", "@me"]))),
        (
            "from:\"ada lovelace\" notes",
            query(|q| {
                q.from = strings(&["ada lovelace"]);
                q.content = Some("notes".to_owned());
            }),
        ),
        ("mentions:ada", query(|q| q.mentions = strings(&["ada"]))),
        ("mentions:everyone", query(|q| q.mention_everyone = true)),
        ("has:image", query(|q| q.has = vec![SearchHas::Image])),
        ("has:forward", query(|q| q.has = vec![SearchHas::Snapshot])),
        (
            "-has:link,FILE,nonsense",
            query(|q| q.exclude_has = vec![SearchHas::Link, SearchHas::File]),
        ),
        (
            "before:2024-05-01",
            query(|q| q.dates = vec![DateFilter::Before(utc_day(may_first))]),
        ),
        (
            "after:2024-05-01",
            query(|q| q.dates = vec![DateFilter::After(utc_day(may_first))]),
        ),
        (
            "during:20240501",
            query(|q| q.dates = vec![DateFilter::During(utc_day(may_first))]),
        ),
        (
            "on:2024-05-01",
            query(|q| q.dates = vec![DateFilter::During(utc_day(may_first))]),
        ),
        (
            "before:2024-05-01T10:30",
            query(|q| {
                q.dates = vec![DateFilter::Before(DateSpec::Instant {
                    at_ms: millis(datetime!(2024-05-01 10:30 UTC)),
                    offset: UtcOffset::UTC,
                })];
            }),
        ),
        (
            "during:2024-05-01..2024-05-03",
            query(|q| {
                q.dates = vec![DateFilter::Between(
                    utc_day(may_first),
                    utc_day(datetime!(2024-05-03 00:00 UTC)),
                )];
            }),
        ),
        (
            "before:today after:yesterday",
            query(|q| {
                q.dates = vec![
                    DateFilter::Before(DateSpec::Today),
                    DateFilter::After(DateSpec::Yesterday),
                ];
            }),
        ),
        (
            "last:2d",
            query(|q| {
                q.dates = vec![DateFilter::Last {
                    millis: 172_800_000,
                }]
            }),
        ),
        ("before:someday", query(|_| {})),
        ("in:general", query(|q| q.channels = strings(&["general"]))),
        (
            "-in:staff",
            query(|q| q.exclude_channels = strings(&["staff"])),
        ),
        ("pinned:true", query(|q| q.pinned = Some(true))),
        ("pinned:no", query(|q| q.pinned = Some(false))),
        ("pinned:maybe", query(|_| {})),
        (
            "author-type:bot,webhook,alien",
            query(|q| q.author_type = strings(&["bot", "webhook"])),
        ),
        (
            "sort:relevance order:asc",
            query(|q| {
                q.sort_by = Some(SearchSortBy::Relevance);
                q.sort_order = Some(SearchSortOrder::Asc);
            }),
        ),
        (
            "scope:all_dms",
            query(|q| q.scope = Some(SearchScope::AllDms)),
        ),
        (
            "link:example.org -link:spam.example",
            query(|q| {
                q.link_hostname = strings(&["example.org"]);
                q.exclude_link_hostname = strings(&["spam.example"]);
            }),
        ),
        (
            "filename:report ext:.PDF -ext:png",
            query(|q| {
                q.attachment_filename = strings(&["report"]);
                q.attachment_extension = strings(&["PDF"]);
                q.exclude_attachment_extension = strings(&["png"]);
            }),
        ),
        (
            "\"exact phrase\" loose words",
            query(|q| {
                q.exact_phrases = strings(&["exact phrase"]);
                q.content = Some("loose words".to_owned());
            }),
        ),
        (
            // A key the original does not know is plain text.
            "foo:bar baz",
            query(|q| q.content = Some("foo:bar baz".to_owned())),
        ),
        (
            // A key without a value before another filter is dropped, not text.
            "from: in:general",
            query(|q| q.channels = strings(&["general"])),
        ),
        (
            "any:cat,dog",
            query(|q| q.contents = strings(&["cat", "dog"])),
        ),
        (
            "beforeid:123 afterid:45",
            query(|q| {
                q.dates = vec![
                    DateFilter::BeforeId(Snowflake(123)),
                    DateFilter::AfterId(Snowflake(45)),
                ];
            }),
        ),
    ];
    assert!(cases.len() >= 15);
    for (text, expected) in cases {
        assert_eq!(parse(text, UtcOffset::UTC), expected, "{text:?}");
    }
}

#[test]
fn dates_are_in_the_local_offset() {
    // Midnight in UTC−5 is 05:00 UTC.
    let parsed = parse("on:2024-05-01", offset!(-5));
    let start = datetime!(2024-05-01 05:00 UTC);
    assert_eq!(
        parsed.dates,
        vec![DateFilter::During(DateSpec::Period {
            start_ms: millis(start),
            end_ms: millis(start + time::Duration::DAY),
        })]
    );
    // An explicit offset wins over the local one.
    let parsed = parse("before:2024-05-01T10:00:00Z", offset!(-5));
    assert_eq!(
        parsed.dates,
        vec![DateFilter::Before(DateSpec::Instant {
            at_ms: millis(datetime!(2024-05-01 10:00 UTC)),
            offset: UtcOffset::UTC,
        })]
    );
    // Without one, the instant is in the local offset.
    let parsed = parse("before:2024-05-01T10:00", offset!(-5));
    assert_eq!(
        parsed.dates,
        vec![DateFilter::Before(DateSpec::Instant {
            at_ms: millis(datetime!(2024-05-01 15:00 UTC)),
            offset: offset!(-5),
        })]
    );
}

#[test]
fn during_an_instant_ends_with_its_day_in_its_zone() {
    // 23:00 at UTC+2 is 21:00 UTC; its day (in UTC+2) ends at 22:00 UTC, not at the end of
    // the local (UTC−5) day, as Luxon's `setZone` keeps the parsed zone.
    let parsed = parse("on:2024-05-01T23:00+02:00", offset!(-5));
    assert_eq!(
        parsed.id_bounds(None),
        (
            Some(snowflake_at(millis(datetime!(2024-05-01 21:00 UTC)))),
            Some(snowflake_at(millis(datetime!(2024-05-01 22:00 UTC))))
        )
    );
    // Without a zone, the local day.
    let parsed = parse("on:2024-05-01T10:00", offset!(-5));
    assert_eq!(
        parsed.id_bounds(None),
        (
            Some(snowflake_at(millis(datetime!(2024-05-01 15:00 UTC)))),
            Some(snowflake_at(millis(datetime!(2024-05-02 05:00 UTC))))
        )
    );
}

#[test]
fn date_filters_become_snowflake_bounds() {
    let day = |start: time::OffsetDateTime| (millis(start), millis(start + time::Duration::DAY));
    let (start, end) = day(datetime!(2024-05-01 00:00 UTC));
    // before: the start of the period is the upper bound.
    assert_eq!(
        parse("before:2024-05-01", UtcOffset::UTC).id_bounds(None),
        (None, Some(snowflake_at(start)))
    );
    // after: the end of the period is the lower bound.
    assert_eq!(
        parse("after:2024-05-01", UtcOffset::UTC).id_bounds(None),
        (Some(snowflake_at(end)), None)
    );
    // during: the whole period.
    assert_eq!(
        parse("on:2024-05-01", UtcOffset::UTC).id_bounds(None),
        (Some(snowflake_at(start)), Some(snowflake_at(end)))
    );
    // A range: from the start of the first to the end of the second.
    let (_, third_end) = day(datetime!(2024-05-03 00:00 UTC));
    assert_eq!(
        parse("during:2024-05-01..2024-05-03", UtcOffset::UTC).id_bounds(None),
        (Some(snowflake_at(start)), Some(snowflake_at(third_end)))
    );
    // Relative words need the time: without one they are left out, as an unreadable date.
    assert_eq!(
        parse("after:yesterday", UtcOffset::UTC).id_bounds(None),
        (None, None)
    );
    let now = datetime!(2024-05-10 15:00 UTC);
    let (yesterday_start, yesterday_end) = day(datetime!(2024-05-09 00:00 UTC));
    assert_eq!(
        parse("during:yesterday", UtcOffset::UTC).id_bounds(Some(now)),
        (
            Some(snowflake_at(yesterday_start)),
            Some(snowflake_at(yesterday_end))
        )
    );
    assert_eq!(
        parse("last:1h", UtcOffset::UTC).id_bounds(Some(now)),
        (
            Some(snowflake_at(millis(datetime!(2024-05-10 14:00 UTC)))),
            None
        )
    );
    // The later filter wins, as the original assigns them in order.
    assert_eq!(
        parse("after:2024-05-01 afterid:45", UtcOffset::UTC).id_bounds(None),
        (Some(Snowflake(45)), None)
    );
}

#[test]
fn request_scope_and_context() {
    let mut app = app();
    let effects = submit(&mut app, "from:ada in:staff has:image hello");
    let request = search_request(&effects);
    assert_eq!(request.content.as_deref(), Some("hello"));
    assert_eq!(request.author_id, vec![ADA]);
    assert_eq!(request.channel_id, vec![STAFF]);
    assert_eq!(request.channel_ids, vec![STAFF]);
    assert_eq!(request.has, vec![SearchHas::Image]);
    assert_eq!(request.scope, Some(SearchScope::Current));
    assert_eq!(request.context_channel_id, Some(GENERAL));
    assert_eq!(request.context_guild_id, Some(GUILD));
    assert_eq!(request.page, Some(1));
    // The sort menu decides, newest first by default.
    assert_eq!(request.sort_by, Some(SearchSortBy::Timestamp));
    assert_eq!(request.sort_order, Some(SearchSortOrder::Desc));
    assert!(app.chat.search.open);
    assert!(app.chat.search.loading.is_some());

    // `@me` and an id are users too; unknown names are left out.
    let request = SearchQuery::to_request(
        &parse(
            &format!("from:@me mentions:{ADA} mentions:nobody"),
            UtcOffset::UTC,
        ),
        &app,
        1,
    );
    assert_eq!(request.author_id, vec![ME]);
    assert_eq!(request.mentions, vec![ADA]);

    // A scope typed in the query is used when the channel offers it...
    let request = parse("scope:all_guilds", UtcOffset::UTC).to_request(&app, 1);
    assert_eq!(request.scope, Some(SearchScope::AllGuilds));
    // ...the scope menu sets it for the next searches.
    let effects = app.apply(search(SearchAction::Scope(SearchScope::All)));
    let request = search_request(&effects);
    assert_eq!(request.scope, Some(SearchScope::All));
    assert_eq!(request.page, Some(1));
    assert_eq!(app.chat.search.scope, SearchScope::All);

    // The sort menu searches page 1 again.
    let effects = app.apply(search(SearchAction::Sort(
        SearchSortBy::Relevance,
        SearchSortOrder::Desc,
    )));
    let request = search_request(&effects);
    assert_eq!(request.sort_by, Some(SearchSortBy::Relevance));
    assert_eq!(request.sort_order, Some(SearchSortOrder::Desc));
    // The same sort again changes nothing.
    let effects = app.apply(search(SearchAction::Sort(
        SearchSortBy::Relevance,
        SearchSortOrder::Desc,
    )));
    assert!(effects.is_empty(), "{effects:?}");

    // In a DM, the context is the DM alone and a community scope is not offered.
    app.apply(CoreEvent::User(UserAction::SelectChannel(DM)));
    let request = parse("scope:all_guilds in:ada", UtcOffset::UTC).to_request(&app, 1);
    assert_eq!(request.context_channel_id, Some(DM));
    assert_eq!(request.context_guild_id, None);
    assert_eq!(request.scope, Some(SearchScope::All));
    // `in:` names a DM by its recipient.
    assert_eq!(request.channel_id, vec![DM]);
}

#[test]
fn blank_query_is_not_searched() {
    let mut app = app();
    let effects = submit(&mut app, "   ");
    assert!(effects.is_empty(), "{effects:?}");
    assert!(!app.chat.search.open);
    assert!(app.chat.search.recent.is_empty());
}

#[test]
fn page_size_25() {
    let mut app = app();
    let effects = submit(&mut app, "checklist");
    assert_eq!(search_request(&effects).hits_per_page, Some(25));
    app.apply(answer(&app, SearchResponse::Results(results_fixture())));
    let model = search_results(&app);
    assert_eq!(model.total, 31);
    assert_eq!(model.page, 1);
    // 31 results, 25 a page.
    assert_eq!(model.pages, 2);

    let effects = app.apply(search(SearchAction::Page(2)));
    let request = search_request(&effects);
    assert_eq!(request.page, Some(2));
    assert_eq!(request.hits_per_page, Some(25));
    assert_eq!(request.content.as_deref(), Some("checklist"));
    assert_eq!(search_results(&app).state, SearchResultsState::Loading);

    // A page past the last the server allows is not asked for.
    let effects = app.apply(search(SearchAction::Page(401)));
    assert!(effects.is_empty(), "{effects:?}");
    let effects = app.apply(search(SearchAction::Page(0)));
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn indexing_poll_backoff() {
    let mut app = app();
    let effects = submit(&mut app, "checklist");
    let first = search_request(&effects).clone();
    let mut waits = Vec::new();
    for _ in 0..8 {
        let effects = app.apply(answer(&app, indexing_fixture()));
        assert_eq!(search_results(&app).state, SearchResultsState::Indexing);
        let (timer, after) = poll_timer(&effects);
        waits.push(after);
        // The poll asks the same question again.
        let effects = app.apply(CoreEvent::Timer(timer));
        assert_eq!(search_request(&effects), &first);
    }
    // 1500 ms × 1.25 per poll, at most 5000 ms.
    assert_eq!(waits, vec![1500, 1875, 2343, 2929, 3662, 4577, 5000, 5000]);

    // Results end the poll; a stale timer does nothing.
    let effects = app.apply(answer(&app, indexing_fixture()));
    let (timer, _) = poll_timer(&effects);
    search_request(&app.apply(CoreEvent::Timer(timer)));
    app.apply(answer(&app, SearchResponse::Results(results_fixture())));
    assert_eq!(search_results(&app).state, SearchResultsState::Results);
    assert!(app.apply(CoreEvent::Timer(timer)).is_empty());
    // An answer nobody waits for is dropped.
    app.apply(answer(&app, indexing_fixture()));
    assert_eq!(search_results(&app).state, SearchResultsState::Results);

    // A new search starts the backoff over.
    submit(&mut app, "other");
    let effects = app.apply(answer(&app, indexing_fixture()));
    assert_eq!(poll_timer(&effects).1, 1500);

    // Closing the panel stops the poll.
    app.apply(search(SearchAction::Close));
    assert!(!app.chat.search.open);
    assert_eq!(search_results(&app).state, SearchResultsState::Idle);
}

#[test]
fn grouping_runs_by_channel() {
    let mut app = app();
    submit(&mut app, "checklist");
    let mut results = results_fixture();
    results.messages = vec![
        message(10, GENERAL),
        message(9, GENERAL),
        message(8, STAFF),
        message(7, GENERAL),
        message(6, GENERAL),
        message(5, GENERAL),
    ];
    app.apply(answer(&app, SearchResponse::Results(results)));
    let model = search_results(&app);
    assert_eq!(model.state, SearchResultsState::Results);
    let shape: Vec<(Snowflake, Vec<u64>)> = model
        .groups
        .iter()
        .map(|group: &ResultGroup| {
            (
                group.channel_id,
                group.messages.iter().map(|message| message.id.0).collect(),
            )
        })
        .collect();
    // Runs, not buckets: `#general` comes back after `#staff`.
    assert_eq!(
        shape,
        vec![
            (GENERAL, vec![10, 9]),
            (STAFF, vec![8]),
            (GENERAL, vec![7, 6, 5]),
        ]
    );
    // The group knows its channel, from the response or the store.
    assert_eq!(
        model.groups[0]
            .channel
            .as_ref()
            .and_then(|channel| channel.name.as_deref()),
        Some("general")
    );
    assert_eq!(
        model.groups[1]
            .channel
            .as_ref()
            .and_then(|channel| channel.name.as_deref()),
        Some("staff")
    );

    // No messages: the empty state.
    submit(&mut app, "nothing");
    let mut empty = results_fixture();
    empty.messages.clear();
    empty.total = 0;
    app.apply(answer(&app, SearchResponse::Results(empty)));
    let model = search_results(&app);
    assert_eq!(model.state, SearchResultsState::Empty);
    assert!(model.groups.is_empty());
    assert_eq!(model.pages, 1);
}

#[test]
fn superseded_answer_is_dropped() {
    // Query A, then query B before A is answered (#353).
    let mut app = app();
    submit(&mut app, "first");
    let first = app.chat.search.loading.expect("A on its way");
    submit(&mut app, "second");
    let second = app.chat.search.loading.expect("B on its way");
    assert_ne!(first, second);
    let answered = |id, total| {
        let mut results = results_fixture();
        results.total = total;
        CoreEvent::Api(ApiResult::SearchResults {
            id,
            response: Box::new(SearchResponse::Results(results)),
        })
    };

    // A's answer comes first: dropped, B is still awaited.
    app.apply(answered(first, 7));
    assert_eq!(app.chat.search.loading, Some(second));
    assert_eq!(search_results(&app).state, SearchResultsState::Loading);

    // B's answer is the results.
    app.apply(answered(second, 31));
    assert_eq!(app.chat.search.loading, None);
    assert_eq!(search_results(&app).total, 31);

    // A page asked while another is on its way: only the last one counts.
    app.apply(search(SearchAction::Page(2)));
    let page_two = app.chat.search.loading.expect("page 2 on its way");
    app.apply(search(SearchAction::Page(1)));
    app.apply(answered(page_two, 5));
    assert_eq!(search_results(&app).state, SearchResultsState::Loading);
}

#[test]
fn failure_is_the_error_state() {
    let mut app = app();
    submit(&mut app, "checklist");
    let id = app.chat.search.loading.expect("a search on its way");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(search_results(&app).state, SearchResultsState::Error);
    assert!(app.chat.search.loading.is_none());
}

#[test]
fn recent_searches_kept_10() {
    let mut app = app();
    for n in 0..12 {
        submit(&mut app, &format!("query {n}"));
    }
    let recent = |app: &App| -> Vec<String> {
        app.chat.search.recent[&RecentSearchScope::Guild(GUILD)]
            .iter()
            .map(|entry| entry.query.clone())
            .collect()
    };
    let expected: Vec<String> = (2..12).rev().map(|n| format!("query {n}")).collect();
    assert_eq!(recent(&app), expected);

    // Searching again moves the query to the front, trimmed, without a duplicate.
    submit(&mut app, "  query 5 ");
    let after = recent(&app);
    assert_eq!(after.len(), 10);
    assert_eq!(after[0], "query 5");
    assert_eq!(after.iter().filter(|query| *query == "query 5").count(), 1);
}

#[test]
fn jump_from_result() {
    let mut app = app();
    submit(&mut app, "checklist");
    app.apply(answer(&app, SearchResponse::Results(results_fixture())));
    let model = search_results(&app);
    let group = &model.groups[0];
    let hit = &group.messages[0];
    // The card carries what "Jump" needs.
    let jump = UserAction::JumpToMessage {
        channel_id: group.channel_id,
        message_id: hit.id,
    };
    assert_eq!(group.channel_id, GENERAL);
    app.apply(CoreEvent::User(jump));
    // Jumping keeps the panel and its results, as the original.
    assert!(app.chat.search.open);
    let after = search_results(&app);
    assert_eq!(after.state, SearchResultsState::Results);
    assert_eq!(after.groups.len(), 1);
}

#[test]
fn suggestion_sections() {
    let mut app = app();
    submit(&mut app, "older search");

    // An empty word: the filters, then the recent searches.
    let sections = search_suggestions(&app, "", 0);
    let kinds: Vec<SuggestionKind> = sections.iter().map(|section| section.kind).collect();
    assert_eq!(kinds, vec![SuggestionKind::Filters, SuggestionKind::Recent]);
    let filters: Vec<&str> = sections[0]
        .items
        .iter()
        .map(|item| item.insert.as_str())
        .collect();
    assert_eq!(&filters[..4], &["from:", "in:", "has:", "mentions:"]);
    assert!(filters.iter().all(|filter| !filter.starts_with('-')));
    assert_eq!(sections[1].items[0].insert, "older search");

    // Part of a filter key: the matching filters.
    let sections = search_suggestions(&app, "hello be", 8);
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].kind, SuggestionKind::Filters);
    assert_eq!(sections[0].items[0].insert, "before:");
    assert_eq!(sections[0].items[0].replace, 6..8);

    // `from:` lists users, here the guild's members.
    let sections = search_suggestions(&app, "from:ad", 7);
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].kind, SuggestionKind::Users);
    assert_eq!(sections[0].items[0].id, Some(ADA));
    assert_eq!(sections[0].items[0].insert, "from:ada ");
    assert_eq!(sections[0].items[0].replace, 0..7);

    // `in:` lists channels that can be searched.
    let sections = search_suggestions(&app, "in:sta", 6);
    assert_eq!(sections[0].kind, SuggestionKind::Channels);
    assert_eq!(sections[0].items[0].id, Some(STAFF));
    assert_eq!(sections[0].items[0].insert, "in:staff ");

    // A date filter offers dates.
    let sections = search_suggestions(&app, "before:yes", 10);
    assert_eq!(sections[0].kind, SuggestionKind::Dates);
    assert_eq!(sections[0].items[0].insert, "before:yesterday ");
    let sections = search_suggestions(&app, "on:", 3);
    assert_eq!(sections[0].kind, SuggestionKind::Dates);
    assert!(!sections[0].items.is_empty());

    // A filter with fixed values offers them.
    let sections = search_suggestions(&app, "has:", 4);
    assert_eq!(sections[0].kind, SuggestionKind::Values);
    assert!(
        sections[0]
            .items
            .iter()
            .any(|item| item.insert == "has:image ")
    );

    // Plain text: users and channels it could mean.
    let sections = search_suggestions(&app, "ada", 3);
    let kinds: Vec<SuggestionKind> = sections.iter().map(|section| section.kind).collect();
    assert!(kinds.contains(&SuggestionKind::Users), "{sections:?}");
    let users = sections
        .iter()
        .find(|section| section.kind == SuggestionKind::Users)
        .expect("users");
    assert_eq!(users.items[0].insert, "from:ada ");

    // A cursor in the middle of a word only looks at what is before it.
    let sections = search_suggestions(&app, "from:ada", 3);
    assert_eq!(sections[0].kind, SuggestionKind::Filters);
    assert_eq!(sections[0].items[0].insert, "from:");
    // A cursor past the end or inside a character is clamped, not a panic.
    assert_eq!(
        search_suggestions(&app, "from:ad", 99)[0].kind,
        SuggestionKind::Users
    );
    let _ = search_suggestions(&app, "frö", 3);
}

#[test]
fn odd_input_never_panics() {
    let app = app();
    let inputs = [
        "",
        "-",
        ":",
        "-:",
        "from:",
        "from:   ",
        "\"unterminated phrase",
        "from:\"unterminated",
        "\\\\\\",
        "before:2024-13-45",
        "on:2024-05-01T25:00",
        "on:2024-05-01T10:00-a€",
        "on:2024-05-01T10:00+99:99",
        "on:2024-05-01T10:00:00.",
        "on:20240501T1",
        "during:..",
        "during:2024-05-01..",
        "last:99999999999999999999999d",
        "last:5ms last:d",
        "beforeid:-1 afterid:99999999999999999999999",
        "has:,,, in:\u{201c}general\u{201d}",
        "👍 from:👍 in:頻道 on:今日",
        "scope:nowhere sort:up order:sideways",
        // Instants and days at the edges of the calendar, moved past them by the offset.
        "on:9999-12-31T23:00Z",
        "on:9999-12-31",
        "during:9999-12-31T23:00Z..9999-12-31T23:30Z",
        "after:9999-12-31T23:00Z before:9999",
        "on:0000-01-01T00:30Z",
        "on:0000-01-01",
        "during:0000-01-01T00:30Z..0000-01-01",
        "on:now on:today on:yesterday on:week on:month on:year on:december on:sunday",
    ];
    let nows = [
        datetime!(2024-05-10 15:00 UTC),
        datetime!(9999-12-31 23:00 UTC),
        datetime!(-9999-01-01 01:00 UTC),
    ];
    for offset in [
        offset!(+14),
        offset!(-14),
        offset!(+25:59:59),
        offset!(-25:59:59),
    ] {
        for input in inputs {
            let query = parse(input, offset);
            let _ = query.id_bounds(None);
            for now in nows {
                let _ = query.id_bounds(Some(now));
            }
            let _ = query.to_request(&app, 1);
            for cursor in 0..=input.len() + 1 {
                let _ = search_suggestions(&app, input, cursor);
            }
        }
    }
}

/// Streaming privacy (#1244): outside a community, the filters that only a community has but
/// a DM may use (`in:`, `-in:`: `requiresGuild` and `dmEligible`, `SearchUtils.ts:372-389`)
/// are left out while personal information is masked (`isSearchFilterOptionEligible`,
/// `MessageSearchBarUtils.ts:47-54`, read with `StreamerMode.shouldHidePersonalInformation`
/// at `useMessageSearchAutocomplete.ts:160`). A community's channel keeps them.
#[test]
fn dm_only_filters_are_left_out_while_personal_information_is_masked() {
    use flaxative_core::persist::LocalSettings;
    use flaxative_core::settings::{LocalChange, SettingsAction, StreamerKey};
    let mut app = app();
    app.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: None,
            settings: LocalSettings::new(uuid::Uuid::from_u128(7), "status-token".to_owned()),
            cached_ready: None,
        },
    ));
    let streaming = |app: &mut App, on: bool| {
        app.apply(CoreEvent::User(UserAction::Settings(
            SettingsAction::Local(LocalChange::Streamer(StreamerKey::Enabled, on)),
        )));
    };
    let inserts = |app: &App, text: &str| -> Vec<String> {
        search_suggestions(app, text, text.len())
            .into_iter()
            .flat_map(|section| section.items)
            .map(|item| item.insert)
            .collect()
    };
    let names_a_channel =
        |inserts: &[String]| inserts.iter().any(|insert| insert.starts_with("in:"));
    let names_an_excluded_channel =
        |inserts: &[String]| inserts.iter().any(|insert| insert.starts_with("-in:"));

    app.apply(CoreEvent::User(UserAction::SelectChannel(DM)));
    assert!(names_a_channel(&inserts(&app, "")));
    assert!(names_an_excluded_channel(&inserts(&app, "-")));
    assert!(!search_suggestions(&app, "in:", 3).is_empty());

    streaming(&mut app, true);
    assert!(flaxative_core::settings::streamer::masks(&app).personal_information);
    let empty = inserts(&app, "");
    assert!(!names_a_channel(&empty), "{empty:?}");
    assert_eq!(&empty[..3], &["from:", "has:", "mentions:"]);
    assert!(!names_an_excluded_channel(&inserts(&app, "-")));
    assert!(!names_a_channel(&inserts(&app, "i")));
    // A typed `in:` opens nothing (`useMessageSearchAutocomplete.ts:659-663`).
    assert!(search_suggestions(&app, "in:", 3).is_empty());
    assert!(search_suggestions(&app, "-in:", 4).is_empty());
    // Plain text names no channel, and its fallback lists no `in:`.
    assert!(!names_a_channel(&inserts(&app, "ada")));
    assert!(!names_a_channel(&inserts(&app, "zzzz")));

    // A community's channel keeps them while masked.
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    assert!(names_a_channel(&inserts(&app, "")));
    assert!(!search_suggestions(&app, "in:sta", 6).is_empty());

    // And they return in the DM when streaming privacy is off.
    app.apply(CoreEvent::User(UserAction::SelectChannel(DM)));
    streaming(&mut app, false);
    assert!(names_a_channel(&inserts(&app, "")));
}

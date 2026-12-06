//! The search bar, its suggestions popout and the results panel (Text chat 30; spec §3.7,
//! §9.7). Models and updates only: no renderer, so these run on Windows too.

use flaxative_core::chat::SearchAction;
use flaxative_core::chat::search::{SuggestionKind, parse};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::screens::main::search::{self, Message, results, suggestions};
use fluxer_proto::models::{SearchResponse, SearchResults};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use time::UtcOffset;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");
const SEARCH_RESULTS: &str = include_str!("../../../fixtures/rest/search_results.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);

/// `UserAction` has no `PartialEq`: compare what `Debug` prints.
fn same(actual: &[UserAction], expected: &[UserAction]) {
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn apply(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

/// Logged in as charlie with #general of "Forked" open.
fn general() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    apply(
        &mut app,
        vec![UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        }],
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    apply(
        &mut app,
        vec![
            UserAction::SelectGuild(Some(GUILD)),
            UserAction::SelectChannel(GENERAL),
        ],
    );
    app
}

/// Types `text` into the bar and presses Enter.
fn submit(app: &mut App, state: &mut search::State, text: &str) {
    let actions = search::update(state, Message::Edit(text.to_owned()), app);
    apply(app, actions);
    let actions = search::update(state, Message::Submit, app);
    apply(app, actions);
}

/// The fixture's page of results with `messages` in its place (each `(id, channel)`).
fn results_with(messages: &[(u64, Snowflake)], total: u32, page: u32) -> SearchResults {
    let mut value: Value = serde_json::from_str(SEARCH_RESULTS).expect("search_results.json");
    let template = value["messages"][0].clone();
    value["messages"] = Value::Array(
        messages
            .iter()
            .map(|(id, channel)| {
                let mut message = template.clone();
                message["id"] = json!(id.to_string());
                message["channel_id"] = json!(channel.to_string());
                message
            })
            .collect(),
    );
    value["total"] = json!(total);
    value["page"] = json!(page);
    serde_json::from_value(value).expect("search results")
}

fn answer(app: &mut App, response: SearchResponse) {
    app.apply(CoreEvent::Api(ApiResult::SearchResults {
        id: app.chat.search.loading.expect("a search on its way"),
        response: Box::new(response),
    }));
}

#[test]
fn bar_submits_parsed_query() {
    let mut app = general();
    let mut state = search::State::default();

    let actions = search::update(
        &mut state,
        Message::Edit("from:ada release".to_owned()),
        &app,
    );
    same(
        &actions,
        &[UserAction::Search(SearchAction::Edit(
            "from:ada release".to_owned(),
        ))],
    );
    apply(&mut app, actions);
    assert!(state.suggesting, "typing opens the suggestions");

    let actions = search::update(&mut state, Message::Submit, &app);
    same(&actions, &[UserAction::Search(SearchAction::Submit)]);
    apply(&mut app, actions);
    assert!(!state.suggesting, "Enter closes the suggestions");
    assert!(app.chat.search.open, "the results panel opens");
    assert_eq!(
        app.chat.search.query,
        Some(parse("from:ada release", UtcOffset::UTC))
    );

    // The bar's X clears the text and closes the panel.
    let actions = search::update(&mut state, Message::Clear, &app);
    same(
        &actions,
        &[
            UserAction::Search(SearchAction::Edit(String::new())),
            UserAction::Search(SearchAction::Close),
        ],
    );

    // An empty query is not searched.
    assert!(search::update(&mut state, Message::Submit, &general()).is_empty());
}

#[test]
fn suggestion_sections() {
    let mut app = general();
    let mut state = search::State::default();
    let titles = |app: &App, text: &str| -> Vec<&'static str> {
        suggestions::model(app, text)
            .iter()
            .map(|section| section.title)
            .collect()
    };

    assert_eq!(titles(&app, ""), ["Search filters"]);
    let filters = &suggestions::model(&app, "")[0].items;
    assert_eq!(
        filters
            .iter()
            .take(4)
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        ["from:", "in:", "has:", "mentions:"],
        "the inline filters first"
    );

    submit(&mut app, &mut state, "release");
    assert_eq!(titles(&app, ""), ["Search filters", "Recent searches"]);
    assert_eq!(titles(&app, "from:"), ["Users"]);
    assert_eq!(titles(&app, "in:gen"), ["Channels"]);
    assert_eq!(titles(&app, "has:"), ["Values"]);
    assert_eq!(titles(&app, "before:"), ["Date options"]);
    assert_eq!(
        suggestions::title(SuggestionKind::Recent),
        "Recent searches"
    );

    // Picking a filter replaces the word under the cursor (the end of the text).
    let actions = search::update(&mut state, Message::Edit("release ha".to_owned()), &app);
    apply(&mut app, actions);
    let has = suggestions::model(&app, "release ha")
        .into_iter()
        .flat_map(|section| section.items)
        .find(|item| item.label == "has:")
        .expect("has: is offered for \"ha\"");
    let actions = search::update(&mut state, Message::Pick(has), &app);
    same(
        &actions,
        &[UserAction::Search(SearchAction::Edit(
            "release has:".to_owned(),
        ))],
    );
    assert!(
        state.suggesting,
        "a filter keeps the popout open for its value"
    );

    // Escape closes the popout and keeps the text.
    assert!(search::update(&mut state, Message::Dismiss, &app).is_empty());
    assert!(!state.suggesting);
}

#[test]
fn results_grouped_with_headers() {
    let mut app = general();
    let mut state = search::State::default();
    submit(&mut app, &mut state, "release");
    answer(
        &mut app,
        SearchResponse::Results(results_with(
            &[
                (1_554_250_000_000_000_010, GENERAL),
                (1_554_250_000_000_000_009, GENERAL),
                (1_554_250_000_000_000_008, ANNOUNCEMENTS),
                (1_554_250_000_000_000_007, GENERAL),
            ],
            4,
            1,
        )),
    );

    let panel = results::model(&app);
    assert_eq!(panel.title, "4 results");
    let results::Body::Results { groups, .. } = &panel.body else {
        panic!("results, not {:?}", panel.body);
    };
    let headers: Vec<(&str, usize)> = groups
        .iter()
        .map(|group| (group.header.as_str(), group.messages.len()))
        .collect();
    assert_eq!(
        headers,
        [("general", 2), ("announcements", 1), ("general", 1)],
        "runs of the same channel, each under its channel's name"
    );
    assert_eq!(panel.scope_label, "Current community");
    assert_eq!(panel.sort_label, "Newest");

    // One result: "1 result".
    answer_again(&mut app, &[(1_554_250_000_000_000_010, GENERAL)], 1);
    assert_eq!(results::model(&app).title, "1 result");

    // "Jump" on a result: the channel is opened at the message; the panel stays.
    let actions = search::update(
        &mut state,
        Message::Jump {
            channel_id: ANNOUNCEMENTS,
            message_id: Snowflake(1_554_250_000_000_000_008),
        },
        &app,
    );
    same(
        &actions,
        &[
            UserAction::SelectChannel(ANNOUNCEMENTS),
            UserAction::JumpToMessage {
                channel_id: ANNOUNCEMENTS,
                message_id: Snowflake(1_554_250_000_000_000_008),
            },
        ],
    );

    // The sort and scope menus.
    let actions = search::update(&mut state, Message::Sort(results::SortMode::Oldest), &app);
    same(
        &actions,
        &[UserAction::Search(SearchAction::Sort(
            flaxative_core::chat::SortBy::Timestamp,
            flaxative_core::chat::SortOrder::Asc,
        ))],
    );
    assert_eq!(
        results::scope_options(&app)
            .iter()
            .map(|(_, label)| *label)
            .collect::<Vec<_>>(),
        [
            "Current community",
            "All communities",
            "All DMs only",
            "Open DMs only",
            "All DMs + communities",
            "Open DMs + communities",
        ]
    );
}

/// Submits again and answers with `messages`.
fn answer_again(app: &mut App, messages: &[(u64, Snowflake)], total: u32) {
    app.apply(CoreEvent::User(UserAction::Search(SearchAction::Submit)));
    answer(
        app,
        SearchResponse::Results(results_with(messages, total, 1)),
    );
}

#[test]
fn pagination_pages() {
    use results::PageItem::{Ellipsis, Page};

    assert_eq!(results::page_items(1, 1), [Page(1)]);
    assert_eq!(
        results::page_items(1, 7),
        [
            Page(1),
            Page(2),
            Page(3),
            Page(4),
            Page(5),
            Page(6),
            Page(7)
        ]
    );
    assert_eq!(
        results::page_items(1, 20),
        [
            Page(1),
            Page(2),
            Page(3),
            Page(4),
            Page(5),
            Page(6),
            Ellipsis,
            Page(20)
        ]
    );
    assert_eq!(
        results::page_items(10, 20),
        [
            Page(1),
            Ellipsis,
            Page(8),
            Page(9),
            Page(10),
            Page(11),
            Page(12),
            Ellipsis,
            Page(20)
        ]
    );
    assert_eq!(
        results::page_items(20, 20),
        [
            Page(1),
            Ellipsis,
            Page(15),
            Page(16),
            Page(17),
            Page(18),
            Page(19),
            Page(20)
        ]
    );

    // 31 results at 25 a page: two pages, the first shown.
    let mut app = general();
    let mut state = search::State::default();
    submit(&mut app, &mut state, "release");
    answer(
        &mut app,
        SearchResponse::Results(serde_json::from_str(SEARCH_RESULTS).expect("fixture")),
    );
    let panel = results::model(&app);
    assert_eq!(panel.title, "31 results");
    let results::Body::Results { page, pages, .. } = &panel.body else {
        panic!("results, not {:?}", panel.body);
    };
    assert_eq!((*page, pages.clone()), (1, vec![Page(1), Page(2)]));

    let actions = search::update(&mut state, Message::Page(2), &app);
    same(&actions, &[UserAction::Search(SearchAction::Page(2))]);
    // The page shown asks for nothing.
    assert!(search::update(&mut state, Message::Page(1), &app).is_empty());
}

#[test]
fn indexing_state_text() {
    let mut app = general();
    let mut state = search::State::default();
    submit(&mut app, &mut state, "release");
    assert_eq!(results::model(&app).title, "Searching");
    assert_eq!(results::model(&app).body, results::Body::Loading);

    answer(&mut app, SearchResponse::Indexing);
    let panel = results::model(&app);
    assert_eq!(panel.title, "Indexing");
    assert_eq!(
        panel.body,
        results::Body::Indexing {
            heading: "Indexing channel",
            text: "We're indexing this channel for the first time. This may take a moment. \
                   Results will appear here when ready.",
        }
    );
    assert!(!panel.show_menus, "no scope or sort button while indexing");

    // The poll asks again; this time the server has results (none).
    let poll = app
        .chat
        .search
        .poll
        .expect("the indexing poll is scheduled");
    app.apply(CoreEvent::Timer(poll));
    answer(&mut app, SearchResponse::Results(results_with(&[], 0, 1)));
    assert_eq!(
        results::model(&app).body,
        results::Body::Empty {
            heading: "No results",
            text: "Try a different search query.",
        }
    );
}

/// ↓ and ↑ step through the popout's rows, wrapping, and Enter picks the row they are on
/// instead of searching (`useMessageSearchAutocomplete.ts`, #395).
#[test]
fn suggestion_keys() {
    let mut app = general();
    let mut state = search::State::default();
    let actions = search::update(&mut state, Message::Edit(String::new()), &app);
    apply(&mut app, actions);
    let rows: Vec<String> = suggestions::flat(&suggestions::model(&app, ""))
        .into_iter()
        .map(|item| item.label.clone())
        .collect();
    assert!(rows.len() > 2);
    assert_eq!(state.selected, None);
    // ↑ first goes to the last row; ↓ from it wraps to the first.
    let _ = search::update(&mut state, Message::Step(false), &app);
    assert_eq!(state.selected, Some(rows.len() - 1));
    let _ = search::update(&mut state, Message::Step(true), &app);
    assert_eq!(state.selected, Some(0));
    let _ = search::update(&mut state, Message::Step(true), &app);
    assert_eq!(state.selected, Some(1));
    // Enter picks it: "in:" goes into the text.
    let actions = search::update(&mut state, Message::Submit, &app);
    same(
        &actions,
        &[UserAction::Search(SearchAction::Edit(rows[1].clone()))],
    );
    assert_eq!(state.selected, None);
    // Typing forgets the row.
    let _ = search::update(&mut state, Message::Step(true), &app);
    let _ = search::update(&mut state, Message::Edit("release".to_owned()), &app);
    assert_eq!(state.selected, None);
}

/// The bar's magnifying glass shows the scope's badge and opens the scope menu (#395): the
/// menu closes the suggestions, a choice tells the store and closes it.
#[test]
fn bar_scope_menu() {
    use flaxative_core::chat::SearchScope;
    let mut app = general();
    let mut state = search::State::default();
    let scope = search::bar::scope(&app, false).expect("a scope in a community");
    assert_eq!(scope.label, "Current community");
    assert_eq!(
        search::bar::scope_tooltip(scope.label),
        "Search scope: Current community"
    );
    let actions = search::update(&mut state, Message::Edit("from".to_owned()), &app);
    apply(&mut app, actions);
    assert!(state.suggesting);
    let actions = search::update(&mut state, Message::OpenMenu(search::Menu::BarScope), &app);
    assert!(actions.is_empty());
    assert_eq!(state.menu, Some(search::Menu::BarScope));
    assert!(!state.suggesting);
    let actions = search::update(&mut state, Message::Scope(SearchScope::AllGuilds), &app);
    same(
        &actions,
        &[UserAction::Search(SearchAction::Scope(
            SearchScope::AllGuilds,
        ))],
    );
    assert_eq!(state.menu, None);
    apply(&mut app, actions);
    let scope = search::bar::scope(&app, false).expect("a scope");
    assert_eq!(scope.label, "All communities");
    // Again: the menu closes.
    search::update(&mut state, Message::OpenMenu(search::Menu::BarScope), &app);
    search::update(&mut state, Message::OpenMenu(search::Menu::BarScope), &app);
    assert_eq!(state.menu, None);
}

/// "Clear" in the recent searches' header forgets the community's recent searches (#395).
#[test]
fn recent_searches_clear() {
    let mut app = general();
    let mut state = search::State::default();
    submit(&mut app, &mut state, "release notes");
    let recent = |app: &App| {
        suggestions::model(app, "")
            .into_iter()
            .any(|section| section.kind == SuggestionKind::Recent)
    };
    assert!(recent(&app));
    assert_eq!(suggestions::CLEAR, "Clear");
    let actions = search::update(&mut state, Message::ClearRecent, &app);
    same(&actions, &[UserAction::Search(SearchAction::ClearRecent)]);
    apply(&mut app, actions);
    assert!(!recent(&app));
    assert!(app.chat.search.recent.is_empty());
}

/// The pagination's "…" becomes a page-number field (`Pagination.tsx` `activeEllipsis`,
/// #395): Enter on a page goes there, nothing typed or a page out of range only closes it.
#[test]
fn pagination_ellipsis_jumps() {
    let mut app = general();
    let mut state = search::State::default();
    submit(&mut app, &mut state, "release");
    // 500 results at 25 a page: twenty pages, "…" before the last.
    answer(&mut app, SearchResponse::Results(results_with(&[], 500, 1)));
    let model = flaxative_core::selectors::search_results(&app);
    assert_eq!((model.page, model.pages), (1, 20));
    // Slot 6 is "…" ([1, 2, 3, 4, 5, 6, …, 20]); slot 0 a page, which opens nothing.
    assert!(search::update(&mut state, Message::OpenJump(0), &app).is_empty());
    assert_eq!(state.jump, None);
    search::update(&mut state, Message::OpenJump(6), &app);
    assert_eq!(state.jump.map(|jump| jump.slot), Some(6));
    assert!(state.take_focus());
    assert!(!state.take_focus());
    // Out of range: closed, nothing asked.
    assert!(search::update(&mut state, Message::JumpTo(Some(21)), &app).is_empty());
    assert_eq!(state.jump, None);
    search::update(&mut state, Message::OpenJump(6), &app);
    let actions = search::update(&mut state, Message::JumpTo(Some(12)), &app);
    same(&actions, &[UserAction::Search(SearchAction::Page(12))]);
    assert_eq!(state.jump, None);
}

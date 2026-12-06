//! The GIF picker (Text chat plan, Task 28; spec §3.4, §9.5): the masonry's columns and
//! placement, the views and the way back, what a pick and a star tell the store, and the
//! skeleton after 800 ms. The store is the devserver `textchat` scenario's READY
//! (`fixtures/gateway/textchat_ready.json`) with the GIF fixtures (`fixtures/rest/gifs_*.json`)
//! driven through `App::apply`.
//!
//! Nothing here builds a renderer, so this binary runs on every CI runner; the picker's
//! pictures are the `gif_picker_*` screenshot tests.

use std::time::Duration;

use flaxative_core::chat::{GifRef, GifView};
use flaxative_core::selectors::gif_picker;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, TimerId, UserAction};
use flaxative_ui::screens::main::expressions::gifs::{self, CategoryKind, Item};
use flaxative_ui::screens::main::expressions::{Message, State, Tab};
use fluxer_proto::models::{Gif, GifFeatured};
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::keyboard::Modifiers;
use secrecy::SecretString;
use serde_json::Value;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");
const GIFS_FEATURED: &str = include_str!("../../../fixtures/rest/gifs_featured.json");
const GIFS_SEARCH: &str = include_str!("../../../fixtures/rest/gifs_search.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

/// Logged in with the textchat READY, #general open, the featured GIFs fetched.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app.apply(CoreEvent::User(UserAction::OpenGifView(GifView::Default)));
    let featured: GifFeatured = serde_json::from_str(GIFS_FEATURED).expect("featured fixture");
    app.apply(CoreEvent::Api(ApiResult::GifsFeatured(Box::new(featured))));
    app
}

/// Tells the store what the picker asked for, as the shell does.
fn tell(app: &mut App, actions: Vec<UserAction>) -> Vec<Effect> {
    actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect()
}

fn send(state: &mut State, app: &mut App, message: Message) -> Vec<UserAction> {
    let actions = flaxative_ui::screens::main::expressions::update(state, message, app);
    tell(app, actions.clone());
    actions
}

/// `UserAction` has no `PartialEq`: compared by their debug forms.
#[track_caller]
fn same(actions: &[UserAction], expected: Vec<UserAction>) {
    assert_eq!(format!("{actions:?}"), format!("{expected:?}"));
}

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

#[test]
fn columns_formula() {
    // `floor((w + 8) / 208)`, at least 2, at most 8.
    assert_eq!(gifs::columns(0.0), 2);
    assert_eq!(gifs::columns(100.0), 2);
    assert_eq!(gifs::columns(415.0), 2);
    assert_eq!(gifs::columns(616.0), 3);
    assert_eq!(gifs::columns(823.0), 3);
    assert_eq!(gifs::columns(824.0), 4);
    assert_eq!(gifs::columns(1656.0), 8);
    assert_eq!(gifs::columns(10_000.0), 8);
    assert_eq!(gifs::columns(f32::NAN), 2);
}

#[test]
fn masonry_places_shortest_column() {
    // Two lanes of 200 px with an 8 px gap.
    let (tiles, height) = gifs::masonry(&[(100, 200), (100, 100), (100, 100), (0, 0)], 408.0);
    assert_eq!(tiles[0].lane, 0);
    assert_eq!(tiles[1].lane, 1);
    // Lane 1 (200 + 8) is shorter than lane 0 (400 + 8).
    assert_eq!(tiles[2].lane, 1);
    assert!((tiles[2].y - 208.0).abs() < 0.01);
    // An unknown size is a 200 px square at the lane's width; the lanes are now level, so
    // the first one takes it.
    assert_eq!(tiles[3].lane, 0);
    assert!((tiles[3].y - 408.0).abs() < 0.01);
    assert!((tiles[3].height - 200.0).abs() < 0.01);
    // Lane 0: 400 + 8 + 200; the gap under the last tile is not counted.
    assert!((height - 608.0).abs() < 0.01);
    // Three lanes at 616 px.
    let (tiles, _) = gifs::masonry(&[(1, 1); 4], 616.0);
    let lanes: Vec<usize> = tiles.iter().map(|tile| tile.lane).collect();
    assert_eq!(lanes, vec![0, 1, 2, 0]);
}

#[test]
fn views_and_back() {
    let mut app = app();
    let mut state = State::default();
    // Opening the GIFs tab starts on the default view (`ensureFeaturedLoaded`).
    let actions = send(&mut state, &mut app, Message::Shortcut(Tab::Gifs));
    assert!(state.is_open());
    assert_eq!(state.shown_tab(&app), Tab::Gifs);
    same(&actions, vec![UserAction::OpenGifView(GifView::Default)]);

    // Default: Favorites, Trending, then the categories.
    let model = gif_picker(&app);
    let items = gifs::items(&app, &model, 2);
    let kinds: Vec<CategoryKind> = items
        .iter()
        .filter_map(|item| match item {
            Item::Category { kind, .. } => Some(kind.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            CategoryKind::Favorites,
            CategoryKind::Trending,
            CategoryKind::Term("happy".to_owned()),
            CategoryKind::Term("sad".to_owned()),
        ]
    );
    let titles: Vec<&str> = items
        .iter()
        .filter_map(|item| match item {
            Item::Category { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(titles, vec!["Favorites", "Trending GIFs", "happy", "sad"]);
    assert_eq!(gifs::title(&model.view), None);
    assert_eq!(gifs::search_placeholder(&model), "Search Klipy");

    // A category's tile searches its term; its header has a way back.
    let actions = send(
        &mut state,
        &mut app,
        Message::Gifs(gifs::Message::Open(CategoryKind::Term("happy".to_owned()))),
    );
    same(
        &actions,
        vec![UserAction::OpenGifView(GifView::Category(
            "happy".to_owned(),
        ))],
    );
    assert_eq!(gif_picker(&app).query, "happy");
    assert_eq!(gifs::title(&gif_picker(&app).view), Some("GIFs"));
    let actions = send(&mut state, &mut app, Message::Gifs(gifs::Message::Back));
    same(&actions, vec![UserAction::OpenGifView(GifView::Default)]);
    assert!(gif_picker(&app).query.is_empty());

    // Trending and its title.
    send(
        &mut state,
        &mut app,
        Message::Gifs(gifs::Message::Open(CategoryKind::Trending)),
    );
    assert_eq!(gif_picker(&app).view, GifView::Trending);
    assert_eq!(gifs::title(&GifView::Trending), Some("Trending GIFs"));
    send(&mut state, &mut app, Message::Gifs(gifs::Message::Back));

    // Favorites; empty, it says so.
    send(
        &mut state,
        &mut app,
        Message::Gifs(gifs::Message::Open(CategoryKind::Favorites)),
    );
    assert_eq!(gif_picker(&app).view, GifView::Favorites);
    assert_eq!(gifs::title(&GifView::Favorites), Some("Favorite GIFs"));
    assert!(gifs::items(&app, &gif_picker(&app), 2).is_empty());
    send(&mut state, &mut app, Message::Gifs(gifs::Message::Back));

    // A search typed in the default view goes to the store; the suggestions fill it in.
    let actions = send(
        &mut state,
        &mut app,
        Message::Gifs(gifs::Message::Query("cat".to_owned())),
    );
    same(&actions, vec![UserAction::GifSearch("cat".to_owned())]);
    let actions = send(
        &mut state,
        &mut app,
        Message::Gifs(gifs::Message::Query(String::new())),
    );
    same(&actions, vec![UserAction::GifSearch(String::new())]);

    // Leaving and coming back to the tab starts on the default view again.
    send(&mut state, &mut app, Message::Tab(Tab::Emojis));
    let actions = send(&mut state, &mut app, Message::Tab(Tab::Gifs));
    same(&actions, vec![UserAction::OpenGifView(GifView::Default)]);
}

#[test]
fn pick_emits_with_shift() {
    let mut app = app();
    let mut state = State::default();
    send(&mut state, &mut app, Message::Shortcut(Tab::Gifs));
    let gif_id = "8812".to_owned();

    // Shift held: the URL goes into the draft and the picker stays open.
    send(&mut state, &mut app, Message::Modifiers(Modifiers::SHIFT));
    let actions = send(
        &mut state,
        &mut app,
        Message::Gifs(gifs::Message::Pick(gif_id.clone())),
    );
    same(
        &actions,
        vec![UserAction::PickGif {
            channel_id: GENERAL,
            gif_id: gif_id.clone(),
            shift: true,
        }],
    );
    assert!(state.is_open());

    // Without Shift it closes.
    send(&mut state, &mut app, Message::Modifiers(Modifiers::empty()));
    let actions = send(
        &mut state,
        &mut app,
        Message::Gifs(gifs::Message::Pick(gif_id.clone())),
    );
    same(
        &actions,
        vec![UserAction::PickGif {
            channel_id: GENERAL,
            gif_id,
            shift: false,
        }],
    );
    assert!(!state.is_open());
}

fn first_gif(items: &[Item]) -> (String, GifRef) {
    items
        .iter()
        .find_map(|item| match item {
            Item::Gif { pick, gif, .. } => Some((pick.clone(), gif.clone())),
            _ => None,
        })
        .expect("a GIF tile")
}

#[test]
fn star_toggles_favorite() {
    let mut app = app();
    let mut state = State::default();
    send(&mut state, &mut app, Message::Shortcut(Tab::Gifs));
    send(
        &mut state,
        &mut app,
        Message::Gifs(gifs::Message::Open(CategoryKind::Term("happy".to_owned()))),
    );
    let results: Vec<Gif> = serde_json::from_str(GIFS_SEARCH).expect("gifs_search fixture");
    app.apply(CoreEvent::Api(ApiResult::GifSearchResults {
        query: "happy".to_owned(),
        gifs: results.clone(),
    }));
    let items = gifs::items(&app, &gif_picker(&app), 2);
    assert_eq!(items.len(), results.len());
    let (pick, gif) = first_gif(&items);
    assert_eq!(pick, results[0].id);
    assert_eq!(gif.url, results[0].url);
    assert!(matches!(
        items[0],
        Item::Gif {
            favorited: false,
            ..
        }
    ));

    // The star adds it to the favourites…
    let actions = send(
        &mut state,
        &mut app,
        Message::Gifs(gifs::Message::ToggleFavorite(gif.clone())),
    );
    same(&actions, vec![UserAction::ToggleFavoriteGif(gif.clone())]);
    let items = gifs::items(&app, &gif_picker(&app), 2);
    assert!(matches!(
        items[0],
        Item::Gif {
            favorited: true,
            ..
        }
    ));
    // …which list it (newest first), picked by its URL…
    send(&mut state, &mut app, Message::Gifs(gifs::Message::Back));
    send(
        &mut state,
        &mut app,
        Message::Gifs(gifs::Message::Open(CategoryKind::Favorites)),
    );
    let favorites = gifs::items(&app, &gif_picker(&app), 2);
    assert_eq!(favorites.len(), 1);
    let (pick, _) = first_gif(&favorites);
    assert_eq!(pick, gif.url);
    assert!(matches!(
        favorites[0],
        Item::Gif {
            favorited: true,
            ..
        }
    ));
    // …and the star again takes it out.
    send(
        &mut state,
        &mut app,
        Message::Gifs(gifs::Message::ToggleFavorite(gif)),
    );
    assert!(gifs::items(&app, &gif_picker(&app), 2).is_empty());
}

#[test]
fn skeleton_after_800ms() {
    let mut app = app();
    let mut state = State::default();
    send(&mut state, &mut app, Message::Shortcut(Tab::Gifs));
    let actions = flaxative_ui::screens::main::expressions::update(
        &mut state,
        Message::Gifs(gifs::Message::Open(CategoryKind::Term("sad".to_owned()))),
        &app,
    );
    let effects = tell(&mut app, actions);
    let skeleton = timers(&effects);
    assert_eq!(skeleton.len(), 1);
    assert_eq!(skeleton[0].1, Duration::from_millis(800));

    // Before 800 ms: nothing yet, and no "No search results" either.
    let model = gif_picker(&app);
    assert!(gifs::items(&app, &model, 3).is_empty());
    assert_eq!(gifs::body(&app, &model), gifs::Body::Grid);

    // After: `max(columns × 3, 12)` skeleton tiles.
    app.apply(CoreEvent::Timer(skeleton[0].0));
    let model = gif_picker(&app);
    let items = gifs::items(&app, &model, 3);
    assert_eq!(items.len(), 12);
    assert!(items.iter().all(|item| matches!(item, Item::Skeleton)));
    assert_eq!(gifs::items(&app, &model, 5).len(), 15);

    // The answer replaces them; an empty answer says so.
    app.apply(CoreEvent::Api(ApiResult::GifSearchResults {
        query: "sad".to_owned(),
        gifs: Vec::new(),
    }));
    let model = gif_picker(&app);
    assert!(gifs::items(&app, &model, 3).is_empty());
    assert_eq!(gifs::body(&app, &model), gifs::Body::NoResults);
}

#[test]
fn previews_are_the_tiny_webp_of_visible_tiles() {
    let mut app = app();
    let mut state = State::default();
    send(&mut state, &mut app, Message::Shortcut(Tab::Gifs));
    let wanted = flaxative_ui::screens::main::expressions::wanted_animated(&app, &state);
    // The Trending tile's preview (the first featured GIF) and the "happy" tile's; "sad"
    // has no GIF and its `proxy_src` is a still picture.
    let urls: Vec<&str> = wanted.iter().map(Url::as_str).collect();
    assert!(urls.contains(&"https://media.example.invalid/external/8812/cat-wave-tiny.webp"));
    assert!(urls.contains(&"https://media.example.invalid/external/8814/happy-dance-tiny.webp"));
    assert!(urls.iter().all(|url| !url.ends_with(".mp4")));
    // Closed, nothing plays.
    send(&mut state, &mut app, Message::Close);
    assert!(flaxative_ui::screens::main::expressions::wanted_animated(&app, &state).is_empty());
}

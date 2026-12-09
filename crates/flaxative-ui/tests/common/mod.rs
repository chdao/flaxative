//! What the message tests share: the fixtures and a logged-in `App` with #general open.
//! `message_list.rs` (the pure rules) and `message_view.rs` (the real widgets, laid out with
//! the software renderer) each use part of this module.
#![allow(dead_code)]

pub mod cosmetics;
pub mod dailyuse;
pub mod flags;
pub mod members;
pub mod name_fonts;
pub mod personal;
pub mod presets;
pub mod unread_counts;

use flaxative_core::persist::LocalSettings;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, PersistResult, UserAction};
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

pub const WELL_KNOWN: &str = include_str!("../../../../fixtures/rest/well_known.json");
pub const LOGIN_OK: &str = include_str!("../../../../fixtures/rest/login_ok.json");
pub const READY: &str = include_str!("../../../../fixtures/gateway/ready.json");
pub const TYPING_START: &str = include_str!("../../../../fixtures/gateway/typing_start.json");

pub const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
pub const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The voice channel of the fixture guild.
pub const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The logged-in user of the fixtures.
pub const CHARLIE: u64 = 1_554_240_000_000_000_001;
pub const ADA: u64 = 1_554_240_000_000_000_002;
pub const BOB: u64 = 1_554_240_000_000_000_003;
/// Ids for messages newer than anything in the fixtures.
pub const NEW: u64 = 1_554_260_000_000_000_000;

pub fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

pub fn user(app: &mut App, action: UserAction) {
    app.apply(CoreEvent::User(action));
}

pub fn message(id: u64, author: u64, timestamp: &str, content: &str) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {
            "id": author.to_string(),
            "username": format!("user{author}"),
            "discriminator": "0000",
        },
        "type": 0,
        "content": content,
        "timestamp": timestamp,
    }))
    .expect("message")
}

/// A client of `apps`, under the keys 1 to n in that order (the rail order), with the
/// `front`th in front: what the runtime publishes for a client with these accounts. The
/// machine is the front account's.
pub fn client_with(apps: Vec<App>, front: usize) -> flaxative_core::ClientSnapshot {
    use flaxative_core::AccountKey;
    use std::sync::Arc;
    let accounts: Vec<(AccountKey, Arc<App>)> = apps
        .into_iter()
        .enumerate()
        .map(|(index, app)| {
            let n = u32::try_from(index + 1).expect("a few accounts");
            (AccountKey::from_stored(n).expect("a key"), Arc::new(app))
        })
        .collect();
    let (front_key, front_app) = accounts.get(front).expect("the front account is listed");
    flaxative_core::ClientSnapshot::from_parts(
        Arc::clone(&front_app.machine),
        accounts.clone(),
        Some(*front_key),
        None,
    )
    .expect("the snapshot has an account")
}

/// The devserver's second world (`fixtures/worlds/second`): logged in as otto on another
/// instance, the "Elsewhere" community open on #lobby with its history. Its guild and #lobby
/// have the ids of the first world's guild and #general ([`GUILD`], [`GENERAL`]), under
/// other names, so state that leaks from one account to the other shows.
pub fn second_world_app() -> App {
    second_world_app_with(Vec::new())
}

/// [`second_world_app`] with `more` in #lobby's history besides the fixture's (oldest first).
pub fn second_world_app_with(more: Vec<Message>) -> App {
    const WELL_KNOWN: &str = include_str!("../../../../fixtures/worlds/second/well_known.json");
    const LOGIN_OK: &str = include_str!("../../../../fixtures/worlds/second/login_ok.json");
    const READY: &str = include_str!("../../../../fixtures/worlds/second/ready.json");
    const LOBBY: &str = include_str!("../../../../fixtures/worlds/second/messages/lobby.json");
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://elsewhere.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "otto".to_owned(),
            password: SecretString::from("otto"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let lobby: Value = serde_json::from_str(LOBBY).expect("the lobby fixture");
    let mut items: Vec<Message> =
        serde_json::from_value(lobby["messages"].clone()).expect("the lobby's messages");
    items.extend(more);
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        // The REST API answers newest first.
        before: None,
        items: items.into_iter().rev().collect(),
    }));
    app
}

/// Logged in as the fixture user, with #general open and its first page of history loaded.
pub fn app_with_history(history: Vec<Message>) -> App {
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    with_history(app, history)
}

/// [`app_with_history`] on a machine whose system time zone is `utc_offset_minutes` east of
/// UTC: the startup load hands the store the offset, as `flaxative-platform` reads it (#1001).
pub fn app_with_history_in_zone(utc_offset_minutes: i16, history: Vec<Message>) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    let mut settings = LocalSettings::new(uuid::Uuid::from_u128(7), "status-token".to_owned());
    settings.utc_offset_minutes = utc_offset_minutes;
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    with_history(app, history)
}

fn with_history(mut app: App, history: Vec<Message>) -> App {
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        // The REST API answers newest first.
        before: None,
        items: history.into_iter().rev().collect(),
    }));
    app
}

/// The payload of a `VOICE_STATE_UPDATE` that puts `user` into #Hangout as `connection`,
/// with nothing muted; the tests set the flags they are about.
pub fn voice_state(user: u64, connection: &str) -> Value {
    json!({
        "guild_id": GUILD.to_string(),
        "channel_id": HANGOUT.to_string(),
        "user_id": user.to_string(),
        "connection_id": connection,
        "is_mobile": false,
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
        "suppress": false,
    })
}

/// Feeds a `VOICE_STATE_UPDATE` with this payload to the store.
pub fn voice_update(app: &mut App, state: Value) {
    let event = GatewayEvent::from_dispatch("VOICE_STATE_UPDATE", state).expect("a voice state");
    app.apply(CoreEvent::Gateway(event));
}

/// The DM with ada of the READY fixture.
pub const DM_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);

/// Feeds a `CALL_CREATE` for the DM with ada to the store: `in_call` are in the call,
/// `ringing` are being rung.
pub fn call_create(app: &mut App, in_call: &[u64], ringing: &[u64]) {
    let voice_states: Vec<Value> = in_call
        .iter()
        .map(|user| {
            json!({
                "user_id": user.to_string(),
                "channel_id": DM_ADA.to_string(),
                "self_mute": false,
                "self_deaf": false,
                "self_video": false,
                "self_stream": false,
            })
        })
        .collect();
    let ringing: Vec<String> = ringing.iter().map(ToString::to_string).collect();
    let data = json!({
        "channel_id": DM_ADA.to_string(),
        "message_id": NEW.to_string(),
        "region": "default",
        "ringing": ringing,
        "voice_states": voice_states,
    });
    let event = GatewayEvent::from_dispatch("CALL_CREATE", data).expect("a call");
    app.apply(CoreEvent::Gateway(event));
}

/// Puts the pictures of every image the main screen of `app` wants into `local.media`, as
/// the devserver would serve them (`fluxer_devserver::images`): what the screen looks like
/// once its images have loaded.
pub fn load_fixture_images(app: &App, local: &mut flaxative_ui::Local) {
    use flaxative_ui::images::{Frame, LoadedImage};
    use flaxative_ui::screens::main;

    // The view these images are for is built next: its text measures need the bundled
    // fonts, whichever test of the binary runs first (#1511).
    flaxative_ui::testing::load_fonts();

    if !matches!(app.session.auth, flaxative_core::Auth::LoggedIn { .. }) {
        return;
    }
    let model = main::model_with(app, &local.member_list);
    let (still, animated) = main::media::wanted(&model, app, local);
    for url in still.into_iter().chain(animated) {
        let Some(path) = url.path().strip_prefix("/media/") else {
            continue;
        };
        let animate = url
            .query_pairs()
            .find(|(key, _)| key == "animated")
            .map(|(_, value)| value == "true");
        let Some(frames) = fluxer_devserver::images::asset_frames(path, animate) else {
            continue;
        };
        let image = if frames.len() > 1 {
            LoadedImage::Animated(
                frames
                    .into_iter()
                    .map(|image| Frame {
                        image,
                        delay: std::time::Duration::from_millis(u64::from(
                            fluxer_devserver::images::FRAME_DELAY_MS,
                        )),
                    })
                    .collect(),
            )
        } else {
            LoadedImage::Still(frames.into_iter().next().expect("a frame"))
        };
        local.media.images.insert(url, image);
    }
    // The member list's banners (member cosmetics), as the devserver draws them: the still
    // frame of `{media}/nameplates/{id}/{hash}.webp`, with the open Banners tab's pictures
    // (Task 31) and Moderation's blocked banners (all the stills the shell asks for), and the
    // hovered row's animation (`?animated=true`, Task 27).
    let nameplate = |url: &url::Url| {
        url.path()
            .strip_prefix("/media/nameplates/")
            .and_then(|rest| rest.split('/').next())
            .and_then(|id| id.parse::<u64>().ok())
    };
    let tab = flaxative_ui::screens::entity_settings::guild::banners::wanted(app, &local.media).0;
    for url in main::media::banners_to_request(&model, app, local)
        .0
        .into_iter()
        .chain(main::media::banners_wanted(&model, app, local))
        .chain(tab)
    {
        let Some(id) = nameplate(&url) else { continue };
        let frame = fluxer_devserver::images::nameplate_frames(Snowflake(id), false)
            .into_iter()
            .next()
            .expect("a frame");
        local.media.images.insert(url, LoadedImage::Still(frame));
    }
    if let Some(url) = main::media::banner_animation_wanted(&model, app, local)
        && let Some(id) = nameplate(&url)
    {
        let frames = fluxer_devserver::images::nameplate_frames(Snowflake(id), true)
            .into_iter()
            .map(|image| Frame {
                image,
                delay: std::time::Duration::from_millis(u64::from(
                    fluxer_devserver::images::NAMEPLATE_FRAME_DELAY_MS,
                )),
            })
            .collect();
        local
            .media
            .images
            .insert(url, LoadedImage::Animated(frames));
    }
    // The game pictures the screen shows (game icons client plan Tasks 6 and 7; the covers
    // of #1523), as the devserver serves them: its made-up 32×32 fixture icons and 128×128
    // cover picture, by hash (the proxy never answers more than it stores, whatever `size`
    // asks). The broken cover ([`BROKEN_COVER_HASH`]) fails as its file does on the
    // devserver (a 500), so the screen asks for the icon next; any other picture not in the
    // table is left out: its tile shows the glyph, as a load that has not finished.
    for _ in 0..3 {
        for url in main::media::game_icons_wanted(&model, app, local) {
            if local.media.images.state(&url) != flaxative_ui::images::ImageState::Unknown {
                continue;
            }
            if let Some(picture) = game_icon_fixture(&url) {
                local.media.images.insert(url, LoadedImage::Still(picture));
            } else if url.path().ends_with(&format!("/{BROKEN_COVER_HASH}.webp")) {
                // `Local::default()`'s images have no loader, so a request would start
                // nothing: the failure is recorded directly, as the loader would answer.
                local
                    .media
                    .images
                    .insert_failure(url, flaxative_ui::images::ImageError("HTTP 500".to_owned()));
            }
        }
    }
}

/// The devserver's fixture picture of a game picture URL (`{media}/game-icons/steam/
/// <hash>.webp`): "Example Quest"'s blue Q (app 1000001) and its cover picture (#1523, a
/// large Q on blue), "Example Racer"'s red R (1000002) and "Example Glider"'s teal G
/// (1000009), drawn as `fixtures/game-icons/*.webp` are (lossless).
pub fn game_icon_fixture(url: &Url) -> Option<image::RgbaImage> {
    use fluxer_devserver::images::{GLIDER_RGB, QUEST_RGB, game_cover_picture, game_icon_picture};
    let hash = url
        .path()
        .rsplit_once("/game-icons/steam/")?
        .1
        .strip_suffix(".webp")?;
    Some(match hash {
        QUEST_ICON_HASH => game_icon_picture('Q', QUEST_RGB),
        RACER_ICON_HASH => game_icon_picture('R', [0xef, 0x44, 0x44]),
        GLIDER_ICON_HASH => game_icon_picture('G', GLIDER_RGB),
        QUEST_COVER_HASH => game_cover_picture('Q', QUEST_RGB),
        _ => return None,
    })
}

/// The fixture icons' hashes (`crates/fluxer-devserver/src/game_icons.rs`).
pub const QUEST_ICON_HASH: &str = "3f9c0a7d12e4b8a6";
pub const RACER_ICON_HASH: &str = "5b2e81c4d09f3a77";
pub const GLIDER_ICON_HASH: &str = "4c8e2a6f0b1d3957";
/// "Example Quest"'s cover picture (#1523).
pub const QUEST_COVER_HASH: &str = "6a1e5c3b9d07f24e";
/// "Example Glider"'s cover picture, whose file always fails (#1523).
pub const BROKEN_COVER_HASH: &str = "d2b0f8e6a4c13579";

/// The READY of the devserver's `textchat` scenario (`fixtures/scenarios/textchat.toml`).
pub const TEXTCHAT_READY: &str = include_str!("../../../../fixtures/gateway/textchat_ready.json");
/// The group DM "Weekend plans" of the `textchat` READY (ada, grace; the user owns it).
pub const GROUP_DM: Snowflake = Snowflake(1_554_246_065_299_914_760);

/// Logged in to the `textchat` scenario's READY with the DM list open; with `cap`, the
/// instance's group DM cap (`max_group_dm_recipients`).
pub fn textchat_app(cap: Option<u32>) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    let mut discovery: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    if let Some(cap) = cap {
        discovery["limits"]["rules"][0]["overrides"]["max_group_dm_recipients"] = json!(cap);
    }
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(discovery).expect("well_known"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let mut ready: Value = serde_json::from_str(TEXTCHAT_READY).expect("textchat READY");
    ready["t"] = json!("READY");
    app.apply(CoreEvent::Gateway(dispatch(&ready.to_string())));
    user(&mut app, UserAction::SelectGuild(None));
    app
}

/// Turns on custom entrance sounds for the logged-in instance: its limits gain a rule that
/// sets `feature_voice_entrance_sounds` (the fixture instance leaves them off).
pub fn enable_entrance_sounds(app: &mut App) {
    let mut doc: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    doc["limits"]["rules"]
        .as_array_mut()
        .expect("rules")
        .push(json!({"id": "entrance", "overrides": {"feature_voice_entrance_sounds": 1}}));
    app.session.limits = Some(Box::new(
        serde_json::from_value(doc["limits"].clone()).expect("limits"),
    ));
}

/// The entrance-sound library of `fixtures/rest/entrance_sounds.json` (ta-da, selected
/// globally and for Forked), with `fixtures/rest/entrance_sound_created.json` (Door) added
/// when `with_door`, as the server lists them.
pub fn entrance_library(with_door: bool) -> Value {
    let mut library: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/rest/entrance_sounds.json"
    ))
    .expect("entrance_sounds fixture");
    if with_door {
        let door: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/rest/entrance_sound_created.json"
        ))
        .expect("entrance_sound_created fixture");
        library["sounds"].as_array_mut().expect("sounds").push(door);
    }
    library
}

/// Asks the store for the entrance-sound library and answers with `library`.
pub fn load_entrance_library(app: &mut App, library: Value) {
    user(app, UserAction::LoadEntranceSounds);
    app.apply(CoreEvent::Api(ApiResult::EntranceSounds(
        serde_json::from_value(library).expect("an entrance-sound library"),
    )));
}

/// Puts the Twemoji SVGs and still custom emoji the main screen of `app` wants into
/// `local.media`, as the devserver draws them (`fluxer_devserver::images`). Apart from
/// [`load_fixture_images`], whose goldens were made without them.
pub fn load_emoji_images(app: &App, local: &mut flaxative_ui::Local) {
    use flaxative_ui::images::LoadedImage;
    use flaxative_ui::screens::main;

    if !matches!(app.session.auth, flaxative_core::Auth::LoggedIn { .. }) {
        return;
    }
    let model = main::model_with(app, &local.member_list);
    let (still, _) = main::media::wanted(&model, app, local);
    for url in still {
        let segments: Vec<&str> = url.path().trim_start_matches('/').split('/').collect();
        let image = match segments.as_slice() {
            ["emoji", file] => file
                .strip_suffix(".svg")
                .and_then(fluxer_devserver::images::twemoji_svg)
                .map(|svg| LoadedImage::Svg(svg.into_bytes().into())),
            ["media", "emojis", file] => file.strip_suffix(".webp").map(|id| {
                let frames = fluxer_devserver::images::frames(
                    fluxer_devserver::images::Kind::Emoji,
                    id,
                    false,
                );
                LoadedImage::Still(frames.into_iter().next().expect("a frame"))
            }),
            _ => None,
        };
        if let Some(image) = image {
            local.media.images.insert(url, image);
        }
    }
}

/// The `textchat` scenario's forum "ideas" (Text chat 45): list layout, four tags, 👍 as
/// its default reaction, the topic as its guidelines.
pub const IDEAS: Snowflake = Snowflake(1_554_245_923_565_993_991);
/// Its media channel "gallery".
pub const GALLERY: Snowflake = Snowflake(1_554_245_923_565_993_992);

/// The posts of `fixtures/textchat/{file}.json` (the devserver's): `(active, archived,
/// starters)`.
fn forum_posts(file: &str) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let text = match file {
        "media_posts" => include_str!("../../../../fixtures/textchat/media_posts.json"),
        _ => include_str!("../../../../fixtures/textchat/forum_posts.json"),
    };
    let posts: Value = serde_json::from_str(text).expect("the forum posts fixture");
    let threads = posts["threads"].as_array().expect("threads").clone();
    let (archived, active): (Vec<Value>, Vec<Value>) = threads
        .into_iter()
        .partition(|thread| thread["thread_metadata"]["archived"] == json!(true));
    let ids: Vec<Value> = active
        .iter()
        .chain(&archived)
        .map(|thread| thread["id"].clone())
        .collect();
    let starters = posts["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|message| ids.contains(&message["id"]))
        .cloned()
        .collect();
    (active, archived, starters)
}

/// The `textchat` scenario logged in with `forum` open (`IDEAS` or `GALLERY`) under the
/// default "Active" filter (#780): the devserver's active posts arrive as `THREAD_CREATE`s,
/// no archived page is asked for, and every card's post data is in.
pub fn forum_app(forum: Snowflake) -> App {
    forum_app_filtered(forum, flaxative_core::chat::ArchivedFilter::Active)
}

/// [`forum_app`] with the archived-post `filter` chosen (#780): under "Archived" and "All"
/// the first archived page answers the list's search.
pub fn forum_app_filtered(forum: Snowflake, filter: flaxative_core::chat::ArchivedFilter) -> App {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    let file = if forum == GALLERY {
        "media_posts"
    } else {
        "forum_posts"
    };
    let (active, archived, starters) = forum_posts(file);
    for thread in &active {
        let frame = json!({"op": 0, "t": "THREAD_CREATE", "s": 1, "d": thread});
        app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    }
    let mut effects = app.apply(CoreEvent::User(UserAction::SelectChannel(forum)));
    effects.extend(app.apply(CoreEvent::User(UserAction::Forum(
        flaxative_core::chat::ForumAction::SetArchivedFilter(filter),
    ))));
    for effect in effects {
        if let flaxative_core::Effect::Api {
            req: flaxative_core::ApiRequest::SearchThreads { channel_id, query },
            ..
        } = effect
        {
            let response = serde_json::from_value(json!({
                "threads": archived,
                "members": [],
                "has_more": false,
                "total_results": archived.len(),
            }))
            .expect("a search answer");
            app.apply(CoreEvent::Api(ApiResult::ThreadSearch {
                channel_id,
                query,
                response,
            }));
        }
    }
    post_data(&mut app, forum, &starters);
    app
}

/// The post data of `starters` (each a post's first message), as `POST /post-data` answers.
pub fn post_data(app: &mut App, forum: Snowflake, starters: &[Value]) {
    let mut threads = serde_json::Map::new();
    for starter in starters {
        let id = starter["id"].as_str().expect("an id").to_owned();
        threads.insert(id, json!({"owner": null, "first_message": starter}));
    }
    let data = serde_json::from_value(json!({ "threads": threads })).expect("post data");
    app.apply(CoreEvent::Api(ApiResult::PostData {
        forum_id: forum,
        data,
    }));
}

/// The READY of the devserver's `dailyuse` scenario (`fixtures/scenarios/dailyuse.toml`):
/// ada, grace and linus friends, hedy an incoming request, nova an outgoing one, mallory
/// blocked.
pub const DAILYUSE_READY: &str = include_str!("../../../../fixtures/gateway/dailyuse_ready.json");
/// The users of the `dailyuse` READY's relationships.
pub const GRACE: u64 = 1_554_240_000_000_000_004;
pub const HEDY: u64 = 1_554_240_000_000_000_005;
pub const MALLORY: u64 = 1_554_240_000_000_000_006;
pub const LINUS: u64 = 1_554_240_000_000_000_007;
pub const NOVA: u64 = 1_554_240_000_000_000_008;

/// Logged in to the `dailyuse` scenario's READY with the DMs selected and no DM open: the
/// friends page.
pub fn dailyuse_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let mut ready: Value = serde_json::from_str(DAILYUSE_READY).expect("dailyuse READY");
    ready["t"] = json!("READY");
    app.apply(CoreEvent::Gateway(dispatch(&ready.to_string())));
    user(&mut app, UserAction::SelectGuild(None));
    app
}

/// "Per-channel notification sounds" and "Compact mode for the member list": active posts of
/// "ideas", on screen in the list after the pinned one.
pub const SOUNDS_POST: Snowflake = Snowflake(1_553_974_182_566_428_684);
pub const COMPACT_POST: Snowflake = Snowflake(1_553_989_282_060_828_685);

/// The reactions [`forum_app_with_reactions`] puts on starters, as the server sends them
/// (`me` is the user's own): on "Per-channel notification sounds" the forum's default 👍 with
/// three others (one the user's, one a custom emoji); on "Compact mode for the member list"
/// twenty, more than a card's line holds; none on the rest.
pub fn card_reactions() -> Vec<(Snowflake, Value)> {
    let unicode = |name: &str, count: u32, me: bool| json!({"emoji": {"id": null, "name": name}, "count": count, "me": me});
    let mut many = vec![
        unicode("❤️", 12, false),
        unicode("😂", 7, false),
        unicode("👀", 6, true),
        unicode("🔥", 4, false),
        unicode("✅", 3, false),
        unicode("💯", 2, false),
        unicode("🙏", 2, false),
    ];
    many.extend(
        [
            "🤔", "💡", "🐛", "⭐", "🙌", "👏", "🌈", "🍕", "🎯", "🧪", "📌", "🛠️", "🦀",
        ]
        .into_iter()
        .map(|name| unicode(name, 1, false)),
    );
    vec![
        (
            SOUNDS_POST,
            json!([
                unicode("👍", 4, false),
                unicode("🎉", 5, true),
                {"emoji": {"id": "1554247000000000001", "name": "blobwave"}, "count": 3},
                unicode("🚀", 1, false),
            ]),
        ),
        (COMPACT_POST, Value::Array(many)),
    ]
}

/// [`forum_app`] where some posts' starters have reactions ([`card_reactions`]), as the post
/// data brings them (#620).
pub fn forum_app_with_reactions(forum: Snowflake) -> App {
    let mut app = forum_app(forum);
    let starters: Vec<Value> = card_reactions()
        .into_iter()
        .filter_map(|(post, reactions)| {
            let starter = app.chat.forums.first_messages.get(&post)?.as_ref()?;
            let mut starter = serde_json::to_value(starter).expect("a message");
            starter["reactions"] = reactions;
            Some(starter)
        })
        .collect();
    post_data(&mut app, forum, &starters);
    app
}

// Settings plan Task 19: the DM list with message previews.

/// A made-up DM with hedy (a user of the `textchat` READY), added by a `CHANNEL_CREATE`.
pub const DM_HEDY: Snowflake = Snowflake(1_554_246_065_299_914_770);

/// The user `id` of the `textchat` READY (its `users`, or the logged-in user), as a message
/// author.
fn textchat_user(id: u64) -> Value {
    let ready: Value = serde_json::from_str(TEXTCHAT_READY).expect("textchat READY");
    let ready = &ready["d"];
    let id = id.to_string();
    std::iter::once(&ready["user"])
        .chain(ready["users"].as_array().expect("users"))
        .find(|user| user["id"] == json!(id))
        .cloned()
        .expect("a user of the READY")
}

/// A message of `author` (a user id of the `textchat` READY) in `channel` at `id`.
pub fn dm_message(channel: Snowflake, id: u64, author: u64, content: &str) -> Value {
    json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": textchat_user(author),
        "type": 0,
        "content": content,
        "timestamp": "2026-11-11T14:00:00Z",
    })
}

/// The `textchat` scenario's DM list (DMs open) with the messages a preview shows: the DM
/// with ada read, its last message the user's ("See you at the meetup." over two lines);
/// a DM with hedy, unread, her last message "Did the new build land?"; the group "Weekend
/// plans", which has no preview. The DM with ada is open.
pub fn dm_previews_app() -> App {
    let mut app = textchat_app(None);
    let channel = json!({
        "id": DM_HEDY.to_string(),
        "type": 1,
        "recipients": [textchat_user(HEDY)],
        "last_message_id": null,
    });
    let create = GatewayEvent::from_dispatch("CHANNEL_CREATE", channel).expect("a DM");
    app.apply(CoreEvent::Gateway(create));
    // Hedy's DM opened once, its history loaded.
    user(&mut app, UserAction::SelectChannel(DM_HEDY));
    let old: Message = serde_json::from_value(dm_message(
        DM_HEDY,
        1_554_260_000_000_000_100,
        HEDY,
        "Morning!",
    ))
    .expect("a message");
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: DM_HEDY,
        before: None,
        items: vec![old],
    }));
    // Ada's DM open, its history loaded: its last message is the user's.
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    let history: Vec<Message> = [
        (1_554_259_814_668_828_000, ADA, "Are you coming tonight?"),
        (
            1_554_259_814_668_828_672,
            CHARLIE,
            "See you at the meetup.\nI'll bring the stickers.",
        ),
    ]
    .into_iter()
    .map(|(id, author, content)| {
        serde_json::from_value(dm_message(DM_ADA, id, author, content)).expect("a message")
    })
    .collect();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: DM_ADA,
        before: None,
        items: history.into_iter().rev().collect(),
    }));
    // Hedy writes again while ada's DM is open: her DM is unread.
    let new = json!({"t": "MESSAGE_CREATE", "op": 0, "d": dm_message(
        DM_HEDY,
        1_554_261_000_000_000_000,
        HEDY,
        "Did the **new build** land?",
    )});
    app.apply(CoreEvent::Gateway(dispatch(&new.to_string())));
    app
}

/// [`app_with_history`] on the instance `instance` instead of the fixtures' own: the same
/// user and guilds, for a client with a third instance (multi-instance plan Task 20).
pub fn app_with_history_on(instance: &str, history: Vec<Message>) -> App {
    let app = App::new(CoreConfig::new(Url::parse(instance).expect("instance URL")));
    with_history(app, history)
}

/// The fixtures' second persona (`fixtures/rest/{login_ok,ready}_demo2.json`): dora on the
/// fixtures' instance, beside charlie, with the Forked community open.
pub fn demo2_app() -> App {
    const LOGIN_OK_DEMO2: &str = include_str!("../../../../fixtures/rest/login_ok_demo2.json");
    const READY_DEMO2: &str = include_str!("../../../../fixtures/rest/ready_demo2.json");
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo2".to_owned(),
            password: SecretString::from("demo2"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK_DEMO2).expect("login_ok_demo2 fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY_DEMO2)));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    app
}

/// [`textchat_app`] in the Forked community, with three unread messages in its DMs: two
/// from ada in the DM with her, one from grace in the group DM. Each counts as a mention
/// on the DM button.
pub fn app_with_unread_dms() -> App {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    // READY's ada and grace.
    let ada = json!({
        "id": ADA.to_string(), "username": "ada", "discriminator": "0000",
        "global_name": "Ada L.", "avatar": "2b7c9e1f0a3d4c56", "avatar_color": 15_548_997,
    });
    let grace = json!({
        "id": "1554240000000000004", "username": "grace", "discriminator": "0000",
        "global_name": "Grace H.", "avatar": "5e1a7c3b9d2f4a60", "avatar_color": 10_181_046,
    });
    let written = [
        (DM_ADA, &ada, "are you around?"),
        (DM_ADA, &ada, "the build is green"),
        (GROUP_DM, &grace, "saturday then?"),
    ];
    for (n, (channel, author, content)) in (1u64..).zip(written) {
        let d = json!({
            "id": (1_554_270_000_000_000_000 + (n << 22)).to_string(),
            "channel_id": channel.to_string(),
            "author": author,
            "type": 0,
            "content": content,
            "timestamp": "2026-11-11T14:05:00Z",
            "mentions": [],
            "attachments": [],
            "embeds": [],
        });
        let event = GatewayEvent::from_dispatch("MESSAGE_CREATE", d).expect("a message");
        app.apply(CoreEvent::Gateway(event));
    }
    app
}

/// `app` once its instance has refused its token (the gateway's `AuthFailed`): signed out
/// remotely, its account's health `Rejected` (multi-instance spec §6.4).
pub fn rejected(mut app: App) -> App {
    app.apply(CoreEvent::GatewayState(
        flaxative_core::GatewayState::AuthFailed,
    ));
    app
}

/// The whole member list the screen shows for `app`, every row built
/// (`testing::whole_member_list`).
pub fn whole_list(app: &App) -> Vec<flaxative_ui::screens::main::MemberGroupModel> {
    flaxative_ui::testing::whole_member_list(app)
}

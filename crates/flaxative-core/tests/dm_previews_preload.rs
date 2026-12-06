//! Loading the messages the DM list previews and the channel rows open with (#1259), driven
//! only through `App::apply`; time passes by feeding `CoreEvent::Timer`.
//!
//! Two ways, both the original's:
//! - a channel row hovered for 220 ms loads the channel's newest page once
//!   (`useChannelHoverPreload.ts:11,65`, `Messages.preloadLatestPage`);
//! - while "DM message previews" is not "Never", the DMs whose newest message is not loaded
//!   get it from `POST /users/@me/preload-messages` (`UserCommands.ts:375-381`), at most
//!   100 per request, one request at a time.

use std::time::Duration;

use flaxative_core::settings::{PrefsChange, SettingsAction};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, EffectId, GatewayState,
    TimerId, UserAction,
};
use fluxer_proto::models::PreloadedMessages;
use fluxer_proto::prefs::DmMessagePreviewMode;
use fluxer_proto::{
    Channel, GatewayEvent, LoginResponse, Message, Permissions, ReadyPayload, Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::json;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const ADA: u64 = 1_554_240_000_000_000_002;
/// The guild of the `READY` fixture.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its role the user has.
const ROLE: Snowflake = Snowflake(1_554_245_932_155_928_576);
/// Guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Another one, with no messages.
const QUIET: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// The guild's category.
const CATEGORY: Snowflake = Snowflake(1_554_245_919_271_026_688);
/// DM of the `READY` fixture: last message `…0003`.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const DM_LAST: Snowflake = Snowflake(1_554_250_000_000_000_003);
/// Ids for channels and messages newer than anything in the fixtures.
const NEW: u64 = 1_554_260_000_000_000_000;

const REST: Duration = Duration::from_millis(220);

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn ready_event(ready: ReadyPayload) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready)))
}

/// The gateway session is live.
fn connected() -> CoreEvent {
    CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "a-session".to_owned(),
    })
}

/// A store that is logged in, connected and has received `READY`.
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
    app.apply(connected());
    let effects = app.apply(ready_event(ready()));
    // "DM message previews" is "Never" by default (the desktop original's): nothing asked.
    assert!(preloads(&effects).is_empty(), "{effects:?}");
    assert!(fetches(&effects).is_empty(), "{effects:?}");
    assert!(app.channels.by_id.contains_key(&DM));
    app
}

fn message(id: u64, channel: Snowflake, content: &str) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": content,
        "timestamp": "2026-11-11T14:00:00.000Z",
    }))
    .expect("message")
}

fn hover(channel_id: Snowflake, hovered: bool) -> CoreEvent {
    CoreEvent::User(UserAction::HoverChannelRow {
        channel_id,
        hovered,
    })
}

fn set_previews(mode: DmMessagePreviewMode) -> CoreEvent {
    CoreEvent::User(UserAction::Settings(SettingsAction::WritePrefs(vec![
        PrefsChange::DmMessagePreviewMode(mode),
    ])))
}

fn page(channel_id: Snowflake, items: Vec<Message>) -> CoreEvent {
    CoreEvent::Api(ApiResult::Messages {
        channel_id,
        before: None,
        items,
    })
}

/// A 1:1 DM (`type` 1) with ada, its last message `last`.
fn dm(id: Snowflake, r#type: u8, last: Option<Snowflake>) -> CoreEvent {
    let channel = json!({
        "id": id.to_string(),
        "type": r#type,
        "recipients": [{"id": ADA.to_string(), "username": "ada", "discriminator": "0000"}],
        "last_message_id": last.map(|id| id.to_string()),
    });
    CoreEvent::Gateway(GatewayEvent::from_dispatch("CHANNEL_CREATE", channel).expect("a DM"))
}

/// The one timer `effects` start, and how long it waits.
fn timer(effects: &[Effect]) -> (TimerId, Duration) {
    let timers: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect();
    assert_eq!(timers.len(), 1, "{effects:?}");
    timers[0]
}

/// The history requests among `effects`: channel, and whether it is the newest page.
fn fetches(effects: &[Effect]) -> Vec<(Snowflake, bool)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::FetchMessages {
                        channel_id,
                        before,
                        around,
                        limit,
                    },
                ..
            } => {
                assert_eq!(*limit, 50);
                Some((*channel_id, before.is_none() && around.is_none()))
            }
            _ => None,
        })
        .collect()
}

/// A preload request: its effect, its serial and the DMs it asks for.
#[derive(Clone, Debug)]
struct Batch {
    id: EffectId,
    serial: u64,
    channels: Vec<Snowflake>,
}

/// The preload requests among `effects`.
fn preloads(effects: &[Effect]) -> Vec<Batch> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PreloadMessages { serial, channels },
            } => Some(Batch {
                id: *id,
                serial: *serial,
                channels: channels.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// The answer to `batch`.
fn preloaded(batch: &Batch, messages: &[(Snowflake, Option<Message>)]) -> CoreEvent {
    CoreEvent::Api(ApiResult::PreloadedMessages {
        serial: batch.serial,
        messages: PreloadedMessages(messages.iter().cloned().collect()),
    })
}

/// Makes the user an ordinary member of the guild.
fn not_owner(app: &mut App) {
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    record.guild.owner_id = Snowflake(ADA);
}

// --- Hover ---------------------------------------------------------------------------------

/// 220 ms on a row load the channel's newest page, once: a second rest, the answer, and
/// opening the channel afterwards ask for nothing more (opening is instant).
#[test]
fn a_rest_of_220_ms_on_a_row_loads_the_newest_page_once() {
    let mut app = app();
    let effects = app.apply(hover(TEXT, true));
    let (rest, after) = timer(&effects);
    assert_eq!(after, REST);
    assert!(fetches(&effects).is_empty(), "nothing before the rest");

    let effects = app.apply(CoreEvent::Timer(rest));
    assert_eq!(fetches(&effects), vec![(TEXT, true)]);

    // Still on its way: another rest asks nothing.
    app.apply(hover(TEXT, false));
    let (again, _) = timer(&app.apply(hover(TEXT, true)));
    assert!(fetches(&app.apply(CoreEvent::Timer(again))).is_empty());

    app.apply(page(
        TEXT,
        vec![message(NEW + 2, TEXT, "b"), message(NEW + 1, TEXT, "a")],
    ));
    assert_eq!(
        app.messages.newest(TEXT).map(|message| message.id),
        Some(Snowflake(NEW + 2))
    );
    // Loaded: neither a rest nor opening it fetches again.
    app.apply(hover(TEXT, false));
    let (third, _) = timer(&app.apply(hover(TEXT, true)));
    assert!(fetches(&app.apply(CoreEvent::Timer(third))).is_empty());
    let effects = app.apply(CoreEvent::User(UserAction::SelectChannel(TEXT)));
    assert!(fetches(&effects).is_empty(), "{effects:?}");
}

/// Leaving before 220 ms loads nothing; moving to another row restarts the wait for that
/// row, whatever order the leave and the enter come in.
#[test]
fn leaving_before_220_ms_loads_nothing() {
    let mut app = app();
    let (first, _) = timer(&app.apply(hover(TEXT, true)));
    app.apply(hover(TEXT, false));
    assert!(fetches(&app.apply(CoreEvent::Timer(first))).is_empty());

    // TEXT → DM, the enter before the leave.
    let (on_text, _) = timer(&app.apply(hover(TEXT, true)));
    let (on_dm, _) = timer(&app.apply(hover(DM, true)));
    app.apply(hover(TEXT, false));
    assert!(fetches(&app.apply(CoreEvent::Timer(on_text))).is_empty());
    assert_eq!(
        fetches(&app.apply(CoreEvent::Timer(on_dm))),
        vec![(DM, true)]
    );
}

/// Nothing is asked for a channel the user cannot read, a category, a channel the client
/// does not know, or one without messages to load.
#[test]
fn a_rest_on_a_row_never_asks_for_what_cannot_be_read() {
    let mut app = app();
    not_owner(&mut app);
    // QUIET, but only the role may view it and the role may not read its history.
    let mut hidden: Channel = app.channels.by_id[&QUIET].clone();
    hidden.permission_overwrites[1].allow = Permissions::VIEW_CHANNEL;
    hidden.permission_overwrites[1].deny = Permissions::READ_MESSAGE_HISTORY;
    app.channels.by_id.insert(QUIET, hidden);
    assert_eq!(ROLE, hidden_role(&app));
    for channel in [QUIET, CATEGORY, Snowflake(NEW + 99)] {
        let (rest, _) = timer(&app.apply(hover(channel, true)));
        let effects = app.apply(CoreEvent::Timer(rest));
        assert!(fetches(&effects).is_empty(), "{channel}: {effects:?}");
        app.apply(hover(channel, false));
    }
    // TEXT stays readable for a member.
    let (rest, _) = timer(&app.apply(hover(TEXT, true)));
    assert_eq!(
        fetches(&app.apply(CoreEvent::Timer(rest))),
        vec![(TEXT, true)]
    );
}

/// Nothing loads while the gateway is not connected (`shouldPreloadLatestPage`): the request
/// would fail. Once it is again, a rest loads the channel.
#[test]
fn a_rest_while_the_gateway_is_down_loads_nothing() {
    let mut app = app();
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    let (rest, _) = timer(&app.apply(hover(TEXT, true)));
    let effects = app.apply(CoreEvent::Timer(rest));
    assert!(fetches(&effects).is_empty(), "{effects:?}");
    app.apply(hover(TEXT, false));

    app.apply(connected());
    let (rest, _) = timer(&app.apply(hover(TEXT, true)));
    assert_eq!(
        fetches(&app.apply(CoreEvent::Timer(rest))),
        vec![(TEXT, true)]
    );
}

fn hidden_role(app: &App) -> Snowflake {
    app.channels.by_id[&QUIET].permission_overwrites[1].id
}

/// A DM loaded by a rest on its row has its newest message: the preview.
#[test]
fn a_dm_loaded_by_a_rest_has_its_preview() {
    let mut app = app();
    assert!(app.messages.newest(DM).is_none());
    let (rest, _) = timer(&app.apply(hover(DM, true)));
    app.apply(CoreEvent::Timer(rest));
    app.apply(page(DM, vec![message(DM_LAST.0, DM, "See you")]));
    assert_eq!(
        app.messages
            .newest(DM)
            .map(|message| message.content.as_str()),
        Some("See you")
    );
}

/// A reconnect loads again only the channels that were opened (as before); one only rested
/// on is dropped, its newest message kept for the preview, and loads again on the next rest.
#[test]
fn a_reconnect_does_not_reload_what_was_only_rested_on() {
    let mut app = app();
    let (rest, _) = timer(&app.apply(hover(DM, true)));
    app.apply(CoreEvent::Timer(rest));
    app.apply(page(DM, vec![message(DM_LAST.0, DM, "See you")]));
    app.apply(hover(DM, false));
    app.apply(CoreEvent::User(UserAction::SelectChannel(TEXT)));
    app.apply(page(TEXT, vec![message(NEW + 1, TEXT, "a")]));

    let effects = app.apply(ready_event(ready()));
    assert_eq!(fetches(&effects), vec![(TEXT, true)]);
    assert_eq!(
        app.messages.newest(DM).map(|message| message.id),
        Some(DM_LAST)
    );
    let (rest, _) = timer(&app.apply(hover(DM, true)));
    assert_eq!(
        fetches(&app.apply(CoreEvent::Timer(rest))),
        vec![(DM, true)]
    );
}

/// A channel rested on and then opened is an opened one: a reconnect loads it again.
#[test]
fn a_channel_opened_after_a_rest_reloads_on_reconnect() {
    let mut app = app();
    let (rest, _) = timer(&app.apply(hover(DM, true)));
    app.apply(CoreEvent::Timer(rest));
    app.apply(page(DM, vec![message(DM_LAST.0, DM, "See you")]));
    app.apply(CoreEvent::User(UserAction::SelectChannel(DM)));
    let effects = app.apply(ready_event(ready()));
    assert_eq!(fetches(&effects), vec![(DM, true)]);
}

// --- preload-messages ---------------------------------------------------------------------

/// With "Never", nothing is preloaded, at `READY` or later.
#[test]
fn nothing_is_preloaded_while_previews_are_never() {
    let mut app = app();
    let effects = app.apply(set_previews(DmMessagePreviewMode::Never));
    assert!(preloads(&effects).is_empty());
    let effects = app.apply(ready_event(ready()));
    assert!(preloads(&effects).is_empty(), "{effects:?}");
}

/// Turning previews on asks for the 1:1 DMs whose newest message is not loaded, newest
/// first, 100 per request, one request at a time; their answers are the previews. Group
/// DMs (no preview), DMs without messages and DMs already loaded are not asked for.
#[test]
fn previews_preload_the_dms_without_a_loaded_message_in_batches() {
    let mut app = app();
    // 250 more DMs, the newest last message last.
    let extra: Vec<Snowflake> = (0..250).map(|n| Snowflake(NEW + 1_000 + n)).collect();
    for (n, id) in extra.iter().enumerate() {
        app.apply(dm(*id, 1, Some(Snowflake(NEW + 10_000 + n as u64))));
    }
    app.apply(dm(Snowflake(NEW + 1), 3, Some(Snowflake(NEW + 20_000))));
    app.apply(dm(Snowflake(NEW + 2), 1, None));
    // One opened, its history loaded.
    let opened = extra[249];
    app.apply(CoreEvent::User(UserAction::SelectChannel(opened)));
    app.apply(page(opened, vec![message(NEW + 10_249, opened, "hi")]));

    let effects = app.apply(set_previews(DmMessagePreviewMode::All));
    let first = preloads(&effects);
    assert_eq!(first.len(), 1, "one request at a time");
    let mut expected: Vec<Snowflake> = extra[..249].iter().rev().copied().collect();
    expected.push(DM);
    assert_eq!(first[0].channels, expected[..100]);

    let mut asked = vec![first[0].clone()];
    let mut answer: Vec<(Snowflake, Option<Message>)> = first[0]
        .channels
        .iter()
        .map(|id| (*id, Some(message(NEW + 30_000 + id.0 % 1_000, *id, "hey"))))
        .collect();
    loop {
        let batch = asked.last().expect("a batch").clone();
        let effects = app.apply(preloaded(&batch, &answer));
        let next = preloads(&effects);
        if next.is_empty() {
            break;
        }
        assert_eq!(next.len(), 1);
        asked.push(next[0].clone());
        answer = Vec::new();
    }
    assert_eq!(asked.len(), 3, "250 DMs, 100 per request");
    assert_eq!(asked.concat_ids(), expected);
    assert_eq!(
        app.messages
            .newest(extra[248])
            .map(|message| message.content.as_str()),
        Some("hey")
    );
    assert!(
        app.messages.newest(extra[0]).is_none(),
        "answered without a message"
    );
    // Asked once: switching away and back asks nothing more this session.
    app.apply(set_previews(DmMessagePreviewMode::Never));
    let effects = app.apply(set_previews(DmMessagePreviewMode::UnreadOnly));
    assert!(preloads(&effects).is_empty(), "{effects:?}");
}

/// The start is bounded: at most 10 requests (the 1000 newest DMs), whatever the count.
#[test]
fn the_preload_asks_for_at_most_the_1000_newest_dms() {
    let mut app = app();
    for n in 0..1_500 {
        app.apply(dm(
            Snowflake(NEW + 1_000 + n),
            1,
            Some(Snowflake(NEW + 10_000 + n)),
        ));
    }
    let mut effects = app.apply(set_previews(DmMessagePreviewMode::All));
    let mut requests = Vec::new();
    while let [batch] = preloads(&effects).as_slice() {
        assert!(batch.channels.len() <= 100);
        requests.push(batch.channels.clone());
        effects = app.apply(preloaded(batch, &[]));
    }
    assert_eq!(requests.len(), 10);
    assert_eq!(requests[0][0], Snowflake(NEW + 2_499), "the newest first");
    assert!(
        !requests.concat().contains(&DM),
        "older than the 1000 newest"
    );
}

/// A failed request moves on to the next batch; its channels are not asked again until the
/// next `READY`.
#[test]
fn a_failed_batch_moves_on() {
    let mut app = app();
    for n in 0..150 {
        app.apply(dm(
            Snowflake(NEW + 1_000 + n),
            1,
            Some(Snowflake(NEW + 10_000 + n)),
        ));
    }
    let effects = app.apply(set_previews(DmMessagePreviewMode::All));
    let first = preloads(&effects).remove(0);
    let effects = app.apply(CoreEvent::EffectFailed {
        id: first.id,
        error: flaxative_core::CoreError::Network("down".to_owned()),
    });
    let second = preloads(&effects);
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].channels.len(), 51);
    let effects = app.apply(preloaded(&second[0], &[]));
    assert!(preloads(&effects).is_empty());
    // The next `READY` asks for the fixture's DM again (the extra DMs are not in it).
    let effects = app.apply(ready_event(ready()));
    assert_eq!(preloads(&effects).concat_ids(), vec![DM]);
    assert_eq!(first.channels.len(), 100);
}

trait ConcatIds {
    fn concat_ids(&self) -> Vec<Snowflake>;
}

impl ConcatIds for Vec<Batch> {
    fn concat_ids(&self) -> Vec<Snowflake> {
        self.iter()
            .flat_map(|batch| batch.channels.iter().copied())
            .collect()
    }
}

/// An answer is taken only for what it was asked: an entry of another channel, a message
/// filed under the wrong channel, or one for a DM loaded meanwhile changes nothing; an
/// answer nobody waits for starts nothing.
#[test]
fn a_preload_answer_is_taken_only_for_what_was_asked() {
    let mut app = app();
    let other = Snowflake(NEW + 1);
    app.apply(dm(other, 1, Some(Snowflake(NEW + 5))));
    let effects = app.apply(set_previews(DmMessagePreviewMode::All));
    let batch = preloads(&effects).remove(0);
    assert_eq!(batch.channels, vec![other, DM]);
    // The DM is opened and loaded before the answer.
    app.apply(CoreEvent::User(UserAction::SelectChannel(DM)));
    app.apply(page(DM, vec![message(DM_LAST.0, DM, "loaded")]));
    let effects = app.apply(preloaded(
        &batch,
        &[
            (DM, Some(message(DM_LAST.0, DM, "preloaded"))),
            (other, Some(message(NEW + 5, DM, "misfiled"))),
            (TEXT, Some(message(NEW + 6, TEXT, "not asked"))),
        ],
    ));
    assert!(preloads(&effects).is_empty());
    assert_eq!(
        app.messages
            .newest(DM)
            .map(|message| message.content.as_str()),
        Some("loaded")
    );
    assert!(app.messages.newest(other).is_none());
    assert!(app.messages.newest(TEXT).is_none());
    // A stale answer (the same batch again) starts nothing.
    let effects = app.apply(preloaded(&batch, &[]));
    assert!(preloads(&effects).is_empty());
}

/// After a reconnect the same DMs are asked again. An answer to the last session's request
/// is not the new request's, though it is for the same DMs: it is dropped and starts
/// nothing, and the new request's answer is taken.
#[test]
fn an_answer_from_before_a_reconnect_is_not_taken_for_the_new_request() {
    let mut app = app();
    let old = preloads(&app.apply(set_previews(DmMessagePreviewMode::All))).remove(0);
    assert_eq!(old.channels, vec![DM]);
    let new = preloads(&app.apply(ready_event(ready()))).remove(0);
    assert_eq!(new.channels, old.channels);

    let effects = app.apply(preloaded(
        &old,
        &[(DM, Some(message(DM_LAST.0, DM, "before")))],
    ));
    assert!(preloads(&effects).is_empty(), "{effects:?}");
    assert!(
        app.messages.newest(DM).is_none(),
        "the old answer is dropped"
    );

    app.apply(preloaded(
        &new,
        &[(DM, Some(message(DM_LAST.0, DM, "after")))],
    ));
    assert_eq!(
        app.messages
            .newest(DM)
            .map(|message| message.content.as_str()),
        Some("after")
    );
}

/// Turning previews off stops the batches left; those DMs were never asked for, so turning
/// previews back on asks for them.
#[test]
fn never_stops_the_batches_left() {
    let mut app = app();
    for n in 0..150 {
        app.apply(dm(
            Snowflake(NEW + 1_000 + n),
            1,
            Some(Snowflake(NEW + 10_000 + n)),
        ));
    }
    let effects = app.apply(set_previews(DmMessagePreviewMode::All));
    let first = preloads(&effects).remove(0);
    app.apply(set_previews(DmMessagePreviewMode::Never));
    let effects = app.apply(preloaded(&first, &[]));
    assert!(preloads(&effects).is_empty(), "{effects:?}");

    let effects = app.apply(set_previews(DmMessagePreviewMode::All));
    let again = preloads(&effects);
    assert_eq!(again.len(), 1, "{effects:?}");
    assert_eq!(
        again[0].channels.len(),
        51,
        "the 50 left and the fixture's DM"
    );
    assert!(
        again[0]
            .channels
            .iter()
            .all(|id| !first.channels.contains(id))
    );
}

/// Turned off and on again while a request is on its way: the batches left are asked for
/// once its answer is in, not before.
#[test]
fn never_and_back_while_a_request_is_on_its_way() {
    let mut app = app();
    for n in 0..150 {
        app.apply(dm(
            Snowflake(NEW + 1_000 + n),
            1,
            Some(Snowflake(NEW + 10_000 + n)),
        ));
    }
    let effects = app.apply(set_previews(DmMessagePreviewMode::All));
    let first = preloads(&effects).remove(0);
    app.apply(set_previews(DmMessagePreviewMode::Never));
    let effects = app.apply(set_previews(DmMessagePreviewMode::All));
    assert!(preloads(&effects).is_empty(), "one request at a time");
    let effects = app.apply(preloaded(&first, &[]));
    let second = preloads(&effects);
    assert_eq!(second.len(), 1, "{effects:?}");
    assert_eq!(second[0].channels.len(), 51);
}

/// After the preload, live messages keep the preview current: a new one replaces it, an
/// edit changes it, a delete removes it. A reconnect asks again only for a DM whose last
/// message is newer than the one known.
#[test]
fn live_messages_keep_a_preloaded_preview_current() {
    let mut app = app();
    let effects = app.apply(set_previews(DmMessagePreviewMode::All));
    let batch = preloads(&effects).remove(0);
    assert_eq!(batch.channels, vec![DM]);
    app.apply(preloaded(
        &batch,
        &[(DM, Some(message(DM_LAST.0, DM, "old")))],
    ));
    assert_eq!(
        app.messages
            .newest(DM)
            .map(|message| message.content.as_str()),
        Some("old")
    );
    // The same `READY` again: nothing new to ask.
    let effects = app.apply(ready_event(ready()));
    assert!(preloads(&effects).is_empty(), "{effects:?}");

    let live = message(NEW + 7, DM, "new");
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        live,
    ))));
    assert_eq!(
        app.messages
            .newest(DM)
            .map(|message| message.content.as_str()),
        Some("new")
    );
    let update = GatewayEvent::from_dispatch(
        "MESSAGE_UPDATE",
        json!({"id": (NEW + 7).to_string(), "channel_id": DM.to_string(), "content": "edited"}),
    )
    .expect("an update");
    app.apply(CoreEvent::Gateway(update));
    assert_eq!(
        app.messages
            .newest(DM)
            .map(|message| message.content.as_str()),
        Some("edited")
    );
    let delete = GatewayEvent::from_dispatch(
        "MESSAGE_DELETE",
        json!({"id": (NEW + 7).to_string(), "channel_id": DM.to_string()}),
    )
    .expect("a delete");
    app.apply(CoreEvent::Gateway(delete));
    assert!(app.messages.newest(DM).is_none());

    // A `READY` whose DM has a newer last message than the one known asks for it.
    let mut newer = ready();
    newer.private_channels[0].last_message_id = Some(Snowflake(NEW + 8));
    let effects = app.apply(ready_event(newer));
    assert_eq!(preloads(&effects).concat_ids(), vec![DM]);
}

/// A live message in a DM nobody loaded is its preview, without any request.
#[test]
fn a_live_message_in_a_dm_not_loaded_is_its_preview() {
    let mut app = app();
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message(NEW + 7, DM, "ping"),
    ))));
    assert!(fetches(&effects).is_empty());
    assert_eq!(
        app.messages
            .newest(DM)
            .map(|message| message.content.as_str()),
        Some("ping")
    );
    // Its history is still not loaded: opening the DM fetches its newest page.
    let effects = app.apply(CoreEvent::User(UserAction::SelectChannel(DM)));
    assert_eq!(fetches(&effects), vec![(DM, true)]);
}

/// A live message that arrives while a preloaded DM's first page is loading (a rest on its
/// row) is its preview at once, and stays it when that load fails.
#[test]
fn a_live_message_during_a_load_is_the_preview_even_if_the_load_fails() {
    let mut app = app();
    let batch = preloads(&app.apply(set_previews(DmMessagePreviewMode::All))).remove(0);
    app.apply(preloaded(
        &batch,
        &[(DM, Some(message(DM_LAST.0, DM, "old")))],
    ));
    let (rest, _) = timer(&app.apply(hover(DM, true)));
    let effects = app.apply(CoreEvent::Timer(rest));
    let load = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchMessages { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the DM's newest page");

    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message(NEW + 7, DM, "new"),
    ))));
    let newest = |app: &App| {
        app.messages
            .newest(DM)
            .map(|message| message.content.clone())
    };
    assert_eq!(newest(&app).as_deref(), Some("new"));
    app.apply(CoreEvent::EffectFailed {
        id: load,
        error: flaxative_core::CoreError::Network("down".to_owned()),
    });
    assert_eq!(newest(&app).as_deref(), Some("new"));
}

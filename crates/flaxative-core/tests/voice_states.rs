//! The voice-state store and the sidebar's voice selectors (Voice plan, Task 6), driven
//! through `App::apply` with the scrubbed fixtures in `fixtures/`, and the store's indexes
//! checked against a model with random updates.

use std::collections::HashMap;

use flaxative_core::selectors::members::UNKNOWN_USER_NAME;
use flaxative_core::selectors::{
    VoiceParticipantRow, voice_channel_participants, voice_channel_user_count,
};
use flaxative_core::voice::VoiceStates;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::gateway::VoiceState;
use fluxer_proto::{GatewayEvent, Snowflake};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
const VOICE_STATE_UPDATE: &str = include_str!("../../../fixtures/gateway/voice_state_update.json");
const VOICE_STATE_UPDATE_MINIMAL: &str =
    include_str!("../../../fixtures/gateway/voice_state_update_minimal.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

// Not in any fixture.
const STAGE: Snowflake = Snowflake(1_554_249_000_000_000_001);
const STRANGER: Snowflake = Snowflake(1_554_249_000_000_000_002);
const NOWHERE: Snowflake = Snowflake(1_554_249_000_000_000_003);
const OTHER_GUILD: Snowflake = Snowflake(1_554_249_000_000_000_004);

/// An app that went through the login flow, as `tests/session.rs` does.
fn logged_in_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    assert!(app.session.user().is_some(), "the login fixtures log in");
    app
}

/// `d` of a fixture frame.
fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

/// Feeds one dispatch to the store.
fn dispatch(app: &mut App, t: &str, d: Value) {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    assert!(
        !matches!(event, GatewayEvent::Unknown { .. }),
        "{t} is not a typed dispatch"
    );
    app.apply(CoreEvent::Gateway(event));
}

/// One entry of a `voice_states` array, or the payload of a `VOICE_STATE_UPDATE`.
fn state_json(
    guild: Option<Snowflake>,
    channel: Option<Snowflake>,
    user: Snowflake,
    connection: &str,
) -> Value {
    json!({
        "guild_id": guild.map(|guild| guild.0.to_string()),
        "channel_id": channel.map(|channel| channel.0.to_string()),
        "user_id": user.0.to_string(),
        "connection_id": connection,
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
    })
}

/// A logged-in app that received the `READY` fixture with these voice states in "Forked".
fn ready_app(voice_states: Value) -> App {
    let mut app = logged_in_app();
    let mut d = payload(READY);
    d["guilds"][0]["voice_states"] = voice_states;
    dispatch(&mut app, "READY", d);
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

fn update(app: &mut App, d: Value) {
    dispatch(app, "VOICE_STATE_UPDATE", d);
}

/// Adds a second voice channel, "Stage", to "Forked".
fn add_stage(app: &mut App) {
    dispatch(
        app,
        "CHANNEL_CREATE",
        json!({
            "id": STAGE.0.to_string(),
            "guild_id": FORKED.0.to_string(),
            "name": "Stage",
            "type": 2,
            "position": 9,
            "permission_overwrites": [],
        }),
    );
}

/// The rows of a channel as `(user, connection)`.
fn who(app: &App, channel: Snowflake) -> Vec<(Snowflake, String)> {
    voice_channel_participants(app, channel)
        .into_iter()
        .map(|row| (row.user_id, row.connection_id))
        .collect()
}

fn row(app: &App, channel: Snowflake, connection: &str) -> VoiceParticipantRow {
    voice_channel_participants(app, channel)
        .into_iter()
        .find(|row| row.connection_id == connection)
        .unwrap_or_else(|| panic!("no row for {connection}"))
}

#[test]
fn ready_seeds_states() {
    // Entries of `READY.guilds[].voice_states` need not repeat the guild id.
    let mut relay = state_json(None, Some(HANGOUT), RELAY, "quiet-otter");
    relay["self_mute"] = json!(true);
    relay["deaf"] = json!(true);
    relay["is_mobile"] = json!(true);
    let app = ready_app(json!([
        relay,
        state_json(Some(FORKED), Some(HANGOUT), ADA, "amber-kestrel"),
    ]));

    assert_eq!(app.voice.states.len(), 2);
    assert_eq!(
        who(&app, HANGOUT),
        [
            (ADA, "amber-kestrel".to_owned()),
            (RELAY, "quiet-otter".to_owned())
        ]
    );
    assert_eq!(voice_channel_user_count(&app, HANGOUT), 2);
    assert_eq!(voice_channel_user_count(&app, GENERAL), 0);

    // The guild of a seeded state is the guild that listed it.
    let stored = app
        .voice
        .states
        .by_connection("quiet-otter")
        .expect("seeded");
    assert_eq!(stored.guild_id, Some(FORKED));
    assert_eq!(stored.user_id, RELAY);

    let ada = row(&app, HANGOUT, "amber-kestrel");
    assert_eq!(ada.display_name, "ada", "the nickname in the guild");
    assert_eq!(
        ada.avatar.as_deref(),
        Some("2b7c9e1f0a3d4c56"),
        "her avatar hash"
    );
    assert_eq!(ada.devices, 1);
    assert!(!ada.self_mute && !ada.server_deaf && !ada.is_mobile && !ada.speaking);

    let relay = row(&app, HANGOUT, "quiet-otter");
    assert_eq!(relay.display_name, "relay");
    assert!(relay.self_mute && relay.server_deaf && relay.is_mobile);
    assert!(!relay.self_deaf && !relay.server_mute && !relay.video && !relay.stream);

    // A new `READY` replaces everything.
    let mut d = payload(READY);
    d["guilds"][0]["voice_states"] =
        json!([state_json(None, Some(HANGOUT), CHARLIE, "brisk-heron")]);
    let mut app = app;
    dispatch(&mut app, "READY", d);
    assert_eq!(who(&app, HANGOUT), [(CHARLIE, "brisk-heron".to_owned())]);
    assert_eq!(app.voice.states.len(), 1);
}

#[test]
fn fixture_update_fills_the_row() {
    let mut app = ready_app(json!([]));
    update(&mut app, payload(VOICE_STATE_UPDATE));

    let rows = voice_channel_participants(&app, HANGOUT);
    assert_eq!(rows.len(), 1);
    let ada = &rows[0];
    assert_eq!(ada.user_id, ADA);
    assert_eq!(ada.connection_id, "amber-kestrel");
    assert!(ada.self_mute && ada.stream);
    assert!(!ada.self_deaf && !ada.video && !ada.suppress && !ada.server_mute);
}

#[test]
fn update_moves_user_between_channels() {
    let mut app = ready_app(json!([state_json(
        None,
        Some(HANGOUT),
        ADA,
        "amber-kestrel"
    )]));
    add_stage(&mut app);

    update(
        &mut app,
        state_json(Some(FORKED), Some(STAGE), ADA, "amber-kestrel"),
    );

    assert!(who(&app, HANGOUT).is_empty());
    assert_eq!(voice_channel_user_count(&app, HANGOUT), 0);
    assert_eq!(who(&app, STAGE), [(ADA, "amber-kestrel".to_owned())]);
    assert_eq!(app.voice.states.len(), 1);
    assert_eq!(app.voice.states.of_user(ADA).count(), 1);

    // The same connection changing a flag in place is still one participant.
    let mut muted = state_json(Some(FORKED), Some(STAGE), ADA, "amber-kestrel");
    muted["self_mute"] = json!(true);
    update(&mut app, muted);
    assert_eq!(voice_channel_user_count(&app, STAGE), 1);
    assert!(row(&app, STAGE, "amber-kestrel").self_mute);
}

#[test]
fn channel_null_removes_connection() {
    let mut app = ready_app(json!([
        state_json(None, Some(HANGOUT), ADA, "amber-kestrel"),
        state_json(None, Some(HANGOUT), RELAY, "calm-wren"),
    ]));

    update(
        &mut app,
        state_json(Some(FORKED), None, ADA, "amber-kestrel"),
    );

    assert_eq!(who(&app, HANGOUT), [(RELAY, "calm-wren".to_owned())]);
    assert!(app.voice.states.by_connection("amber-kestrel").is_none());
    assert_eq!(app.voice.states.of_user(ADA).count(), 0);

    // Leaving twice, or leaving without ever having been seen, changes nothing.
    update(
        &mut app,
        state_json(Some(FORKED), None, ADA, "amber-kestrel"),
    );
    update(&mut app, payload(VOICE_STATE_UPDATE_MINIMAL));
    assert_eq!(who(&app, HANGOUT), [(RELAY, "calm-wren".to_owned())]);
    assert_eq!(app.voice.states.len(), 1);
}

#[test]
fn two_devices_of_one_user_group() {
    let mut phone = state_json(None, Some(HANGOUT), ADA, "zesty-lynx");
    phone["is_mobile"] = json!(true);
    let app = ready_app(json!([
        state_json(None, Some(HANGOUT), RELAY, "quiet-otter"),
        phone,
        state_json(None, Some(HANGOUT), CHARLIE, "brisk-heron"),
        state_json(None, Some(HANGOUT), ADA, "amber-kestrel"),
    ]));

    // By display name ("ada", "Charlie", "relay"), a user's devices next to each other.
    assert_eq!(
        who(&app, HANGOUT),
        [
            (ADA, "amber-kestrel".to_owned()),
            (ADA, "zesty-lynx".to_owned()),
            (CHARLIE, "brisk-heron".to_owned()),
            (RELAY, "quiet-otter".to_owned()),
        ]
    );
    let devices: Vec<u8> = voice_channel_participants(&app, HANGOUT)
        .iter()
        .map(|row| row.devices)
        .collect();
    assert_eq!(devices, [2, 2, 1, 1]);
    assert!(row(&app, HANGOUT, "zesty-lynx").is_mobile);
    assert!(!row(&app, HANGOUT, "amber-kestrel").is_mobile);
    // As the original: the count is of connections.
    assert_eq!(voice_channel_user_count(&app, HANGOUT), 4);
    assert_eq!(app.voice.states.of_user(ADA).count(), 2);
}

#[test]
fn a_new_connection_replaces_the_sessions_stale_one() {
    let mut old = state_json(None, Some(HANGOUT), ADA, "amber-kestrel");
    old["session_id"] = json!("session-a");
    let mut app = ready_app(json!([old]));

    // The same gateway session rejoined the channel under a new connection id and the leave
    // of the old one never arrived.
    let mut new = state_json(Some(FORKED), Some(HANGOUT), ADA, "zesty-lynx");
    new["session_id"] = json!("session-a");
    update(&mut app, new);
    assert_eq!(who(&app, HANGOUT), [(ADA, "zesty-lynx".to_owned())]);

    // Another session of the same user is another device.
    let mut other = state_json(Some(FORKED), Some(HANGOUT), ADA, "amber-kestrel");
    other["session_id"] = json!("session-b");
    update(&mut app, other);
    assert_eq!(voice_channel_user_count(&app, HANGOUT), 2);
}

#[test]
fn unknown_user_or_channel_does_not_panic_or_appear_elsewhere() {
    let mut app = ready_app(json!([state_json(
        None,
        Some(HANGOUT),
        ADA,
        "amber-kestrel"
    )]));
    let before = voice_channel_participants(&app, HANGOUT);

    // A user and a channel the client has never seen, in a known guild, in a guild it has
    // never seen, and outside any guild.
    update(
        &mut app,
        state_json(Some(FORKED), Some(NOWHERE), STRANGER, "odd-newt"),
    );
    update(
        &mut app,
        state_json(Some(OTHER_GUILD), Some(NOWHERE), STRANGER, "odd-toad"),
    );
    update(
        &mut app,
        state_json(None, Some(NOWHERE), STRANGER, "odd-frog"),
    );
    // No channel at all, and no connection id worth the name.
    update(&mut app, payload(VOICE_STATE_UPDATE_MINIMAL));
    update(
        &mut app,
        state_json(Some(FORKED), Some(HANGOUT), STRANGER, ""),
    );

    // Nobody turned up in a channel they did not name.
    assert_eq!(voice_channel_participants(&app, HANGOUT), before);
    for channel in [GENERAL, STAGE] {
        assert!(who(&app, channel).is_empty());
        assert_eq!(voice_channel_user_count(&app, channel), 0);
    }
    for channel in app.channels.by_id.keys() {
        let rows = voice_channel_participants(&app, *channel);
        assert!(rows.iter().all(|row| row.user_id != STRANGER), "{channel}");
    }
    // The states are kept under the channel they name, so they resolve if the channel
    // turns up, and the selectors do not choke on them.
    assert_eq!(voice_channel_user_count(&app, NOWHERE), 3);
    let rows = voice_channel_participants(&app, NOWHERE);
    assert!(
        rows.iter()
            .all(|row| row.user_id == STRANGER && row.display_name == UNKNOWN_USER_NAME)
    );
    assert!(rows.iter().all(|row| row.devices == 3));

    // An unknown user in a known channel is listed there, after the known names, and only
    // there.
    update(
        &mut app,
        state_json(Some(FORKED), Some(HANGOUT), STRANGER, "odd-newt"),
    );
    assert_eq!(
        who(&app, HANGOUT),
        [
            (ADA, "amber-kestrel".to_owned()),
            (STRANGER, "odd-newt".to_owned())
        ]
    );
    assert_eq!(voice_channel_user_count(&app, NOWHERE), 2);
    assert!(!app.users.by_id.contains_key(&STRANGER));

    // They leave again, with a payload that names nothing but the connection.
    update(
        &mut app,
        json!({"user_id": STRANGER.0.to_string(), "connection_id": "odd-newt"}),
    );
    assert_eq!(voice_channel_participants(&app, HANGOUT), before);
}

#[test]
fn member_of_an_update_names_a_user_not_seen_before() {
    let mut app = ready_app(json!([]));
    let mut d = state_json(Some(FORKED), Some(HANGOUT), STRANGER, "odd-newt");
    d["member"] = json!({
        "user": {"id": STRANGER.0.to_string(), "username": "grace", "discriminator": "0000"},
        "nick": "Gracie",
        "roles": [],
        "joined_at": "2026-10-02T18:04:11.000Z",
    });
    update(&mut app, d);

    assert_eq!(row(&app, HANGOUT, "odd-newt").display_name, "Gracie");

    // The copy in a voice state never replaces what the member events said.
    let mut d = payload(VOICE_STATE_UPDATE);
    d["member"]["nick"] = json!("not ada");
    update(&mut app, d);
    assert_eq!(row(&app, HANGOUT, "amber-kestrel").display_name, "ada");
}

#[test]
fn guild_delete_drops_states() {
    let mut app = ready_app(json!([
        state_json(None, Some(HANGOUT), ADA, "amber-kestrel"),
        state_json(None, Some(HANGOUT), RELAY, "quiet-otter"),
    ]));
    // A call outside the guild is not the guild's to drop.
    update(&mut app, state_json(None, Some(NOWHERE), ADA, "zesty-lynx"));

    dispatch(
        &mut app,
        "GUILD_DELETE",
        json!({"id": FORKED.0.to_string()}),
    );

    assert!(who(&app, HANGOUT).is_empty());
    assert_eq!(voice_channel_user_count(&app, HANGOUT), 0);
    assert!(app.voice.states.by_connection("amber-kestrel").is_none());
    assert_eq!(app.voice.states.of_user(RELAY).count(), 0);
    assert_eq!(who(&app, NOWHERE), [(ADA, "zesty-lynx".to_owned())]);
    assert_eq!(app.voice.states.len(), 1);
}

#[test]
fn guild_create_replaces_the_guilds_states() {
    let mut app = ready_app(json!([state_json(
        None,
        Some(HANGOUT),
        ADA,
        "amber-kestrel"
    )]));
    update(&mut app, state_json(None, Some(NOWHERE), ADA, "zesty-lynx"));

    // "Forked" comes back from an outage with other people in voice.
    let mut d = payload(READY)["guilds"][0].clone();
    d["voice_states"] = json!([state_json(None, Some(HANGOUT), RELAY, "quiet-otter")]);
    dispatch(&mut app, "GUILD_CREATE", d);
    assert_eq!(who(&app, HANGOUT), [(RELAY, "quiet-otter".to_owned())]);

    // Another guild arriving leaves them alone.
    dispatch(&mut app, "GUILD_CREATE", payload(GUILD_CREATE));
    assert_eq!(who(&app, HANGOUT), [(RELAY, "quiet-otter".to_owned())]);
    assert_eq!(who(&app, NOWHERE), [(ADA, "zesty-lynx".to_owned())]);
}

#[test]
fn logout_forgets_states_and_late_updates_are_dropped() {
    let mut app = ready_app(json!([state_json(
        None,
        Some(HANGOUT),
        ADA,
        "amber-kestrel"
    )]));

    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(app.session.user().is_none());
    assert!(app.voice.states.is_empty());

    update(&mut app, payload(VOICE_STATE_UPDATE));
    assert!(app.voice.states.is_empty());
    assert!(voice_channel_participants(&app, HANGOUT).is_empty());
}

#[test]
fn names_sort_like_the_original_collator() {
    // `Intl.Collator(undefined, {numeric: true, sensitivity: 'base'})`: case does not count
    // and digit runs compare as numbers.
    let mut app = ready_app(json!([]));
    for (index, name) in ["user10", "User2", "bob", "Alice", "user1"]
        .into_iter()
        .enumerate()
    {
        let id = STRANGER.0 + 10 + index as u64;
        let mut d = state_json(
            Some(FORKED),
            Some(HANGOUT),
            Snowflake(id),
            &format!("c{index}"),
        );
        d["member"] = json!({
            "user": {"id": id.to_string(), "username": name, "discriminator": "0000"},
            "roles": [],
            "joined_at": "2026-10-02T18:04:11.000Z",
        });
        update(&mut app, d);
    }
    let names: Vec<String> = voice_channel_participants(&app, HANGOUT)
        .into_iter()
        .map(|row| row.display_name)
        .collect();
    assert_eq!(names, ["Alice", "bob", "user1", "User2", "user10"]);
}

/// One step of the random walk.
#[derive(Clone, Debug)]
enum Op {
    Apply {
        guild: Option<u64>,
        channel: Option<u64>,
        user: u64,
        connection: u8,
        session: Option<u8>,
    },
    RemoveGuild(u64),
    ReplaceGuild(u64, Vec<(u64, u64, u8)>),
}

fn op() -> impl Strategy<Value = Op> {
    let apply = (
        proptest::option::of(1..3u64),
        proptest::option::weighted(0.8, 10..14u64),
        20..25u64,
        // 0 is the empty connection id, which the store must ignore.
        0..7u8,
        proptest::option::of(0..2u8),
    )
        .prop_map(|(guild, channel, user, connection, session)| Op::Apply {
            guild,
            channel,
            user,
            connection,
            session,
        });
    let seeded = proptest::collection::vec((10..14u64, 20..25u64, 1..7u8), 0..4);
    prop_oneof![
        8 => apply,
        1 => (1..3u64).prop_map(Op::RemoveGuild),
        1 => ((1..3u64), seeded).prop_map(|(guild, states)| Op::ReplaceGuild(guild, states)),
    ]
}

fn connection_name(connection: u8) -> String {
    if connection == 0 {
        String::new()
    } else {
        format!("conn-{connection}")
    }
}

fn voice_state(
    guild: Option<u64>,
    channel: Option<u64>,
    user: u64,
    connection: u8,
    session: Option<u8>,
) -> VoiceState {
    let mut d = state_json(
        guild.map(Snowflake),
        channel.map(Snowflake),
        Snowflake(user),
        &connection_name(connection),
    );
    if let Some(session) = session {
        d["session_id"] = json!(format!("session-{session}"));
    }
    serde_json::from_value(d).expect("voice state")
}

/// What the store should hold: connection → (guild, channel, user, session).
type Model = HashMap<String, (Option<u64>, u64, u64, Option<u8>)>;

fn model_apply(
    model: &mut Model,
    guild: Option<u64>,
    channel: Option<u64>,
    user: u64,
    connection: u8,
    session: Option<u8>,
) {
    if connection == 0 {
        return;
    }
    let name = connection_name(connection);
    model.remove(&name);
    let Some(channel) = channel else { return };
    if session.is_some() {
        model.retain(|_, other| *other != (guild, channel, user, session));
    }
    model.insert(name, (guild, channel, user, session));
}

proptest! {
    #[test]
    fn any_sequence_of_updates_keeps_indexes_consistent(
        ops in proptest::collection::vec(op(), 0..60),
    ) {
        let mut states = VoiceStates::default();
        let mut model = Model::new();
        for op in ops {
            match op {
                Op::Apply { guild, channel, user, connection, session } => {
                    states.apply(&voice_state(guild, channel, user, connection, session));
                    model_apply(&mut model, guild, channel, user, connection, session);
                }
                Op::RemoveGuild(guild) => {
                    states.remove_guild(Snowflake(guild));
                    model.retain(|_, (of, ..)| *of != Some(guild));
                }
                Op::ReplaceGuild(guild, seeded) => {
                    // Listed without a guild id, as `READY` may.
                    let seeded_states: Vec<VoiceState> = seeded
                        .iter()
                        .map(|(channel, user, connection)| {
                            voice_state(None, Some(*channel), *user, *connection, None)
                        })
                        .collect();
                    states.replace_guild(Snowflake(guild), &seeded_states);
                    model.retain(|_, (of, ..)| *of != Some(guild));
                    for (channel, user, connection) in seeded {
                        model_apply(&mut model, Some(guild), Some(channel), user, connection, None);
                    }
                }
            }

            // The store holds exactly the model's connections ...
            prop_assert_eq!(states.len(), model.len());
            prop_assert_eq!(states.is_empty(), model.is_empty());
            prop_assert_eq!(states.iter().count(), model.len());
            for (connection, (guild, channel, user, _)) in &model {
                let state = states.by_connection(connection);
                prop_assert!(state.is_some(), "{} is missing", connection);
                let state = state.expect("checked");
                prop_assert_eq!(state.guild_id, guild.map(Snowflake));
                prop_assert_eq!(state.channel_id, Some(Snowflake(*channel)));
                prop_assert_eq!(state.user_id, Snowflake(*user));
            }
            // ... and each index lists each of them once, under its own key only.
            for channel in 9..15u64 {
                let listed: Vec<&VoiceState> = states.in_channel(Snowflake(channel)).collect();
                let expected = model.values().filter(|(_, of, ..)| *of == channel).count();
                prop_assert_eq!(listed.len(), expected, "channel {}", channel);
                for state in listed {
                    prop_assert_eq!(state.channel_id, Some(Snowflake(channel)));
                    prop_assert!(model.contains_key(&state.connection_id));
                }
            }
            for user in 19..26u64 {
                let listed: Vec<&VoiceState> = states.of_user(Snowflake(user)).collect();
                let expected = model.values().filter(|(_, _, of, _)| *of == user).count();
                prop_assert_eq!(listed.len(), expected, "user {}", user);
                for state in listed {
                    prop_assert_eq!(state.user_id, Snowflake(user));
                    prop_assert!(model.contains_key(&state.connection_id));
                }
            }
        }
    }
}

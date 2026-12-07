//! The worlds of the unread count tab (unread counts plan, Task 14; spec §8, §11): a READY of
//! several communities whose read states carry `unread_count` and `unread_through` as the
//! fork's server sends them, with `unread_counts` in its `gateway_features` (or not, for a
//! server without counts). The communities have no icon, so their acronyms are drawn.

use flaxative_core::machine::{AccountBrief, AccountHealth};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, GatewayState, UserAction};
use fluxer_proto::Snowflake;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

use super::{ADA, LOGIN_OK, WELL_KNOWN, dispatch, user, voice_update};

/// A READY with one community, the template of every community here.
const READY_COUNTS: &str = include_str!("../../../../fixtures/dailyuse/ready_unread_counts.json");
const SESSION: &str = "uc1";

/// Message `n` (ids grow with `n`); every channel's newest message is message 9.
fn message(n: u64) -> Snowflake {
    Snowflake(1_554_250_000_000_000_000 + n)
}
const NEWEST: u64 = 9;

/// Community `g`.
#[must_use]
pub fn guild(g: u64) -> Snowflake {
    Snowflake(1_600_000_000_000_000_000 + g * 1_000_000)
}

/// Channel `k` of community `g`.
fn channel(g: u64, k: u64) -> Snowflake {
    Snowflake(guild(g).0 + 1 + k)
}

/// A text channel of a community, as its read state says.
#[derive(Clone, Copy, Debug)]
pub struct Chan {
    /// Its newest message is after the marker.
    pub unread: bool,
    /// The read state's `unread_count` (up to the newest message); `None`: none sent.
    pub count: Option<u32>,
    pub mentions: u32,
}

/// Read.
#[must_use]
pub const fn read() -> Chan {
    Chan {
        unread: false,
        count: None,
        mentions: 0,
    }
}

/// Unread, `n` counted.
#[must_use]
pub const fn counted(n: u32) -> Chan {
    Chan {
        unread: true,
        count: Some(n),
        mentions: 0,
    }
}

/// Unread, not counted (a channel the server would not count): the count is unknown.
#[must_use]
pub const fn uncounted() -> Chan {
    Chan {
        unread: true,
        count: None,
        mentions: 0,
    }
}

impl Chan {
    /// With `n` unread mentions.
    #[must_use]
    pub const fn mentioning(mut self, n: u32) -> Self {
        self.mentions = n;
        self
    }
}

/// One community of the rail.
#[derive(Clone, Debug)]
pub struct Community {
    pub name: &'static str,
    pub channels: Vec<Chan>,
    /// Muted whole, for good.
    pub muted: bool,
    /// Ada is in its voice channel: the voice badge.
    pub voice: bool,
}

impl Community {
    #[must_use]
    pub fn new(name: &'static str, channels: Vec<Chan>) -> Self {
        Self {
            name,
            channels,
            muted: false,
            voice: false,
        }
    }

    #[must_use]
    pub fn muted(mut self) -> Self {
        self.muted = true;
        self
    }

    #[must_use]
    pub fn with_voice(mut self) -> Self {
        self.voice = true;
        self
    }
}

/// The voice channel of a community with [`Community::voice`]: after its text channels.
const VOICE_K: u64 = 50;

/// The READY of `communities` (community `g` is the `g`th, from 1), advertising unread counts
/// when `advertised`.
#[must_use]
pub fn counts_ready(communities: &[Community], advertised: bool) -> Value {
    let mut frame: Value = serde_json::from_str(READY_COUNTS).expect("fixture frame");
    let d = &mut frame["d"];
    d["session_id"] = json!(SESSION);
    d["gateway_features"] = if advertised {
        json!(["presence_activities", "unread_counts"])
    } else {
        json!(["presence_activities"])
    };
    let template = d["guilds"][0].clone();
    let template_channels: Vec<Value> = template["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .map(|channel| channel["id"].clone())
        .collect();
    let mut guilds = Vec::new();
    let mut states: Vec<Value> = d["read_states"]
        .as_array()
        .expect("read states")
        .iter()
        // The fixture's DM rows stay; its community's go with it.
        .filter(|state| !template_channels.contains(&state["id"]))
        .cloned()
        .collect();
    let mut settings = Vec::new();
    for (g, community) in (1u64..).zip(communities) {
        let gid = guild(g).to_string();
        let mut entry = template.clone();
        entry["id"] = json!(gid);
        entry["properties"]["id"] = json!(gid);
        entry["properties"]["name"] = json!(community.name);
        entry["properties"]["icon"] = Value::Null;
        entry["properties"]["banner"] = Value::Null;
        entry["properties"]["owner_id"] = json!(ADA.to_string());
        entry["properties"]["system_channel_id"] = Value::Null;
        let mut everyone = template["roles"][0].clone();
        everyone["id"] = json!(gid);
        entry["roles"] = json!([everyone]);
        for member in entry["members"].as_array_mut().expect("members") {
            member["roles"] = json!([]);
        }
        entry["threads"] = json!([]);
        entry["voice_states"] = json!([]);
        let mut channels: Vec<Value> = (1u64..)
            .zip(&community.channels)
            .map(|(k, chan)| {
                states.push(read_state(channel(g, k), chan));
                json!({
                    "id": channel(g, k).to_string(),
                    "guild_id": gid,
                    "name": if k == 1 { "general".to_owned() } else { format!("chat-{k}") },
                    "topic": null,
                    "type": 0,
                    "position": k,
                    "parent_id": null,
                    "last_message_id": message(NEWEST).to_string(),
                    "last_pin_timestamp": null,
                    "permission_overwrites": [],
                    "nsfw": false,
                    "rate_limit_per_user": 0,
                })
            })
            .collect();
        if community.voice {
            channels.push(json!({
                "id": channel(g, VOICE_K).to_string(),
                "guild_id": gid,
                "name": "Hangout",
                "topic": null,
                "type": 2,
                "position": VOICE_K,
                "parent_id": null,
                "last_message_id": null,
                "last_pin_timestamp": null,
                "permission_overwrites": [],
                "nsfw": false,
                "rate_limit_per_user": 0,
                "bitrate": 64_000,
                "user_limit": 0,
            }));
        }
        entry["channels"] = json!(channels);
        guilds.push(entry);
        if community.muted {
            settings.push(json!({
                "guild_id": gid,
                "message_notifications": 0,
                "muted": true,
                "mute_config": null,
                "channel_overrides": null,
            }));
        }
    }
    d["guilds"] = json!(guilds);
    d["read_states"] = json!(states);
    d["user_guild_settings"] = json!(settings);
    frame
}

/// The read state of channel `id` as `chan` says.
fn read_state(id: Snowflake, chan: &Chan) -> Value {
    let marker = if chan.unread { 1 } else { NEWEST };
    let mut state = json!({
        "id": id.to_string(),
        "mention_count": chan.mentions,
        "last_message_id": message(marker).to_string(),
        "last_pin_timestamp": null,
    });
    if let Some(count) = chan.count {
        state["unread_count"] = json!(count);
        state["unread_through"] = json!(message(NEWEST).to_string());
    }
    state
}

/// Logged in on `instance` with a live READY of `communities`, community `selected` (from 1)
/// open on its first channel with an empty history, Ada in the voice channel of each
/// community with [`Community::voice`].
#[must_use]
pub fn counts_app(
    instance: &str,
    communities: &[Community],
    advertised: bool,
    selected: u64,
) -> App {
    let mut app = App::new(CoreConfig::new(Url::parse(instance).expect("instance URL")));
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
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: SESSION.to_owned(),
    }));
    let ready = counts_ready(communities, advertised);
    app.apply(CoreEvent::Gateway(dispatch(&ready.to_string())));
    for (g, community) in (1u64..).zip(communities) {
        if community.voice {
            voice_update(
                &mut app,
                json!({
                    "guild_id": guild(g).to_string(),
                    "channel_id": channel(g, VOICE_K).to_string(),
                    "user_id": ADA.to_string(),
                    "connection_id": format!("ada-{g}"),
                    "is_mobile": false,
                    "mute": false,
                    "deaf": false,
                    "self_mute": false,
                    "self_deaf": false,
                    "self_video": false,
                    "self_stream": false,
                    "suppress": false,
                }),
            );
        }
    }
    user(&mut app, UserAction::SelectGuild(Some(guild(selected))));
    user(&mut app, UserAction::SelectChannel(channel(selected, 1)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: channel(selected, 1),
        before: None,
        items: Vec::new(),
    }));
    app
}

/// The communities of `rail_unread_counts` (spec §11), in rail order: a read one; "3"; "42"
/// (30 and 12); "99+" (100 and 60, capped); "7" with 2 mentions; one whose count is unknown
/// (2 counted, one channel not: the plain pill); the selected one (5 unread: the bar only);
/// a muted one with unread messages (nothing).
#[must_use]
pub fn rail_communities() -> Vec<Community> {
    vec![
        Community::new("All Read", vec![read(), read()]),
        Community::new("Three New", vec![counted(3), read()]),
        Community::new("Forty Two", vec![counted(30), counted(12)]),
        Community::new("Firehose", vec![counted(100), counted(60)]),
        Community::new("Pings", vec![counted(7).mentioning(2)]),
        Community::new("Back Room", vec![counted(2), uncounted()]),
        Community::new("Lounge", vec![counted(5)]),
        Community::new("Hushed", vec![counted(9)]).muted(),
    ]
}

/// Where "Lounge", the selected community of [`rail_communities`], is (from 1).
pub const RAIL_SELECTED: u64 = 7;

/// The local instance of the scenes.
pub const INSTANCE: &str = "https://fluxer.example/";

/// The app of `rail_unread_counts` (and, with `advertised` false, the same world on a server
/// without counts).
#[must_use]
pub fn rail_app(advertised: bool) -> App {
    counts_app(INSTANCE, &rail_communities(), advertised, RAIL_SELECTED)
}

/// The app of `rail_unread_counts_voice`: "Lounge" selected, then "Voice Night" with 12
/// unread messages, 3 mentions and Ada in its voice channel (the tab, the mention badge and
/// the voice badge at once), then "Quiet", read, with Ada in voice too.
#[must_use]
pub fn voice_app() -> App {
    counts_app(
        INSTANCE,
        &[
            Community::new("Lounge", vec![counted(5)]),
            Community::new("Voice Night", vec![counted(9).mentioning(3), counted(3)]).with_voice(),
            Community::new("Quiet", vec![read()]).with_voice(),
        ],
        true,
        1,
    )
}

/// The client of `rail_unread_counts_accounts`: `fluxer.example` in front with counts ("3",
/// "99+", the selected "Lounge"); `upstream.example`, a server without counts, the same
/// kind of world with plain pills (one with 2 mentions); `third.example`, collapsed, whose
/// hidden "Forty Two" makes its DM button's plain pill.
#[must_use]
pub fn accounts_client() -> flaxative_core::ClientSnapshot {
    let front = counts_app(
        INSTANCE,
        &[
            Community::new("Lounge", vec![counted(5)]),
            Community::new("Three New", vec![counted(3)]),
            Community::new("Firehose", vec![counted(100), counted(60)]),
        ],
        true,
        1,
    );
    let upstream = counts_app(
        "https://upstream.example/",
        &[
            Community::new("Three New", vec![counted(3)]),
            Community::new("Pings", vec![counted(7).mentioning(2)]),
        ],
        false,
        1,
    );
    let collapsed = counts_app(
        "https://third.example/",
        &[
            Community::new("Lounge", vec![read()]),
            Community::new("Forty Two", vec![counted(30), counted(12)]),
        ],
        true,
        1,
    );
    let mut client = super::client_with(vec![front, upstream, collapsed], 0);
    let key = |n| flaxative_core::AccountKey::from_stored(n).expect("a key");
    let brief = |n, label: &str, collapsed| AccountBrief {
        key: key(n),
        label: label.to_owned(),
        tooltip: None,
        health: AccountHealth::Online,
        collapsed,
    };
    std::sync::Arc::make_mut(&mut client.machine).accounts = vec![
        brief(1, "fluxer.example", false),
        brief(2, "upstream.example", false),
        brief(3, "third.example", true),
    ];
    client
}

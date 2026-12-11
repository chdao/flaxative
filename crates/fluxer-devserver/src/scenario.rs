//! A scenario file and the [`World`] built from it: every fixture loaded and checked once,
//! the generated channel histories, and the timeline the gateway plays.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fluxer_proto::{
    ChannelType, GatewayEvent, GuildReadyData, Message, ReadyPayload, RtcRegion, Snowflake,
    Timestamp,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};
use url::Url;

use crate::Error;
use crate::account::AccountState;
use crate::admin::{AdminState, AdminSteps, ServerAdminConfig, prepare_ready};
use crate::chat::{Chat, ChatConfig, ChatLoad, ChatState, rewrite_invite_links};
use crate::gateway::Connections;
use crate::guild_settings::{GuildSettings, set_mute_end};
use crate::invites::{InviteConfig, Membership};
use crate::member_list::{MemberListRequests, MemberRowChanges, MemberStatuses, Members};
use crate::personas::{
    InstanceConfig, Persona, PersonaConfig, PersonaId, TokenRegistry, WorldId, WorldsConfig,
};
use crate::presence::{
    ActivityConfig, LARGE_GUILD_MEMBER_COUNT, LargeGuild, PRESENCE_ACTIVITIES, Passive, Presence,
    serve_fixture_presence,
};
use crate::profile_edit::{ProfileConfig, ProfileState};
use crate::profiles::{ProfileQuery, Profiles};
use crate::registration::{Answer as RegistrationAnswer, RegistrationConfig};
use crate::request_log::RequestLog;
use crate::settings::{SettingsConfig, SettingsState};
use crate::social::Social;
use crate::voice::{Directory, Voice, VoiceConfig};

/// Bits of a snowflake below its timestamp.
const TIMESTAMP_SHIFT: u32 = 22;
/// Dispatches waiting for a slow gateway session before it starts missing them.
const DISPATCH_BACKLOG: usize = 256;
/// Largest page of `GET /channels/{id}/messages`, as on the real server.
pub(crate) const MAX_PAGE: usize = 100;
/// Page size when the query has no `limit`.
pub(crate) const DEFAULT_PAGE: usize = 50;

/// `fixtures/scenarios/<name>.toml`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scenario {
    /// The `READY` fixture, a file in `fixtures/gateway` (default `ready.json`).
    #[serde(default = "default_ready")]
    pub(crate) ready: String,
    /// Channel histories to generate (`[[messages]]`).
    #[serde(default)]
    pub(crate) messages: Vec<History>,
    /// Dispatches the gateway sends after `READY` (`[[event]]`).
    #[serde(default, rename = "event")]
    pub(crate) events: Vec<TimelineEvent>,
    /// Voice states, sounds and scripted voice steps (`[voice]`).
    #[serde(default)]
    pub(crate) voice: Option<VoiceConfig>,
    /// Text chat: history, uploads, bookmarks, saved media, GIFs, scripted steps
    /// (`[textchat]`).
    #[serde(default)]
    pub(crate) textchat: Option<ChatConfig>,
    /// Daily use: more guilds and messages, notification-settings expiry, passive sync,
    /// the read-state ack fallback (`[dailyuse]`).
    #[serde(default)]
    pub(crate) dailyuse: Option<DailyUseConfig>,
    /// Server administration: added members, timeouts, bans, invites, role limit, the
    /// reorder lock, scripted steps (`[serveradmin]`).
    #[serde(default)]
    pub(crate) serveradmin: Option<ServerAdminConfig>,
    /// Profile editing: what the account may do, remote steps (`[profile]`).
    #[serde(default)]
    pub(crate) profile: Option<ProfileConfig>,
    /// The community profile: per-community profiles on the instance, the account's tier and
    /// limit, the user's nickname permission and timeout per community
    /// (`[community_profile]`, `member_profile.rs`).
    #[serde(default)]
    pub(crate) community_profile: Option<crate::member_profile::CommunityProfileConfig>,
    /// Game activity: `presence_activities` (off by default: the server ignores and never
    /// publishes `activities`), other sessions of the user (`[activity]`).
    #[serde(default)]
    pub(crate) activity: Option<ActivityConfig>,
    /// User settings: the scenario's clock, the account's devices, passkeys and authorized
    /// apps, scripted steps (`[settings]`).
    #[serde(default)]
    pub(crate) settings: Option<SettingsConfig>,
    /// Who the server is: its first login, its answer and its discovery document
    /// (`[instance]`; multi-instance plan, Task 2).
    #[serde(default)]
    pub(crate) instance: Option<InstanceConfig>,
    /// More logins on this world (`[[persona]]`), each with its own `READY`.
    #[serde(default, rename = "persona")]
    pub(crate) personas: Vec<PersonaConfig>,
    /// The worlds [`DevWorlds`](crate::DevWorlds) starts beside this one (`[worlds]`).
    #[serde(default)]
    pub(crate) worlds: Option<WorldsConfig>,
    /// Registration: the instance's settings and how a form is answered (`[registration]`,
    /// `registration.rs`).
    #[serde(default)]
    pub(crate) registration: Option<RegistrationConfig>,
    /// Member cosmetics: whether the server has them, its catalogue, community banners,
    /// blocklists, what members wear, scripted steps (`[cosmetics]`, `cosmetics.rs`).
    #[serde(default)]
    pub(crate) cosmetics: Option<crate::cosmetics::CosmeticsConfig>,
    /// Community tags (#1530): the server has them and says so; the tags, who wears them, the
    /// routes (`[guild_tags]`, `guild_tags.rs`).
    #[serde(default)]
    pub(crate) guild_tags: Option<crate::guild_tags::GuildTagsConfig>,
    /// Unread counts (unread counts plan, Task 9): whether the server counts and says so, READY's
    /// counts, the route's failures, refused channels (`[unread_counts]`, `unread_counts.rs`).
    #[serde(default)]
    pub(crate) unread_counts: Option<crate::unread_counts::UnreadCountsConfig>,
    /// Message retention (#1589): the server deletes old messages, says so and takes
    /// `message_retention_seconds` on guilds and channels (`message_retention.rs`). Off by
    /// default: the key is ignored, as on the fork before it.
    #[serde(default)]
    pub(crate) message_retention: bool,
    /// "Forgot your password?": how people sign in, whether email is sent, the reset link
    /// (`[recovery]`, `recovery.rs`).
    #[serde(default)]
    pub(crate) recovery: Option<crate::recovery::RecoveryConfig>,
    /// The user's synced `locale` in READY's `user_settings` (read aloud: a French account
    /// speaks with the French system voice). `None` keeps the READY fixture's.
    #[serde(default)]
    pub(crate) locale: Option<String>,
    /// Generated members (`[members.generate]`, `member_list.rs`).
    #[serde(default)]
    pub(crate) members: Option<crate::member_list::MembersConfig>,
    /// The member lists' coalescing window and offline threshold (`[member_list]`,
    /// `member_list.rs`).
    #[serde(default)]
    pub(crate) member_list: Option<crate::member_list::MemberListConfig>,
}

impl Scenario {
    /// `scenarios/<name>.toml` with what it `extends`, and its path.
    pub(crate) fn read(fixtures_dir: &Path, name: &str) -> Result<(Self, PathBuf), Error> {
        let path = fixtures_dir.join("scenarios").join(format!("{name}.toml"));
        let table = read_scenario(fixtures_dir, name, 0)?;
        let scenario = toml::Value::Table(table)
            .try_into()
            .map_err(|source| Error::Scenario {
                path: path.clone(),
                source: Box::new(source),
            })?;
        Ok((scenario, path))
    }
}

fn default_ready() -> String {
    "ready.json".to_owned()
}

/// `[dailyuse]` of a scenario.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DailyUseConfig {
    /// Messages added to the histories: a file under `fixtures/` holding `{"messages": [...]}`,
    /// oldest first. Invite links of the fork instance (`https://fluxer.forked.io/invite/`)
    /// are rewritten to this server's invite endpoint.
    #[serde(default)]
    pub(crate) history: Option<String>,
    /// Guilds added to `READY`: files under `fixtures/` holding `{"guild", "users",
    /// "presences", "read_states"}`, the guild shaped like a `READY` guild.
    #[serde(default)]
    pub(crate) guilds: Vec<String>,
    /// How often large guilds sync passive sessions (`PASSIVE_UPDATES`).
    #[serde(default = "default_passive_interval_ms")]
    pub(crate) passive_interval_ms: u64,
    /// `POST /read-states/ack` answers 404, as on an instance without it.
    #[serde(default)]
    pub(crate) legacy_ack: bool,
    /// Timed mutes of `READY`'s `user_guild_settings` that end this long after the server
    /// starts (`[[dailyuse.expiring_mute]]`).
    #[serde(default, rename = "expiring_mute")]
    pub(crate) expiring_mutes: Vec<ExpiringMute>,
    /// Invites the server knows from the start (`[[dailyuse.invite]]`); any other code is
    /// `UNKNOWN_INVITE`.
    #[serde(default, rename = "invite")]
    pub(crate) invites: Vec<InviteConfig>,
    /// Profiles beside `rest/user_profile*.json`: files under `fixtures/`, each a
    /// `UserProfileResponse`; a user's file here replaces theirs there.
    #[serde(default)]
    pub(crate) profiles: Vec<String>,
    /// The user's notes on others when the server starts: a file under `fixtures/` shaped as
    /// the answer of `GET /users/@me/notes`.
    #[serde(default)]
    pub(crate) notes: Option<String>,
    /// The message report flow (`GET /reports/flows/message`): a file under `fixtures/`
    /// shaped as `ReportFlowResponse`. Without it the report endpoints are 404s.
    #[serde(default)]
    pub(crate) report_flow: Option<String>,
}

impl Default for DailyUseConfig {
    fn default() -> Self {
        Self {
            history: None,
            guilds: Vec::new(),
            passive_interval_ms: default_passive_interval_ms(),
            legacy_ack: false,
            expiring_mutes: Vec::new(),
            invites: Vec::new(),
            profiles: Vec::new(),
            notes: None,
            report_flow: None,
        }
    }
}

/// The real gateway's passive sync interval (`guild_passive_sync.erl` `PASSIVE_SYNC_INTERVAL`).
fn default_passive_interval_ms() -> u64 {
    30_000
}

/// `[[dailyuse.expiring_mute]]`: the mute of a channel or category override of `READY`'s
/// `user_guild_settings` ends `after_ms` after the server starts.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExpiringMute {
    pub(crate) guild_id: Snowflake,
    pub(crate) channel_id: Snowflake,
    pub(crate) after_ms: u64,
}

/// `[[messages]]`: `count` generated messages in one channel, the newest being `last_id`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct History {
    /// The channel; it must exist in `ready.json`.
    pub(crate) channel_id: Snowflake,
    /// How many messages.
    pub(crate) count: u32,
    /// Id of the newest one. Older ids are derived from it, `interval_ms` apart.
    pub(crate) last_id: Snowflake,
    /// Time between two messages.
    #[serde(default = "default_interval_ms")]
    pub(crate) interval_ms: u64,
    /// Texts, used in rotation. Empty: a built-in list.
    #[serde(default)]
    pub(crate) contents: Vec<String>,
}

fn default_interval_ms() -> u64 {
    90_000
}

/// `[[event]]`: one dispatch of the timeline.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TimelineEvent {
    /// Milliseconds after `READY`.
    pub(crate) after_ms: u64,
    /// Dispatch name.
    pub(crate) t: String,
    /// File under `fixtures/gateway`; its `d` is sent (the whole file if it is not a frame).
    pub(crate) fixture: String,
}

/// One dispatch of the timeline, ready to send.
#[derive(Clone, Debug)]
pub(crate) struct Scheduled {
    pub(crate) after: Duration,
    pub(crate) t: String,
    pub(crate) d: Value,
}

/// A dispatch every connected gateway session must send (the echo of a `POST messages`, a
/// voice change), or only the session `to`, or only the sessions of `persona` (an account's
/// own events: its settings, its read states, its new DMs).
#[derive(Clone, Debug)]
pub(crate) struct Broadcast {
    pub(crate) t: String,
    pub(crate) d: Value,
    pub(crate) to: Option<u64>,
    pub(crate) persona: Option<PersonaId>,
}

/// What can change while the server runs.
#[derive(Debug, Default)]
pub(crate) struct Mutable {
    /// Messages per channel, oldest first.
    pub(crate) history: HashMap<Snowflake, Vec<(Snowflake, Value)>>,
    /// The highest message id handed out or loaded so far.
    pub(crate) last_id: u64,
    /// DMs created with `POST /users/@me/channels`, by recipient.
    pub(crate) created_dms: HashMap<Snowflake, Value>,
    /// Channels created while the server runs (group DMs, threads) and their guild.
    pub(crate) extra_channels: HashMap<Snowflake, Option<Snowflake>>,
    /// Guild channels and categories created with `POST /guilds/{id}/channels`, oldest
    /// first (`guild_channels.rs`); later `READY`s list them with their guild.
    pub(crate) created_channels: Vec<Value>,
    /// Text chat state.
    pub(crate) chat: ChatState,
    /// Notification settings per guild.
    pub(crate) guild_settings: GuildSettings,
    /// DM pins and acknowledged read states.
    pub(crate) social: Social,
    /// Invites, and the guilds joined, created and left.
    pub(crate) membership: Membership,
    /// The user's notes on others, by user.
    pub(crate) notes: BTreeMap<Snowflake, String>,
    /// Reports filed, bodies as sent.
    pub(crate) reports: Vec<Value>,
    /// Guild settings, roles and channel positions as administration changed them.
    pub(crate) admin: AdminState,
    /// The user's `mention_flags`, as `PATCH /users/@me` changed it (`shell.rs`).
    pub(crate) mention_flags: u64,
    /// The profile as `PATCH /users/@me` and the remote steps changed it (`profile_edit.rs`).
    pub(crate) profile: ProfileState,
    /// The community profiles as `PATCH /guilds/{g}/members/@me` changed them
    /// (`member_profile.rs`).
    pub(crate) member_profile: crate::member_profile::MemberProfileState,
    /// The scenario's clock and the refusal of the next settings write (`settings.rs`).
    pub(crate) settings: SettingsState,
    /// Sessions, the token, two-factor, the recovery kit, passkeys, authorized apps
    /// (`account.rs`).
    pub(crate) account: AccountState,
    /// Exports (`data_requests.rs`).
    pub(crate) data_requests: crate::data_requests::DataRequests,
    /// The user settings of the personas other than the first, as they changed them.
    pub(crate) persona_settings: HashMap<PersonaId, Value>,
    /// Banners, fonts, blocklists and what members wear (`cosmetics.rs`).
    pub(crate) cosmetics: crate::cosmetics::CosmeticsState,
    /// DMs opened while the server runs by a persona other than the first, or with one.
    pub(crate) persona_dms: Vec<crate::personas::PairDm>,
}

/// Everything the HTTP and gateway handlers serve.
#[derive(Debug)]
pub(crate) struct World {
    /// `/api/.well-known/fluxer`, with the endpoints pointing at this server.
    pub(crate) well_known: Value,
    /// Whether the server has the soundboard and says so (`[voice] soundboard`, #1407).
    pub(crate) soundboard: crate::voice::SoundboardServer,
    /// Whether the server has member cosmetics, and what of them does not change
    /// (`[cosmetics]`, `cosmetics.rs`).
    pub(crate) cosmetics: crate::cosmetics::Cosmetics,
    /// Community tags (`[guild_tags]`, `guild_tags.rs`); `None` on a server without them.
    pub(crate) guild_tags: Option<std::sync::Arc<crate::guild_tags::GuildTags>>,
    /// Unread counts (`[unread_counts]`, `unread_counts.rs`); `None` on a scenario without the
    /// table (no capability, the store's timeline changes as before).
    pub(crate) unread_counts: Option<std::sync::Arc<crate::unread_counts::UnreadCounts>>,
    /// Whether the server has message retention and says so (the scenario's
    /// `message_retention`, `message_retention.rs`).
    pub(crate) message_retention: bool,
    /// Whether the server has game icons, their files and the race's clock
    /// (`[activity] game_icons`, `game_icons.rs`).
    pub(crate) game_icons: crate::game_icons::GameIcons,
    /// How many `GET /soundboard-default-sounds` still answer 502 (`[voice]
    /// default_sounds_failures`).
    pub(crate) default_sounds_failures: AtomicU64,
    /// Answer of a successful login; the user is the one of `ready.json`.
    pub(crate) login_ok: Value,
    /// Answer of the `mfa` login.
    pub(crate) login_mfa: Value,
    /// The ticket inside `login_mfa`.
    pub(crate) mfa_ticket: String,
    /// How `POST /auth/register` is answered.
    pub(crate) registration: RegistrationAnswer,
    /// The recovery routes (`recovery.rs`).
    pub(crate) recovery: crate::recovery::RecoveryServer,
    /// The browser sign-in's hand-offs (`handoff.rs`, #1534).
    pub(crate) handoffs: crate::handoff::HandoffServer,
    /// `/users/@me`: the user of `ready.json`.
    pub(crate) me: Value,
    /// `d` of `HELLO`.
    pub(crate) hello: Value,
    /// `d` of `READY`, without the voice states (they are live: [`World::ready`]) and, as the
    /// real server sends it, without any member but the user's own.
    ready: Value,
    /// Every member and presence of the fixtures, for the member lists.
    pub(crate) members: Members,
    /// The members' statuses changed while the server runs.
    pub(crate) member_statuses: MemberStatuses,
    /// The members whose list row changed while the server runs (member cosmetics).
    pub(crate) member_rows: MemberRowChanges,
    /// Every op 14 member list request received.
    pub(crate) member_list_requests: MemberListRequests,
    /// Sessions kept for a `RESUME`, and the cutting of connections.
    pub(crate) connections: Connections,
    /// Voice states, sounds, calls and the voice script.
    pub(crate) voice: Voice,
    /// `GET /channels/{id}/rtc-regions`.
    pub(crate) rtc_regions: Value,
    /// The scenario's dispatches, in sending order.
    pub(crate) timeline: Vec<Scheduled>,
    /// Dispatches caused by REST calls, to every gateway session.
    pub(crate) dispatches: broadcast::Sender<Broadcast>,
    /// Changes (its sender is dropped) when the server goes away.
    pub(crate) shutdown: watch::Receiver<()>,
    /// This server's base URL.
    pub(crate) instance: Url,
    /// Text chat: what does not change.
    pub(crate) chat: Chat,
    /// The author of sent messages, as a partial user.
    pub(crate) author: Value,
    /// Every known channel and the guild it is in (`None` for DMs).
    channels: HashMap<Snowflake, Option<Snowflake>>,
    /// `GET /users/{id}/profile`.
    profiles: Profiles,
    /// The signed-in user.
    pub(crate) me_id: Snowflake,
    /// The users of `READY`, as partial users.
    pub(crate) users: HashMap<Snowflake, Value>,
    /// The DMs of `READY`.
    private_channels: Vec<Value>,
    /// The user's presence as others see it.
    pub(crate) presence: Presence,
    /// Large guilds and their passive sync.
    pub(crate) passive: Passive,
    /// `POST /read-states/ack` answers 404.
    pub(crate) legacy_ack: bool,
    /// `GET /reports/flows/message`, when the scenario has one.
    pub(crate) report_flow: Option<Value>,
    /// The scenario's administration steps (`[[serveradmin.step]]`).
    pub(crate) admin_steps: AdminSteps,
    /// `[profile]` of the scenario (its defaults without one).
    pub(crate) profile_config: ProfileConfig,
    /// `[community_profile]` of the scenario (its defaults without one: no per-community
    /// profiles, as the server's default).
    pub(crate) community_profile: crate::member_profile::CommunityProfileConfig,
    /// `[settings]` of the scenario (its defaults without one).
    pub(crate) settings_config: SettingsConfig,
    /// Ids of gateway sessions.
    next_session: AtomicU64,
    /// This world among those of its [`TokenRegistry`].
    pub(crate) world_id: WorldId,
    /// The tokens of every world this one runs beside.
    pub(crate) tokens: TokenRegistry,
    /// The logins of this world; the first is the scenario's own user.
    personas: Vec<Persona>,
    /// What reached this world, and with which token.
    pub(crate) request_log: RequestLog,
    /// Where this world sends a client to another world (the security tests' steps).
    pub(crate) elsewhere: crate::http::Elsewhere,
    mutable: Mutex<Mutable>,
}

impl World {
    /// Loads `scenarios/<scenario>.toml` and every fixture it needs from `fixtures_dir`.
    /// `instance` is this server's own base URL; `tokens` the registry of the worlds it runs
    /// beside (its own when alone).
    pub(crate) fn load(
        fixtures_dir: &Path,
        scenario: &str,
        instance: &Url,
        shutdown: watch::Receiver<()>,
        tokens: TokenRegistry,
    ) -> Result<Self, Error> {
        let (scenario, scenario_path) = Scenario::read(fixtures_dir, scenario)?;
        let instance_config = scenario.instance.clone().unwrap_or_default();

        let ready_path = fixtures_dir.join("gateway").join(&scenario.ready);
        let mut ready = payload(read_json(&ready_path)?);
        if let Some(locale) = &scenario.locale {
            ready["user_settings"]["locale"] = Value::String(locale.clone());
        }
        let daily = scenario.dailyuse.clone().unwrap_or_default();
        for name in &daily.guilds {
            add_guild(&fixtures_dir.join(name), &mut ready)?;
        }
        let admin_config = scenario.serveradmin.clone().unwrap_or_default();
        prepare_ready(fixtures_dir, &scenario_path, &admin_config, &mut ready)?;
        // `[textchat.slowmode]`, before anything copies READY's channels.
        if let Some(textchat) = &scenario.textchat {
            crate::chat::apply_slowmode(&mut ready, &textchat.slowmode);
        }
        let mut cosmetics = crate::cosmetics::load(
            fixtures_dir,
            &scenario_path,
            scenario.cosmetics.as_ref(),
            &mut ready,
        )?;
        if let Some(generate) = scenario.members.as_ref().and_then(|m| m.generate.as_ref()) {
            crate::member_list::generate(generate, &mut ready).map_err(|reason| {
                Error::Fixture {
                    path: scenario_path.clone(),
                    reason,
                }
            })?;
        }
        for mute in &daily.expiring_mutes {
            let at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|now| i64::try_from(now.as_millis()).ok())
                .and_then(|now| {
                    Timestamp::from_unix_millis(now + i64::try_from(mute.after_ms).ok()?)
                });
            let set =
                at.is_some_and(|at| set_mute_end(&mut ready, mute.guild_id, mute.channel_id, at));
            if !set {
                return Err(Error::Fixture {
                    path: scenario_path,
                    reason: format!(
                        "no timed mute of channel {} in guild {} to make expire",
                        mute.channel_id, mute.guild_id
                    ),
                });
            }
        }
        let community_profile = scenario.community_profile.clone().unwrap_or_default();
        community_profile
            .prepare_ready(&mut ready)
            .map_err(|reason| Error::Fixture {
                path: scenario_path.clone(),
                reason,
            })?;
        let mut typed: ReadyPayload = typed(&ready_path, &ready)?;
        // Members arrive as `{"id"}` with the users beside them, as the server sends them.
        typed.resolve_users();
        let me = ready.get("user").cloned().unwrap_or(Value::Null);
        let me_id = typed.user.id;
        let mut directory = Directory::default();
        let activity = scenario.activity.clone().unwrap_or_default();
        let activities_on = activity.presence_activities;
        let game_icons_on = activities_on && activity.game_icons;
        let mut members = Members::new(
            me_id,
            activities_on,
            &scenario.member_list.clone().unwrap_or_default(),
        );
        members.presences(&typed.presences);
        members.fixture_extras(&ready["presences"]);
        for guild in ready["guilds"].as_array().into_iter().flatten() {
            members.fixture_extras(&guild["presences"]);
        }
        let author = to_value(&ready_path, &typed.user.partial())?;

        let mut channels: HashMap<Snowflake, Option<Snowflake>> = HashMap::new();
        let mut authors: HashMap<Snowflake, Vec<Value>> = HashMap::new();
        for guild in &typed.guilds {
            index_guild(&ready_path, guild, &mut channels, &mut authors)?;
            directory.guild(guild);
            members.ready_guild(guild);
        }
        let large_guilds = typed
            .guilds
            .iter()
            .filter(|guild| guild.member_count > LARGE_GUILD_MEMBER_COUNT)
            .map(|guild| LargeGuild {
                id: guild.id,
                channels: guild
                    .channels
                    .iter()
                    .filter(|channel| channel.r#type == ChannelType::GuildText)
                    .map(|channel| (channel.id, channel.last_message_id))
                    .collect(),
                authors: authors
                    .get(&guild.id)
                    .map(|users| {
                        users
                            .iter()
                            .filter(|user| user["id"] != json!(typed.user.id))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default(),
            })
            .collect();
        // Administration starts from every member, before they are stripped.
        let admin = AdminState::load(fixtures_dir, &admin_config, &ready)?;
        if let Some(guilds) = ready.get_mut("guilds").and_then(Value::as_array_mut) {
            for guild in guilds {
                members.strip(guild);
            }
        }
        for channel in &typed.private_channels {
            channels.insert(channel.id, None);
            directory.dm(channel, me_id);
        }
        let mut personas = vec![Persona::first(instance_config.login.clone(), me_id)];
        let mut persona_tokens = Vec::with_capacity(scenario.personas.len());
        for config in &scenario.personas {
            let loaded = Persona::load(fixtures_dir, config)?;
            if let Some(own) = &loaded.persona.own {
                // The persona's DMs are channels of this world too.
                for dm in own
                    .dms
                    .iter()
                    .filter_map(|dm| crate::chat::snowflake(&dm["id"]))
                {
                    channels.entry(dm).or_insert(None);
                }
            }
            persona_tokens.push((loaded.token, PersonaId(personas.len())));
            personas.push(loaded.persona);
        }
        serve_ready_activities(&mut ready, activities_on, game_icons_on);

        let mut timeline = Vec::with_capacity(scenario.events.len());
        let mut last_id = 0;
        for event in &scenario.events {
            let path = fixtures_dir.join("gateway").join(&event.fixture);
            let mut d = payload(read_json(&path)?);
            match GatewayEvent::from_dispatch(&event.t, d.clone()) {
                Ok(GatewayEvent::GuildCreate(guild)) => {
                    cosmetics.cosmetics.guild_created(&mut d);
                    index_guild(&path, &guild, &mut channels, &mut authors)?;
                    directory.guild(&guild);
                    members.created_guild(&guild);
                    members.created_extras(guild.id, &d["presences"]);
                    members.strip(&mut d);
                }
                Ok(GatewayEvent::MessageCreate(message)) => last_id = last_id.max(message.id.0),
                Ok(_) => {}
                Err(error) => {
                    return Err(Error::Fixture {
                        path,
                        reason: error.to_string(),
                    });
                }
            }
            if event.t == "PRESENCE_UPDATE" {
                serve_fixture_presence(&mut d, activities_on);
            }
            timeline.push(Scheduled {
                after: Duration::from_millis(event.after_ms),
                t: event.t.clone(),
                d,
            });
        }
        // Stable: events with the same `after_ms` keep their order in the file.
        timeline.sort_by_key(|event| event.after);

        let mut history = HashMap::new();
        for wanted in &scenario.messages {
            let Some(guild) = channels.get(&wanted.channel_id) else {
                return Err(Error::Fixture {
                    path: scenario_path,
                    reason: format!("channel {} is not in ready.json", wanted.channel_id),
                });
            };
            let members = guild.and_then(|guild| authors.get(&guild));
            let fallback = [author.clone()];
            let members = members.map_or(&fallback[..], Vec::as_slice);
            let messages = generate(wanted, members).ok_or_else(|| Error::Fixture {
                path: scenario_path.clone(),
                reason: format!(
                    "the history of channel {} would start before the Fluxer epoch",
                    wanted.channel_id
                ),
            })?;
            if let Some((newest, _)) = messages.last() {
                last_id = last_id.max(newest.0);
            }
            history.insert(wanted.channel_id, messages);
        }

        let mut well_known = read_json(&fixtures_dir.join(&instance_config.well_known))?;
        point_endpoints_at(&mut well_known, instance);
        if let Some(profile) = &scenario.profile {
            profile.check().map_err(|reason| Error::Fixture {
                path: scenario_path.clone(),
                reason,
            })?;
            crate::profile_edit::announce_limits(&mut well_known, profile);
        }
        if scenario.community_profile.is_some() {
            crate::member_profile::announce_limits(&mut well_known, &community_profile);
        }
        let registration = RegistrationAnswer::load(
            fixtures_dir,
            scenario.registration.as_ref(),
            &mut well_known,
        )?;
        let recovery =
            crate::recovery::RecoveryServer::load(scenario.recovery.as_ref(), &mut well_known);
        let profile_config = scenario.profile.clone().unwrap_or_default();
        let config = scenario.textchat.unwrap_or_default();
        if config.presigned {
            well_known["features"]["presigned_attachment_uploads"] = json!(true);
        }
        if let Some(limit) = config.voice_message_limit {
            crate::chat::announce_voice_message_limit(&mut well_known, limit);
        }
        if activities_on {
            well_known["features"][PRESENCE_ACTIVITIES] = json!(true);
        }
        if game_icons_on {
            well_known["features"][crate::game_icons::GAME_ICONS] = json!(true);
        }
        if scenario
            .voice
            .as_ref()
            .is_some_and(VoiceConfig::entrance_sounds_enabled)
        {
            crate::voice::enable_entrance_sounds(&mut well_known);
        }
        let soundboard = scenario
            .voice
            .as_ref()
            .map(VoiceConfig::soundboard)
            .unwrap_or_default();
        soundboard.announce(&mut well_known);
        crate::cosmetics::announce(
            cosmetics.cosmetics.advertised(),
            &mut well_known,
            &mut ready,
        );
        crate::cosmetics::announce_personal(
            cosmetics.cosmetics.personal_advertised(),
            &mut well_known,
            &mut ready,
        );
        crate::cosmetics::announce_flags(
            cosmetics.cosmetics.flags_advertised(),
            &mut well_known,
            &mut ready,
        );
        crate::cosmetics::announce_presets(
            cosmetics.cosmetics.presets_advertised(),
            &mut well_known,
            &mut ready,
        );
        let guild_tags =
            crate::guild_tags::load(fixtures_dir, scenario.guild_tags.as_ref(), me_id)?;
        if let Some(tags) = &guild_tags {
            crate::guild_tags::announce(&mut well_known, &mut ready);
            tags.decorate(&mut ready);
        }
        if scenario.message_retention {
            crate::message_retention::announce(&mut well_known);
        }
        let unread_counts =
            crate::unread_counts::load(&scenario_path, scenario.unread_counts.as_ref(), &ready)?;
        if let Some(counts) = &unread_counts {
            crate::unread_counts::announce(counts, &mut well_known, &mut ready);
        }
        let default_sounds_failures = scenario
            .voice
            .as_ref()
            .map_or(0, VoiceConfig::default_sounds_failures);
        let ChatLoad {
            mut chat,
            state: chat_state,
            history: chat_history,
        } = ChatLoad::load(
            fixtures_dir,
            &scenario_path,
            config,
            &ready,
            &well_known,
            instance.as_str(),
        )?;
        for event in timeline
            .iter()
            .filter(|event| event.t == "GUILD_EMOJIS_UPDATE")
        {
            chat.guild_emojis_updated(&event.d);
        }
        // Threads beyond READY's (posts, threads the user did not join) are channels too.
        for (id, thread) in &chat_state.threads {
            if let Some(guild) = thread["guild_id"].as_str().and_then(|g| g.parse().ok()) {
                channels.entry(*id).or_insert(Some(guild));
            }
        }
        let mut chat_history = chat_history;
        if let Some(name) = &daily.history {
            let path = fixtures_dir.join(name);
            let file = read_json(&path)?;
            let invite_base = format!("{instance}invite/");
            for message in file["messages"].as_array().into_iter().flatten() {
                let typed: Message = self::typed(&path, message)?;
                let mut message = message.clone();
                rewrite_invite_links(&mut message, &invite_base);
                chat_history.push((typed.channel_id, typed.id, message));
            }
        }
        for (channel, id, message) in chat_history {
            if !channels.contains_key(&channel) {
                return Err(Error::Fixture {
                    path: scenario_path,
                    reason: format!("message {id} is in channel {channel}, which READY lacks"),
                });
            }
            last_id = last_id.max(id.0);
            let messages: &mut Vec<(Snowflake, Value)> = history.entry(channel).or_default();
            let at = messages.partition_point(|(known, _)| *known < id);
            messages.insert(at, (id, message));
        }

        let login_ok_path = fixtures_dir.join(&instance_config.login_ok);
        let mut login_ok = read_json(&login_ok_path)?;
        let token = string_field(&login_ok_path, &login_ok, "token")?;
        login_ok["user_id"] = json!(typed.user.id);
        login_ok["user"] = author.clone();

        let login_mfa_path = fixtures_dir.join("rest/login_mfa.json");
        let login_mfa = read_json(&login_mfa_path)?;
        let mfa_ticket = string_field(&login_mfa_path, &login_mfa, "ticket")?;

        let rtc_regions_path = fixtures_dir.join("rest/rtc_regions.json");
        let rtc_regions = read_json(&rtc_regions_path)?;
        self::typed::<Vec<RtcRegion>>(&rtc_regions_path, &rtc_regions)?;

        let hello = payload(read_json(&fixtures_dir.join("gateway/hello.json"))?);
        let mut profiles = Profiles::load(fixtures_dir)?;
        for name in &daily.profiles {
            profiles.add(&fixtures_dir.join(name))?;
        }
        let notes = match &daily.notes {
            Some(name) => {
                let path = fixtures_dir.join(name);
                self::typed::<BTreeMap<Snowflake, String>>(&path, &read_json(&path)?)?
            }
            None => BTreeMap::new(),
        };
        let report_flow = match &daily.report_flow {
            Some(name) => {
                let path = fixtures_dir.join(name);
                let flow = read_json(&path)?;
                self::typed::<fluxer_proto::models::ReportFlow>(&path, &flow)?;
                Some(flow)
            }
            None => None,
        };
        let membership = Membership::load(fixtures_dir, &scenario_path, &daily.invites, &ready)?;
        let mut users: HashMap<Snowflake, Value> = typed
            .users
            .iter()
            .filter_map(|user| Some((user.id, serde_json::to_value(user).ok()?)))
            .collect();
        for persona in &personas {
            if let Some(own) = &persona.own {
                users
                    .entry(persona.user_id)
                    .or_insert_with(|| own.author.clone());
            }
        }
        let private_channels = ready
            .get("private_channels")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (dispatches, _) = broadcast::channel(DISPATCH_BACKLOG);
        let game_icons = crate::game_icons::GameIcons::load(fixtures_dir, game_icons_on)?;
        let presence = Presence::new(
            author.clone(),
            &ready["user_settings"],
            fixtures_dir,
            &scenario_path,
            &activity,
        )?;
        let guild_settings = GuildSettings::load(&ready);
        let social = Social::load(&ready);
        let voice = Voice::load(
            fixtures_dir,
            &scenario_path,
            scenario.voice.unwrap_or_default(),
            directory,
            me_id,
            instance,
            dispatches.clone(),
        )?;

        let mention_flags = crate::shell::initial_mention_flags(&me);
        let settings_config = scenario.settings.unwrap_or_default();
        let clock_ms = settings_config.check().map_err(|reason| Error::Fixture {
            path: scenario_path.clone(),
            reason,
        })?;
        let list = |name: &str| -> Result<Vec<Value>, Error> {
            let path = fixtures_dir.join(name);
            let value = read_json(&path)?;
            match value {
                Value::Array(items) => Ok(items),
                _ => Err(Error::Fixture {
                    path,
                    reason: "not a JSON array".to_owned(),
                }),
            }
        };
        let sessions = list(&settings_config.sessions)?;
        self::typed::<Vec<fluxer_proto::models::AuthSession>>(
            &fixtures_dir.join(&settings_config.sessions),
            &Value::Array(sessions.clone()),
        )?;
        let passkeys = list(&settings_config.passkeys)?;
        self::typed::<Vec<fluxer_proto::models::Passkey>>(
            &fixtures_dir.join(&settings_config.passkeys),
            &Value::Array(passkeys.clone()),
        )?;
        let authorizations = list(&settings_config.authorizations)?;
        self::typed::<Vec<fluxer_proto::models::OAuth2Authorization>>(
            &fixtures_dir.join(&settings_config.authorizations),
            &Value::Array(authorizations.clone()),
        )?;
        // The tokens the server accepts at first: the first persona's (from its login answer,
        // `rest/login_ok.json`) and every other persona's.
        let world_id = tokens.new_world();
        let mut live = BTreeMap::new();
        for (token, persona) in std::iter::once((token, PersonaId::FIRST)).chain(persona_tokens) {
            tokens.register(world_id, &token);
            live.insert(token, persona);
        }
        let mut account = AccountState::new(
            live,
            sessions,
            passkeys,
            authorizations,
            settings_config.recovery_kit.then_some(clock_ms),
        );
        if admin.sudo.has_2fa() {
            account.start_with_authenticator();
        }
        Ok(Self {
            well_known,
            soundboard,
            cosmetics: cosmetics.cosmetics,
            guild_tags,
            unread_counts,
            message_retention: scenario.message_retention,
            game_icons,
            default_sounds_failures: AtomicU64::new(default_sounds_failures),
            login_ok,
            login_mfa,
            mfa_ticket,
            registration,
            recovery,
            handoffs: crate::handoff::HandoffServer::default(),
            me,
            hello,
            ready,
            members,
            member_statuses: MemberStatuses::default(),
            member_rows: MemberRowChanges::default(),
            member_list_requests: MemberListRequests::default(),
            connections: Connections::default(),
            voice,
            rtc_regions,
            timeline,
            dispatches,
            shutdown,
            instance: instance.clone(),
            chat,
            author,
            channels,
            profiles,
            me_id,
            users,
            private_channels,
            presence,
            passive: Passive::new(
                large_guilds,
                Duration::from_millis(daily.passive_interval_ms),
            ),
            legacy_ack: daily.legacy_ack,
            report_flow,
            admin_steps: AdminSteps::new(&admin_config),
            profile_config,
            community_profile,
            settings_config,
            next_session: AtomicU64::new(1),
            world_id,
            tokens,
            personas,
            request_log: RequestLog::default(),
            elsewhere: crate::http::Elsewhere::default(),
            mutable: Mutex::new(Mutable {
                history,
                last_id,
                created_dms: HashMap::new(),
                extra_channels: HashMap::new(),
                created_channels: Vec::new(),
                chat: chat_state,
                guild_settings,
                social,
                membership,
                notes,
                reports: Vec::new(),
                admin,
                mention_flags,
                profile: ProfileState::default(),
                member_profile: crate::member_profile::MemberProfileState::default(),
                settings: SettingsState::new(clock_ms),
                account,
                data_requests: crate::data_requests::DataRequests::default(),
                persona_settings: HashMap::new(),
                persona_dms: Vec::new(),
                cosmetics: cosmetics.state,
            }),
        })
    }

    /// A persona of this world.
    pub(crate) fn persona(&self, id: PersonaId) -> &Persona {
        // Ids come from this world's sessions, which only hold its own personas.
        self.personas.get(id.0).unwrap_or(&self.personas[0])
    }

    /// Every persona of this world, the first first.
    pub(crate) fn personas(&self) -> &[Persona] {
        &self.personas
    }

    /// The persona that signs in with `login`.
    pub(crate) fn persona_by_login(&self, login: &str) -> Option<PersonaId> {
        self.personas
            .iter()
            .position(|persona| persona.login == login)
            .map(PersonaId)
    }

    /// `d` of `READY` for a session of `persona` starting now: [`World::ready`] for the first
    /// persona; for another, its own `READY` with the guilds' current voice states and its
    /// settings as it changed them.
    pub(crate) fn ready_for(&self, persona: PersonaId) -> Value {
        let Some(own) = &self.persona(persona).own else {
            return self.ready();
        };
        let mut ready = own.ready.clone();
        for guild in ready
            .get_mut("guilds")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(id) = guild["id"].as_str().and_then(|id| id.parse().ok()) {
                guild["voice_states"] = json!(self.voice.guild_states(id));
                self.wear_in_voice_states(id, guild);
            }
        }
        ready["user_settings"] = self.persona_settings(persona);
        crate::cosmetics::announce_in_ready(self.cosmetics.advertised(), &mut ready);
        crate::cosmetics::announce_personal_in_ready(
            self.cosmetics.personal_advertised(),
            &mut ready,
        );
        crate::cosmetics::announce_flags_in_ready(self.cosmetics.flags_advertised(), &mut ready);
        crate::cosmetics::announce_presets_in_ready(
            self.cosmetics.presets_advertised(),
            &mut ready,
        );
        self.personal_ready_flags(&mut ready);
        if let Some(tags) = &self.guild_tags {
            crate::guild_tags::announce_in_ready(&mut ready);
            tags.decorate(&mut ready);
        }
        if let Some(counts) = &self.unread_counts {
            crate::unread_counts::announce_in_ready(counts, &mut ready);
        }
        if self.message_retention {
            crate::message_retention::fill(&mut ready);
        }
        ready
    }

    /// The user settings of `persona` (`GET /users/@me/settings`).
    pub(crate) fn persona_settings(&self, persona: PersonaId) -> Value {
        let mutable = self.lock();
        match &self.persona(persona).own {
            None => mutable.chat.settings.clone(),
            Some(own) => mutable
                .persona_settings
                .get(&persona)
                .cloned()
                .unwrap_or_else(|| own.settings()),
        }
    }

    /// `PATCH /users/@me/settings` of a persona other than the first: the changes merged into
    /// its settings, which come back.
    pub(crate) fn write_persona_settings(&self, persona: PersonaId, body: &Value) -> Value {
        let mut settings = self.persona_settings(persona);
        if let (Some(settings), Some(changes)) = (settings.as_object_mut(), body.as_object()) {
            for (key, value) in changes {
                settings.insert(key.clone(), value.clone());
            }
        }
        self.lock()
            .persona_settings
            .insert(persona, settings.clone());
        settings
    }

    /// `d` of `READY` for a session starting now: each guild with its current voice states.
    pub(crate) fn ready(&self) -> Value {
        let mut ready = self.ready.clone();
        if let Some(guilds) = ready.get_mut("guilds").and_then(Value::as_array_mut) {
            self.lock().membership.ready_guilds(guilds);
        }
        if let Some(guilds) = ready.get_mut("guilds").and_then(Value::as_array_mut) {
            for guild in guilds {
                let Some(id) = guild
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| id.parse::<Snowflake>().ok())
                else {
                    continue;
                };
                guild["voice_states"] = json!(self.voice.guild_states(id));
                self.wear_in_voice_states(id, guild);
                // Settings, roles and channel positions as administration changed them.
                self.lock().admin.overlay(guild);
                // The channels created since the fixture (#663).
                let created = self.created_channels_of(&self.lock(), id);
                if let Some(channels) = guild.get_mut("channels").and_then(Value::as_array_mut) {
                    channels.extend(created);
                }
                // Only a guild whose payload has the key is thread-enabled.
                if guild.get("threads").is_some() {
                    guild["threads"] = json!(self.ready_threads(id));
                }
            }
        }
        self.personal_ready_flags(&mut ready);
        let mutable = self.lock();
        crate::shell::overlay_user(&mut ready["user"], mutable.mention_flags);
        // The profile as saved since (`profile_edit.rs`), as `GET /users/@me` has it (#1104).
        mutable.profile.overlay_user(&mut ready["user"]);
        mutable.account.overlay_user(&mut ready["user"]);
        ready["user_settings"] = mutable.chat.settings.clone();
        ready["private_channels"] = json!(mutable.chat.private_channels());
        ready["relationships"] = json!(mutable.chat.ready_relationships());
        if ready.get("user_guild_settings").is_some() {
            ready["user_guild_settings"] = mutable.guild_settings.ready();
        }
        if ready.get("pinned_dms").is_some() {
            ready["pinned_dms"] = json!(mutable.social.pinned_dms);
        }
        let read_states = mutable.social.ready_read_states(&ready);
        ready["read_states"] = read_states;
        drop(mutable);
        if self.message_retention {
            crate::message_retention::fill(&mut ready);
        }
        ready
    }

    /// A guild of the `READY` fixture (whether or not the user has left it since).
    pub(crate) fn ready_guild(&self, guild: Snowflake) -> Option<&Value> {
        self.ready["guilds"]
            .as_array()?
            .iter()
            .find(|known| known["id"].as_str() == Some(guild.to_string().as_str()))
    }

    /// The row of `channel` in the `READY` fixture's `read_states`.
    pub(crate) fn ready_read_state(&self, channel: Snowflake) -> Option<&Value> {
        let id = channel.to_string();
        self.ready["read_states"]
            .as_array()?
            .iter()
            .find(|state| state["id"].as_str() == Some(id.as_str()))
    }

    /// A new gateway session id.
    pub(crate) fn new_session(&self) -> u64 {
        self.next_session.fetch_add(1, Ordering::Relaxed)
    }

    /// Whether `channel` exists in this scenario.
    pub(crate) fn has_channel(&self, channel: Snowflake) -> bool {
        self.guild_of(channel).is_some()
    }

    /// The guild of a known channel (`Some(None)` for a DM), also of a DM created while the
    /// server runs.
    pub(crate) fn guild_of(&self, channel: Snowflake) -> Option<Option<Snowflake>> {
        if let Some(guild) = self.channels.get(&channel) {
            return Some(*guild);
        }
        self.guild_of_in(&self.lock(), channel)
    }

    /// [`World::guild_of`] while the caller holds the lock.
    pub(crate) fn guild_of_in(
        &self,
        mutable: &Mutable,
        channel: Snowflake,
    ) -> Option<Option<Snowflake>> {
        if let Some(guild) = self.channels.get(&channel) {
            return Some(*guild);
        }
        if let Some(guild) = mutable.extra_channels.get(&channel) {
            return Some(*guild);
        }
        let created = mutable.created_dms.values().any(|dm| {
            dm.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id == channel.to_string())
        });
        created.then_some(None)
    }

    /// `GET /users/{id}/profile` ([`Profiles::answer`]).
    pub(crate) fn profile(&self, user: Snowflake, query: ProfileQuery) -> Option<Value> {
        let member = query
            .guild_id
            .and_then(|guild| self.members.member(guild, user));
        let mut profile = self.profiles.answer(user, self.me_id, query, member)?;
        self.overlay_profile(user, &mut profile);
        self.overlay_member_profile(user, query.guild_id, &mut profile);
        Some(profile)
    }

    /// The profile fixture of `user`, as loaded.
    pub(crate) fn fixture_profile(&self, user: Snowflake) -> Option<&Value> {
        self.profiles.get(user)
    }

    /// Whether `user` has a profile.
    pub(crate) fn profiles_has(&self, user: Snowflake) -> bool {
        self.profiles.has(user)
    }

    /// `POST /users/@me/channels` with `{recipient_id}`: the DM with that user, the one of
    /// `READY` or one created now (announced with `CHANNEL_CREATE`, as the server does).
    /// `None` for a user the fixtures do not know.
    pub(crate) fn open_dm(&self, recipient: Snowflake) -> Option<Value> {
        let existing = self.private_channels.iter().find(|channel| {
            channel.get("type") == Some(&json!(1))
                && channel
                    .get("recipients")
                    .and_then(Value::as_array)
                    .is_some_and(|recipients| {
                        recipients.len() == 1
                            && recipients[0].get("id") == Some(&json!(recipient.to_string()))
                    })
        });
        if let Some(existing) = existing {
            return Some(existing.clone());
        }
        let user = self.users.get(&recipient)?.clone();
        let channel = {
            let mut mutable = self.lock();
            if let Some(created) = mutable.created_dms.get(&recipient) {
                return Some(created.clone());
            }
            mutable.last_id = mutable.last_id.saturating_add(1 << TIMESTAMP_SHIFT);
            let channel = json!({
                "id": Snowflake(mutable.last_id).to_string(),
                "type": 1,
                "last_message_id": null,
                "recipients": [user],
            });
            mutable.created_dms.insert(recipient, channel.clone());
            channel
        };
        // The first persona's new DM: its own sessions only.
        self.dispatch_to(PersonaId::FIRST, "CHANNEL_CREATE", channel.clone());
        Some(channel)
    }

    /// One page of a channel's history, newest first, with the cursor semantics of the real
    /// endpoint: `before`/`after` exclude the cursor, `around` is centred on it.
    pub(crate) fn page(&self, channel: Snowflake, limit: usize, cursor: Cursor) -> Vec<Value> {
        let limit = limit.clamp(1, MAX_PAGE);
        let mutable = self.lock();
        let all: &[(Snowflake, Value)] = mutable.history.get(&channel).map_or(&[], Vec::as_slice);
        let window = match cursor {
            Cursor::Latest => &all[all.len().saturating_sub(limit)..],
            Cursor::Before(id) => {
                let end = all.partition_point(|(message, _)| *message < id);
                &all[end.saturating_sub(limit)..end]
            }
            Cursor::After(id) => {
                let start = all.partition_point(|(message, _)| *message <= id);
                &all[start..all.len().min(start + limit)]
            }
            Cursor::Around(id) => {
                let middle = all.partition_point(|(message, _)| *message < id);
                let start = middle.saturating_sub(limit / 2);
                &all[start..all.len().min(start + limit)]
            }
        };
        window
            .iter()
            .rev()
            .map(|(_, message)| message.clone())
            .collect()
    }

    /// Makes a `MESSAGE_CREATE` of the timeline part of its channel's history, so that a later
    /// fetch agrees with what the gateway said. Playing it again changes nothing.
    pub(crate) fn remember(&self, d: &Value) {
        let Ok(GatewayEvent::MessageCreate(message)) =
            GatewayEvent::from_dispatch("MESSAGE_CREATE", d.clone())
        else {
            return;
        };
        let mut mutable = self.lock();
        let messages = mutable.history.entry(message.channel_id).or_default();
        let at = messages.partition_point(|(id, _)| *id < message.id);
        if messages.get(at).is_none_or(|(id, _)| *id != message.id) {
            messages.insert(at, (message.id, d.clone()));
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Mutable> {
        // A panic while holding the lock cannot leave the maps half-updated in a way that
        // matters to a fixture server.
        self.mutable.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Which page of a history is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cursor {
    Latest,
    Before(Snowflake),
    After(Snowflake),
    Around(Snowflake),
}

/// Texts of generated messages when the scenario gives none.
const DEFAULT_CONTENTS: [&str; 8] = [
    "Morning! Anything new on the native client?",
    "The gateway reconnect logic survived a whole night of flaky wifi.",
    "Nice. Does it resume or identify again?",
    "Resume, unless the session timed out. **Zero** missed messages so far.",
    "I'll test the `--devserver` scenario after lunch.",
    "Scrolling back through history feels instant now.",
    "Remember to update the parity list when a setting lands.",
    "Sounds good, talk later.",
];

/// The history `wanted` describes, oldest first; `None` if it would reach before the epoch.
fn generate(wanted: &History, authors: &[Value]) -> Option<Vec<(Snowflake, Value)>> {
    let newest_ms = wanted.last_id.0 >> TIMESTAMP_SHIFT;
    let count = u64::from(wanted.count);
    let mut messages = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
    for index in 0..count {
        let age = count - 1 - index;
        let id = if age == 0 {
            wanted.last_id
        } else {
            let ms = newest_ms.checked_sub(age.checked_mul(wanted.interval_ms.max(1))?)?;
            Snowflake(ms << TIMESTAMP_SHIFT)
        };
        let content = if wanted.contents.is_empty() {
            pick(&DEFAULT_CONTENTS, index).map(|text| (*text).to_owned())
        } else {
            pick(&wanted.contents, index).cloned()
        };
        // Two messages in a row per author, so that grouped rows show up.
        let author = pick(authors, index / 2).cloned().unwrap_or(Value::Null);
        messages.push((
            id,
            message_json(id, wanted.channel_id, &author, &content.unwrap_or_default()),
        ));
    }
    Some(messages)
}

/// `items[index mod len]`, `None` only for an empty slice.
fn pick<T>(items: &[T], index: u64) -> Option<&T> {
    let len = u64::try_from(items.len()).ok()?;
    let at = usize::try_from(index.checked_rem(len)?).ok()?;
    items.get(at)
}

/// A default message as the REST API returns it.
pub(crate) fn message_json(
    id: Snowflake,
    channel: Snowflake,
    author: &Value,
    content: &str,
) -> Value {
    json!({
        "id": id,
        "channel_id": channel,
        "author": author,
        "type": 0,
        "flags": 0,
        "content": content,
        "timestamp": id.timestamp(),
        "edited_timestamp": null,
        "pinned": false,
        "mention_everyone": false,
        "tts": false,
        "mentions": [],
        "mention_roles": [],
        "attachments": [],
        "embeds": [],
    })
}

/// Adds a guild file of `[dailyuse] guilds` to `READY`: the guild, its users (those `READY`
/// does not have yet), presences and read states.
fn add_guild(path: &Path, ready: &mut Value) -> Result<(), Error> {
    let file = read_json(path)?;
    let invalid = |reason: &str| Error::Fixture {
        path: path.to_owned(),
        reason: reason.to_owned(),
    };
    if !file["guild"].is_object() {
        return Err(invalid("no `guild` object"));
    }
    let Some(guilds) = ready["guilds"].as_array_mut() else {
        return Err(invalid("READY has no `guilds` list"));
    };
    guilds.push(file["guild"].clone());
    for key in ["users", "presences", "read_states"] {
        if !ready[key].is_array() {
            ready[key] = json!([]);
        }
    }
    let known: std::collections::HashSet<String> = ready["users"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|user| user["id"].as_str().map(str::to_owned))
        .collect();
    for user in file["users"].as_array().into_iter().flatten() {
        if user["id"].as_str().is_some_and(|id| !known.contains(id))
            && let Some(users) = ready["users"].as_array_mut()
        {
            users.push(user.clone());
        }
    }
    for key in ["presences", "read_states"] {
        let extra = file[key].as_array().cloned().unwrap_or_default();
        if let Some(list) = ready[key].as_array_mut() {
            list.extend(extra);
        }
    }
    // The guild's notification settings, when the file has some and READY has the key.
    if let (Some(extra), Some(list)) = (
        file["user_guild_settings"].as_array(),
        ready["user_guild_settings"].as_array_mut(),
    ) {
        list.extend(extra.iter().cloned());
    }
    Ok(())
}

/// Records a guild's channels and the users that can author generated messages in it.
fn index_guild(
    path: &Path,
    guild: &GuildReadyData,
    channels: &mut HashMap<Snowflake, Option<Snowflake>>,
    authors: &mut HashMap<Snowflake, Vec<Value>>,
) -> Result<(), Error> {
    for channel in guild.channels.iter().chain(guild.threads.iter().flatten()) {
        channels.insert(channel.id, Some(guild.id));
    }
    let mut users = Vec::with_capacity(guild.members.len());
    // A member whose user is not in `READY.users` cannot author a message.
    for user in guild.members.iter().filter_map(|member| member.user.full()) {
        users.push(to_value(path, user)?);
    }
    if !users.is_empty() {
        authors.insert(guild.id, users);
    }
    Ok(())
}

/// Rewrites every URL under `endpoints` to this server: same path, `ws` for WebSocket
/// endpoints and `http` for the rest.
fn point_endpoints_at(well_known: &mut Value, instance: &Url) {
    let Some(endpoints) = well_known
        .get_mut("endpoints")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let authority = instance.authority();
    for endpoint in endpoints.values_mut() {
        let Some(original) = endpoint.as_str().and_then(|text| Url::parse(text).ok()) else {
            continue;
        };
        let scheme = if original.scheme().starts_with("ws") {
            "ws"
        } else {
            "http"
        };
        let path = original.path().trim_end_matches('/');
        *endpoint = json!(format!("{scheme}://{authority}{path}"));
    }
}

/// `d` of a recorded frame; a file that is not a frame is the payload itself.
/// `READY` as this server sends it: with game activity on, `gateway_features` lists
/// `presence_activities` and every presence has `activities`; off, neither. `game_icons`
/// (only with game activity) lists `game_icons` too; without it the entry is taken out of a
/// fixture that has it.
fn serve_ready_activities(ready: &mut Value, on: bool, game_icons: bool) {
    for presence in ready
        .get_mut("presences")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        serve_fixture_presence(presence, on);
    }
    let Some(ready) = ready.as_object_mut() else {
        return;
    };
    if on {
        let mut features: Vec<Value> = ready
            .get("gateway_features")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !features
            .iter()
            .any(|feature| feature == PRESENCE_ACTIVITIES)
        {
            features.push(json!(PRESENCE_ACTIVITIES));
        }
        let listed = features
            .iter()
            .any(|feature| feature == crate::game_icons::GAME_ICONS);
        if game_icons && !listed {
            features.push(json!(crate::game_icons::GAME_ICONS));
        } else if !game_icons {
            features.retain(|feature| feature != crate::game_icons::GAME_ICONS);
        }
        ready.insert("gateway_features".to_owned(), Value::Array(features));
    } else {
        ready.remove("gateway_features");
    }
}

pub(crate) fn payload(mut fixture: Value) -> Value {
    let is_frame = fixture
        .as_object()
        .is_some_and(|frame| frame.contains_key("op") && frame.contains_key("d"));
    if is_frame {
        fixture["d"].take()
    } else {
        fixture
    }
}

fn read(path: &Path) -> Result<String, Error> {
    std::fs::read_to_string(path).map_err(|source| Error::Read {
        path: path.to_owned(),
        source,
    })
}

/// `scenarios/<name>.toml` as a TOML table, with the scenario it `extends` merged under it.
fn read_scenario(fixtures_dir: &Path, name: &str, depth: u32) -> Result<toml::Table, Error> {
    let path = fixtures_dir.join("scenarios").join(format!("{name}.toml"));
    let text = read(&path)?;
    let mut table: toml::Table = toml::from_str(&text).map_err(|source| Error::Scenario {
        path: path.clone(),
        source: Box::new(source),
    })?;
    let Some(base) = table
        .get("extends")
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(table);
    };
    // `guild_tags` (#1530) extends `cosmetics_flags`, six deep down to `voice`.
    if depth >= 7 {
        return Err(Error::Fixture {
            path,
            reason: "scenarios extend each other too deeply".to_owned(),
        });
    }
    table.remove("extends");
    let mut merged = read_scenario(fixtures_dir, &base, depth + 1)?;
    merge(&mut merged, table);
    Ok(merged)
}

/// Merges `over` into `base`: tables key by key, anything else replaced.
fn merge(base: &mut toml::Table, over: toml::Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(base)), toml::Value::Table(over)) => merge(base, over),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

pub(crate) fn read_json(path: &Path) -> Result<Value, Error> {
    serde_json::from_str(&read(path)?).map_err(|source| Error::Json {
        path: path.to_owned(),
        source,
    })
}

/// Checks that a fixture has the shape the client's own types expect.
pub(crate) fn typed<T: DeserializeOwned>(path: &Path, value: &Value) -> Result<T, Error> {
    T::deserialize(value).map_err(|source| Error::Json {
        path: path.to_owned(),
        source,
    })
}

pub(crate) fn to_value<T: serde::Serialize>(path: &Path, value: &T) -> Result<Value, Error> {
    serde_json::to_value(value).map_err(|source| Error::Json {
        path: path.to_owned(),
        source,
    })
}

pub(crate) fn string_field(path: &Path, value: &Value, field: &str) -> Result<String, Error> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| Error::Fixture {
            path: PathBuf::from(path),
            reason: format!("no string member {field:?}"),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(count: u32) -> History {
        History {
            channel_id: Snowflake(7),
            count,
            last_id: Snowflake((1_000_000 << TIMESTAMP_SHIFT) | 5),
            interval_ms: 1_000,
            contents: vec!["a".to_owned(), "b".to_owned()],
        }
    }

    #[test]
    fn generated_history_is_strictly_ascending_and_ends_at_last_id() {
        let wanted = history(40);
        let messages = generate(&wanted, &[json!({"id": "1"}), json!({"id": "2"})]).unwrap();
        assert_eq!(messages.len(), 40);
        assert!(messages.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert_eq!(messages[39].0, wanted.last_id);
        assert_eq!(messages[0].1["content"], "a");
        assert_eq!(messages[1].1["content"], "b");
        assert_eq!(messages[0].1["author"]["id"], "1");
        assert_eq!(messages[2].1["author"]["id"], "2");
    }

    #[test]
    fn history_before_the_epoch_is_refused_not_wrapped() {
        let mut wanted = history(3);
        wanted.interval_ms = u64::MAX;
        assert!(generate(&wanted, &[]).is_none());
        wanted.interval_ms = 600_000;
        assert!(generate(&wanted, &[]).is_none());
    }

    #[test]
    fn endpoints_are_rewritten_to_the_server() {
        let mut well_known = json!({"endpoints": {
            "api": "https://fluxer.example/api",
            "gateway": "wss://fluxer.example/gateway",
            "webapp": "https://fluxer.example",
            "upload_relay": null,
        }});
        point_endpoints_at(
            &mut well_known,
            &Url::parse("http://127.0.0.1:4100").unwrap(),
        );
        assert_eq!(
            well_known["endpoints"],
            json!({
                "api": "http://127.0.0.1:4100/api",
                "gateway": "ws://127.0.0.1:4100/gateway",
                "webapp": "http://127.0.0.1:4100",
                "upload_relay": null,
            })
        );
    }

    #[test]
    fn payload_unwraps_frames_only() {
        assert_eq!(
            payload(json!({"op": 0, "d": {"x": 1}, "s": 2, "t": "X"})),
            json!({"x": 1})
        );
        assert_eq!(payload(json!({"x": 1})), json!({"x": 1}));
    }
}

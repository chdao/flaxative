//! [`PresenceState`]: who is online and with which custom status, and the user's own
//! presence ([`OwnPresence`]).
//!
//! # The user's own presence (Daily use spec §3.3, §6.2 "Status")
//!
//! As the original (`feat/presence/state/LocalPresence.ts`, `feat/user/state/StatusExpiry.ts`,
//! `feat/user/state/CustomStatus.ts`, `feat/ui/state/Idle.ts`):
//!
//! - The chosen status, its reset and the custom status come from the user settings
//!   (`READY`, `USER_SETTINGS_UPDATE`, the answer to a settings `PATCH`).
//! - [`UserAction::SetStatus`] writes `{status, status_resets_at, status_resets_to}` (both
//!   `null` without a duration, else the end and `"online"`); [`UserAction::SetCustomStatus`]
//!   writes `{custom_status}` (`null` clears it). Nothing else goes in those `PATCH`es. Both
//!   are shown at once and undone when the write fails.
//! - A timer at `status_resets_at` writes the status back to `status_resets_to` (online when
//!   unset), with both reset fields `null`; a reset already due when the settings arrive is
//!   written at once.
//! - [`CoreEvent::Idle`] reports the time since the last input: after [`IDLE_AFTER`] the
//!   presence says `idle`, but only over a chosen `online`; after the account's
//!   `afk_timeout` it says `afk`.
//! - Deviation (#1008): the user's own voice, sent in a call, is activity too. Every event
//!   during which [`Voice::transmitting_voice`](crate::voice::Voice::transmitting_voice)
//!   holds marks the store's time as the last speech, and idle and `afk` count from the
//!   later of the last input and the last speech. Sitting in a call silent, muted or
//!   deafened is not activity. The original (`Idle.ts`) counts input only.
//! - Op 3 (`{status, afk, mobile: false, custom_status}`) goes out through
//!   [`Effect::SendGateway`] whenever that computed presence changes, connected or not, and
//!   never twice the same, except once after every `READY` (#1154 review: a frame handed over
//!   between IDENTIFY and READY is dropped by the machine). The gateway machine remembers
//!   the last one, puts it in `IDENTIFY` and sends it again after `RESUMED`.
//! - Deviation (#1154): every op 3 waits for the gateway's budget ([`OP3_BUDGET`], counted by
//!   the store per connection, [`OP3_MARGIN`] added). One that does not fit is held, neither
//!   sent nor `last_sent`, and a one-shot sends the frame wanted when a slot frees; the last
//!   slot is kept for [removals](is_removal). The count starts again with every new socket
//!   (any gateway state but `Ready`) and counts the machine's re-send after `RESUMED`. While
//!   the session is not up nothing is held and nothing is counted (the machine sends none
//!   of it). The original sends and the server drops. The budget counts on the store's
//!   monotonic clock ([`Clock::monotonic`](crate::notif_settings::Clock::monotonic)), so a
//!   step of the system clock never frees a slot early (#1517); the pace ([`PACE`]) still
//!   reads wall time.
//! - Until the settings have arrived the presence is `invisible` and nothing is sent.
//! - An expired custom status is shown nowhere ([`custom_status`]); a timer at its end makes
//!   the store look again. The gateway clears it on the server; the client writes nothing.
//!
//! The store has no clock of its own: it reads the one of
//! [`NotifSettings`](crate::notif_settings::NotifSettings), which tests fix.
//!
//! # Game activity (Game activity spec §5.1, §5.2, §9.1; *spikes §1*)
//!
//! - Other users' activities: [`PresenceState::activity_by_user`] holds the first activity of
//!   each presence the gateway reports (`READY`, `GUILD_CREATE`, `PRESENCE_UPDATE`, the
//!   member-list rows), removed when a presence has none or the user goes offline, and
//!   emptied wherever the custom statuses are. Read through [`activity_of`].
//! - The own activity: op 3 and Identify's presence gain `activities`, **without the key**
//!   while the server lacks the capability
//!   ([`Session::presence_activities`](crate::Session::presence_activities)) — the frame is
//!   then exactly what it was before game activity — and otherwise `[]` or the one game
//!   [`rules::broadcast`](crate::games::rules::broadcast) shows. A frame that removes the
//!   game is sent at once; one that shows or changes it no sooner than [`PACE`] after the
//!   last frame that did. Until then the frame keeps the game last sent if it is still the
//!   one to show, else `[]`, and one timer sends the newer value when the time has come, if
//!   it is still wanted. One game replacing another is a single frame once the pace allows
//!   (the server clears a refused value, W3). No other timer: nothing is re-sent while
//!   nothing changes. The custom status is never touched by a game.
//! - One op 3 per event, decided once every reducer has run (#1488): the store reduces the
//!   own presence with [`reduce_own_unsent`](PresenceState::reduce_own_unsent) and sends
//!   with [`sync_activity`](PresenceState::sync_activity) after the games reducer, so a
//!   frame never carries the game as the store stood before the event (a held-back change
//!   whose time came in the event that replaced or removed the game).
//! - The own line ([`own_activity`]) comes from the client's own detection, never from the
//!   server.
//!
//! # Game icons (game icons spec §5)
//!
//! - The own activity carries `steam_app_id` when [`rules::broadcast`](crate::games::rules::broadcast)
//!   put it there: both capabilities, a Steam-detected game, shown. A changed id is a changed
//!   activity, paced as any other change.
//! - Other users' activities keep the `icon` the server attached; [`activity_of`] passes it on
//!   only while [`Session::game_icons`](crate::Session::game_icons) holds.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::gateway::{Envelope, PresenceUpdate};
use fluxer_proto::models::{
    AFK_TIMEOUT_MAX, AFK_TIMEOUT_MIN, Activity, CUSTOM_STATUS_TEXT_LIMIT, CustomStatus, GameIcon,
    UserSettingsPatch,
};
use fluxer_proto::{GatewayEvent, Presence, Snowflake, Timestamp, UserSettings, UserStatus};
use time::UtcOffset;

use crate::app::App;
use crate::chat::EmojiRef;
use crate::effect::{ApiRequest, Effect, Effects};
use crate::event::{
    ApiResult, CoreEvent, CustomStatusDraft, GatewayState, StatusDuration, UserAction,
};
use crate::games::rules::{self, Broadcast, Why};
use crate::guilds::member_rows;
use crate::ids::{EffectId, TimerId};
use crate::selectors::settings_pages;
use crate::shell::{NotificationPrefsAction, ShellAction};
use crate::time::{TimeSettings, format};

/// Time without input after which the user is idle (`Idle.ts` `IDLE_DURATION_MS`).
pub const IDLE_AFTER: Duration = Duration::from_secs(600);

/// The least time between two frames that show or change the own activity (Game activity
/// spec §5.2). The gateway's budget itself ([`OP3_BUDGET`]) is kept for every op 3 by the
/// store's `send` (#1154).
pub const PACE: Duration = Duration::from_secs(15);

/// A rolling-window rate limit: at most `frames` within any `window`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Op3Rule {
    pub frames: usize,
    pub window: Duration,
}

/// The gateway's op 3 budget (#1154): per WebSocket, an op 3 is taken while fewer than
/// `frames` were taken less than `window` before it; the others are dropped silently and
/// change nothing. The fork's `fluxer_gateway/src/gateway/gateway_handler_rate_limit.erl`,
/// `PRESENCE_RATE_LIMIT_MAX_EVENTS` (5) and `PRESENCE_RATE_LIMIT_WINDOW_MS` (20000), checked
/// in `check_timestamp_window` on the handler state `gateway_handler:new_state/0` makes for
/// every socket. The devserver's `Op3Limit` imitates it.
pub const OP3_BUDGET: Op3Rule = Op3Rule {
    frames: 5,
    window: Duration::from_secs(20),
};

/// Added to [`OP3_BUDGET`]'s window on the store's side: the server stamps a frame when it
/// takes it, the store when it sends it, and an older frame may spend longer on the way than
/// a later one (a Wi-Fi stall, a TCP retransmit; #1169 saw a sixth let through under load).
/// A probabilistic guard: a frame delayed longer than this behind a later one can still find
/// the server's window full. It costs latency only while the budget is spent.
pub const OP3_MARGIN: Duration = Duration::from_secs(5);

/// The slots of [`OP3_BUDGET`] only a [removal](is_removal) may take: a show or a change
/// never leaves a removal waiting for the window.
const OP3_KEPT_FOR_REMOVALS: usize = 1;

/// Whether `next`, sent after `last`, takes away something the server publishes of the user
/// now (#1154): the game last sent is no longer the one shown (`activities: []`, another game
/// in its place, or the same game without its app id), the custom status is cleared, or the
/// user goes invisible. Such a frame may take the slot of [`OP3_BUDGET`] kept for removals,
/// whatever else it changes. Showing or changing anything else (a game where there was none,
/// an app id added, a status other than invisible, idle, `afk`, a custom status set or
/// changed) is not a removal; the first frame of a login removes nothing. A frame without
/// the `activities` key removes no game: the server keeps the activities it has when the key
/// is absent, so a frame meant to clear always carries `activities: []`.
#[must_use]
pub fn is_removal(last: Option<&PresenceUpdate>, next: &PresenceUpdate) -> bool {
    let Some(last) = last else {
        return false;
    };
    let first = |frame: &PresenceUpdate| {
        frame
            .activities
            .as_ref()
            .and_then(|activities| activities.first().cloned())
    };
    let invisible = next.status == UserStatus::Invisible && last.status != UserStatus::Invisible;
    let custom_gone = last.custom_status.is_some() && next.custom_status.is_none();
    let game_gone = match (first(last), next.activities.as_ref().map(|_| first(next))) {
        // No key: the server keeps what it has.
        (_, None) | (None, _) => false,
        (Some(_), Some(None)) => true,
        (Some(last), Some(Some(next))) => {
            !same_but_app_id(&last, &next)
                || (last.steam_app_id.is_some() && next.steam_app_id.is_none())
        }
    };
    invisible || custom_gone || game_gone
}

/// The op 3s of [`OP3_BUDGET`] the store sent on the current connection (#1154), on the
/// store's monotonic count ([`Clock::monotonic`](crate::notif_settings::Clock::monotonic)):
/// a step of the system clock neither frees a slot early nor holds one late (#1517).
#[derive(Clone, Debug, Default)]
struct Op3Budget {
    /// When each op 3 that may count went, oldest first.
    sent: Vec<Duration>,
}

impl Op3Budget {
    /// How long a frame counts: the window and the margin.
    const SPAN: Duration = OP3_BUDGET.window.saturating_add(OP3_MARGIN);

    /// The op 3s a frame of this kind may find in the window.
    fn limit(removal: bool) -> usize {
        if removal {
            OP3_BUDGET.frames
        } else {
            OP3_BUDGET.frames - OP3_KEPT_FOR_REMOVALS
        }
    }

    /// Forgets the frames out of the window at `now`. A frame stamped after `now` (a test's
    /// fixed clock set back) counts from `now`.
    fn prune(&mut self, now: Duration) {
        for at in &mut self.sent {
            *at = (*at).min(now);
        }
        self.sent.retain(|at| now.saturating_sub(*at) < Self::SPAN);
    }

    /// Whether a frame of this kind fits now ([`prune`](Self::prune)d first).
    fn fits(&self, removal: bool) -> bool {
        self.sent.len() < Self::limit(removal)
    }

    /// When a frame of this kind fits again; `None` if it does now.
    fn frees_at(&self, removal: bool) -> Option<Duration> {
        let over = (self.sent.len() + 1).checked_sub(Self::limit(removal))?;
        self.sent
            .get(over.checked_sub(1)?)
            .map(|at| at.saturating_add(Self::SPAN))
    }

    fn record(&mut self, now: Duration) {
        self.sent.push(now);
    }
}

/// How far a custom status's end may be past a preset for the modal to still pick it
/// (`TimeWindowPresets.ts` `EXPIRY_MATCH_TOLERANCE_MS`).
const EXPIRY_MATCH_TOLERANCE: Duration = Duration::from_secs(60);

/// The status of every user the gateway has reported one for, from the `presences` of
/// `READY` and `GUILD_CREATE`, from `PRESENCE_UPDATE` and from the member rows of
/// `GUILD_MEMBER_LIST_UPDATE`, with their custom statuses.
///
/// A status is per user, not per guild: the server sends the same one to every guild the
/// user shares with the client. The member list's rows do not read it: each shows the
/// presence its own list entry carried ([`RowPresence`](crate::RowPresence), #1537). Users who are offline are not kept; read through
/// [`PresenceState::status`] and [`custom_status`].
#[derive(Clone, Debug, Default)]
pub struct PresenceState {
    pub by_user: HashMap<Snowflake, UserStatus>,
    /// The custom status of each user who has one, as the gateway reported it (expired ones
    /// included: [`custom_status`] hides them).
    pub custom_by_user: HashMap<Snowflake, CustomStatus>,
    /// The activity of each user who has one (the first of their presence's `activities`),
    /// as the gateway reported it; memory only (Game activity spec §9.4). Read through
    /// [`activity_of`].
    pub activity_by_user: HashMap<Snowflake, Activity>,
    /// The user's own status (Daily use spec §3.3, §6.1).
    pub me: OwnPresence,
    /// The user area's status popout is open.
    pub popout_open: bool,
    own: OwnBook,
}

/// The user's own presence: what they chose, and what is sent.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnPresence {
    /// The status the user picked.
    pub chosen: UserStatus,
    /// When the chosen status ends (its expiry was picked); `None` for "Until I change it".
    pub resets_at: Option<Timestamp>,
    pub custom: Option<CustomStatus>,
    /// No input, and no voice sent in a call, for 10 minutes.
    pub idle: bool,
    /// No input, and no voice sent in a call, for the account's `afk_timeout`.
    pub afk: bool,
    /// The last op 3 the store asked to send.
    pub last_sent: Option<PresenceUpdate>,
}

impl Default for OwnPresence {
    fn default() -> Self {
        Self {
            chosen: UserStatus::Online,
            resets_at: None,
            custom: None,
            idle: false,
            afk: false,
            last_sent: None,
        }
    }
}

/// What the account's settings say about the user's own status.
#[derive(Clone, Debug, PartialEq)]
struct Chosen {
    status: UserStatus,
    resets_at: Option<Timestamp>,
    resets_to: Option<UserStatus>,
    custom: Option<CustomStatus>,
    /// `afk_timeout` in seconds (`LocalPresence.ts`: 600 until the settings say).
    afk_timeout: u32,
}

impl Default for Chosen {
    fn default() -> Self {
        Self {
            status: UserStatus::Online,
            resets_at: None,
            resets_to: None,
            custom: None,
            afk_timeout: AFK_TIMEOUT_MAX,
        }
    }
}

impl Chosen {
    fn from_settings(settings: &UserSettings) -> Self {
        Self {
            status: settings.status(),
            resets_at: settings.status_resets_at(),
            resets_to: settings.status_resets_to(),
            custom: settings.custom_status(),
            afk_timeout: settings.afk_timeout(),
        }
    }

    fn apply(&mut self, write: &Write) {
        match write {
            Write::Status {
                status,
                resets_at,
                resets_to,
            } => {
                self.status = status.clone();
                self.resets_at = *resets_at;
                self.resets_to = resets_to.clone();
            }
            Write::Custom(custom) => self.custom = custom.clone(),
            Write::AfkTimeout(seconds) => self.afk_timeout = *seconds,
        }
    }
}

/// A settings write on its way, shown before the server confirms it.
#[derive(Clone, Debug, PartialEq)]
enum Write {
    Status {
        status: UserStatus,
        resets_at: Option<Timestamp>,
        resets_to: Option<UserStatus>,
    },
    Custom(Option<CustomStatus>),
    /// "Push notification inactive timeout" (Desktop shell 14), in seconds.
    AfkTimeout(u32),
}

/// The bookkeeping behind [`OwnPresence`].
#[derive(Clone, Debug, Default)]
struct OwnBook {
    /// The settings have arrived: until then the presence is `invisible` and not sent.
    loaded: bool,
    /// The server's last word.
    confirmed: Chosen,
    /// The writes not answered yet, oldest first.
    pending: Vec<(EffectId, Write)>,
    /// The last [`CoreEvent::Idle`].
    idle_for: Duration,
    /// When the user's voice was last sent in a call, on the store's clock (#1008).
    spoke_at: Option<Timestamp>,
    /// The timer of the status reset, and the reset it is for.
    reset_timer: Option<(TimerId, Timestamp)>,
    /// The reset write in flight, and the reset it is for.
    reset_write: Option<(EffectId, Timestamp)>,
    /// A reset whose write failed: not written again until new settings arrive
    /// (`StatusExpiry.handleExpiry` logs the error and does not retry).
    failed_reset: Option<Timestamp>,
    /// The timer of the custom status's end, and the end it is for.
    custom_timer: Option<(TimerId, Timestamp)>,
    /// The server accepts `activities` (the session's capability, as last handed over).
    activities_supported: bool,
    /// The activity the rules want shown ([`rules::broadcast`](crate::games::rules::broadcast)),
    /// as last handed over.
    activity_wanted: Option<Activity>,
    /// The activity the frame carries now: the wanted one, held back by the pace.
    activity_shown: Option<Activity>,
    /// When the last frame that showed or changed the activity was sent.
    activity_shown_at: Option<Timestamp>,
    /// The one-shot that sends a held-back activity when the pace allows.
    pace_timer: Option<TimerId>,
    /// The gateway's session is up (`READY` or `RESUMED`, until the state says otherwise):
    /// only then may a frame wait for [`OP3_BUDGET`]. Otherwise the gateway machine only
    /// remembers it, for the next `IDENTIFY` or `RESUMED`.
    connected: bool,
    /// The op 3s of the current connection.
    budget: Op3Budget,
    /// The one-shot that sends the frame the budget held, and when it is due (on the
    /// monotonic count).
    budget_timer: Option<(TimerId, Duration)>,
    /// A `READY` came: the next frame goes even if it equals `last_sent`.
    resend: bool,
}

impl PresenceState {
    /// The status of a user; [`UserStatus::Offline`] when the gateway has not reported one.
    ///
    /// The logged-in user is not in here (the gateway does not send a client its own
    /// presence); [`status_of`](crate::selectors::members::status_of) covers that case.
    #[must_use]
    pub fn status(&self, user_id: Snowflake) -> UserStatus {
        self.by_user
            .get(&user_id)
            .cloned()
            .unwrap_or(UserStatus::Offline)
    }

    pub(crate) fn reduce(&mut self, event: &CoreEvent) {
        let CoreEvent::Gateway(event) = event else {
            return;
        };
        match event {
            GatewayEvent::Ready(ready) => {
                // A new session: what the last one knew is stale.
                self.by_user.clear();
                self.custom_by_user.clear();
                self.activity_by_user.clear();
                self.set_all(&ready.presences);
                for guild in &ready.guilds {
                    self.set_all(&guild.presences);
                }
            }
            GatewayEvent::GuildCreate(guild) | GatewayEvent::GuildSync(guild) => {
                self.set_all(&guild.presences);
            }
            GatewayEvent::PresenceUpdate(presence) => self.set(presence),
            // The guild members' presences arrive in the member list, not as
            // `PRESENCE_UPDATE`s (the server sends those only for users named in op 14's
            // `members`). A row without a presence says nothing about it.
            GatewayEvent::GuildMemberListUpdate(update) => {
                for row in update.ops.iter().flat_map(member_rows) {
                    if let Some(presence) = &row.presence {
                        self.set_status(
                            row.member.user.id(),
                            &presence.status,
                            presence.custom_status.as_ref(),
                            &presence.activities,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    /// Forgets everyone else's presence, when the account logs out or a cached session is
    /// replaced.
    pub(crate) fn clear(&mut self) {
        self.by_user.clear();
        self.custom_by_user.clear();
        self.activity_by_user.clear();
    }

    /// Forgets the user's own presence, when the account logs out.
    pub(crate) fn clear_own(&mut self) {
        self.me = OwnPresence::default();
        self.own = OwnBook::default();
        self.popout_open = false;
    }

    fn set_all(&mut self, presences: &[Presence]) {
        for presence in presences {
            self.set(presence);
        }
    }

    fn set(&mut self, presence: &Presence) {
        self.set_status(
            presence.user.id(),
            &presence.status,
            presence.custom_status.as_ref(),
            &presence.activities,
        );
    }

    fn set_status(
        &mut self,
        user_id: Snowflake,
        status: &UserStatus,
        custom: Option<&CustomStatus>,
        activities: &[Activity],
    ) {
        if *status == UserStatus::Offline {
            self.by_user.remove(&user_id);
            self.custom_by_user.remove(&user_id);
            self.activity_by_user.remove(&user_id);
            return;
        }
        match activities.first() {
            Some(activity) => {
                self.activity_by_user.insert(user_id, activity.clone());
            }
            None => {
                self.activity_by_user.remove(&user_id);
            }
        }
        self.by_user.insert(user_id, status.clone());
        match custom {
            Some(custom) => {
                self.custom_by_user.insert(user_id, custom.clone());
            }
            None => {
                self.custom_by_user.remove(&user_id);
            }
        }
    }

    /// The user's own presence: settings, writes, idle, timers and op 3. Sees every event
    /// of a logged-in store; `now` is the store's clock, `mono` the same on its monotonic
    /// count, which the op 3 budget counts on (#1517).
    /// `transmitting` says whether the user's voice is being sent in a call after this
    /// event ([`Voice::transmitting_voice`](crate::voice::Voice::transmitting_voice)).
    pub(crate) fn reduce_own(
        &mut self,
        event: &CoreEvent,
        now: Timestamp,
        mono: Duration,
        transmitting: bool,
        effects: &mut Effects<'_>,
    ) {
        self.reduce_own_unsent(event, now, mono, transmitting, effects);
        self.send(now, mono, effects);
    }

    /// [`reduce_own`](Self::reduce_own) without the op 3: the caller sends it with
    /// [`sync_activity`](Self::sync_activity) once game activity has seen the same event
    /// (#1488: the frame must not carry the game as it stood before the event).
    pub(crate) fn reduce_own_unsent(
        &mut self,
        event: &CoreEvent,
        now: Timestamp,
        mono: Duration,
        transmitting: bool,
        effects: &mut Effects<'_>,
    ) {
        if transmitting {
            self.own.spoke_at = Some(now);
        }
        match event {
            // The budget is per socket (#1154): every state but `Ready` means the next op 3
            // that reaches the server goes on a new one, whose budget starts empty, the
            // one a RESUME opens too (`gateway_handler:new_state/0`). Op 3s handed over before
            // `Ready` are not counted: the machine drops them.
            CoreEvent::GatewayState(state) => {
                if matches!(state, GatewayState::Ready { .. }) {
                    self.own.connected = true;
                } else {
                    self.own.connected = false;
                    self.own.budget = Op3Budget::default();
                    self.own.budget_timer = None;
                }
            }
            // The machine sends the presence again after `RESUMED`: that op 3 counts.
            CoreEvent::Gateway(GatewayEvent::Resumed) => {
                self.own.connected = true;
                if self.me.last_sent.is_some() {
                    self.own.budget.record(mono);
                }
            }
            CoreEvent::Gateway(GatewayEvent::Ready(ready)) => {
                self.own.connected = true;
                self.take(&ready.user_settings);
                // The connection's IDENTIFY carried the last frame without its Steam app ids
                // (`fluxer-gateway`, game icons spec §5.1: the capability is not known before
                // READY): that is what this server has, so a frame with the id differs from it
                // and is sent again, now that READY has said what the connection takes.
                if let Some(frame) = self.me.last_sent.as_mut() {
                    for activity in frame.activities.iter_mut().flatten() {
                        activity.steam_app_id = None;
                    }
                }
                // And whatever IDENTIFY carried, the store's last frame may never have reached
                // this server: one handed to the machine after IDENTIFY went and before READY
                // (a "Don't show", a game ending, invisible) was dropped by it, and nothing
                // else sends it again (#1154 review). So every READY is followed by exactly one
                // op 3 of the frame wanted now, decided with this READY's capability. The
                // pace keeps reading `last_sent`, which stays as it was.
                self.own.resend = true;
            }
            CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(settings)) => self.take(settings),
            CoreEvent::Api(ApiResult::UserSettingsPatched { id, settings }) => {
                // Only the answer to one of these writes ends it: the other writers' answers
                // (links, chat settings) leave the writes on their way shown (#1169).
                self.own.pending.retain(|(sent, _)| sent != id);
                self.take(settings);
            }
            CoreEvent::User(UserAction::SetStatus { status, duration }) => {
                let (resets_at, resets_to) = match duration {
                    None => (None, None),
                    Some(duration) => (
                        Some(after(now, duration.as_duration())),
                        Some(UserStatus::Online),
                    ),
                };
                self.write_status(status.clone(), resets_at, resets_to, effects);
            }
            CoreEvent::User(UserAction::SetCustomStatus(draft)) => {
                let custom = draft.as_ref().and_then(|draft| from_draft(draft, now));
                let patch = UserSettingsPatch {
                    custom_status: Some(custom.as_ref().map(api_payload)),
                    ..UserSettingsPatch::default()
                };
                let id = effects.api(ApiRequest::PatchUserSettings(Box::new(patch)));
                self.own.pending.push((id, Write::Custom(custom)));
            }
            // "Push notification inactive timeout" (Desktop shell 14, `Notifications.tsx`):
            // written whatever it was, shown at once, undone when the write fails.
            CoreEvent::User(UserAction::Shell(ShellAction::NotificationPrefs(
                NotificationPrefsAction::SetAfkTimeout(seconds),
            ))) => {
                let seconds = (*seconds).clamp(AFK_TIMEOUT_MIN, AFK_TIMEOUT_MAX);
                let patch = UserSettingsPatch {
                    afk_timeout: Some(seconds),
                    ..UserSettingsPatch::default()
                };
                let id = effects.api(ApiRequest::PatchUserSettings(Box::new(patch)));
                self.own.pending.push((id, Write::AfkTimeout(seconds)));
            }
            CoreEvent::User(UserAction::OpenStatusPopout) => self.popout_open = true,
            CoreEvent::User(UserAction::CloseStatusPopout) => self.popout_open = false,
            CoreEvent::Idle(state) => self.own.idle_for = state.idle_for,
            CoreEvent::Timer(id) => {
                if self.own.reset_timer.is_some_and(|(timer, _)| timer == *id) {
                    self.own.reset_timer = None;
                }
                if self.own.custom_timer.is_some_and(|(timer, _)| timer == *id) {
                    self.own.custom_timer = None;
                }
                if self.own.pace_timer == Some(*id) {
                    self.own.pace_timer = None;
                }
                if self.own.budget_timer.is_some_and(|(timer, _)| timer == *id) {
                    self.own.budget_timer = None;
                }
            }
            CoreEvent::EffectFailed { id, error } => {
                if let Some((sent, resets_at)) = self.own.reset_write
                    && sent == *id
                {
                    self.own.reset_write = None;
                    self.own.failed_reset = Some(resets_at);
                }
                let before = self.own.pending.len();
                self.own.pending.retain(|(sent, _)| sent != id);
                if self.own.pending.len() != before {
                    tracing::warn!(%error, "a status or settings write failed; reverting");
                }
            }
            _ => {}
        }
        self.update(now, effects);
    }

    /// Hands over what game activity wants in the own presence: whether the server has the
    /// capability, and the activity to show (`None`: nothing).
    fn set_activity(&mut self, supported: bool, wanted: Option<Activity>) {
        self.own.activities_supported = supported;
        self.own.activity_wanted = wanted;
    }

    /// [`set_activity`](Self::set_activity), then sends op 3 if the frame changed — by
    /// this or by [`reduce_own_unsent`](Self::reduce_own_unsent) earlier in the event.
    /// Brings the own presence up to `now` first: an account that only hears of a machine
    /// change ([`App::machine_changed`](crate::App::machine_changed)) may have had no event
    /// since its idle time ran out (#1008), and `update` is idempotent at one moment.
    pub(crate) fn sync_activity(
        &mut self,
        supported: bool,
        wanted: Option<Activity>,
        now: Timestamp,
        mono: Duration,
        effects: &mut Effects<'_>,
    ) {
        self.set_activity(supported, wanted);
        self.update(now, effects);
        self.send(now, mono, effects);
    }

    /// The account's settings arrived: the server's word on the user's status.
    fn take(&mut self, settings: &UserSettings) {
        self.own.loaded = true;
        self.own.confirmed = Chosen::from_settings(settings);
        self.own.failed_reset = None;
    }

    /// Sends a status write and shows it; returns its effect id.
    fn write_status(
        &mut self,
        status: UserStatus,
        resets_at: Option<Timestamp>,
        resets_to: Option<UserStatus>,
        effects: &mut Effects<'_>,
    ) -> EffectId {
        let patch = UserSettingsPatch {
            status: Some(status.clone()),
            status_resets_at: Some(resets_at),
            status_resets_to: Some(resets_to.clone()),
            ..UserSettingsPatch::default()
        };
        let id = effects.api(ApiRequest::PatchUserSettings(Box::new(patch)));
        self.own.pending.push((
            id,
            Write::Status {
                status,
                resets_at,
                resets_to,
            },
        ));
        id
    }

    /// The account's `afk_timeout` in seconds, with a write on its way on top (Settings →
    /// Notifications, Desktop shell 14); 600 until the settings say.
    #[must_use]
    pub fn afk_timeout(&self) -> u32 {
        self.shown().afk_timeout
    }

    /// How long the user has been inactive at `now`: since the later of the last input (the
    /// last [`CoreEvent::Idle`]) and the last speech sent in a call (#1008). The original's
    /// `Idle.getInactiveDurationMs`; the voice AFK move reads it too (#1554).
    pub(crate) fn inactive_for(&self, now: Timestamp) -> Duration {
        self.own.spoke_at.map_or(self.own.idle_for, |spoke_at| {
            self.own.idle_for.min(until(spoke_at, now))
        })
    }

    /// What is shown: the server's word with the writes on their way on top.
    fn shown(&self) -> Chosen {
        let mut shown = self.own.confirmed.clone();
        for (_, write) in &self.own.pending {
            shown.apply(write);
        }
        shown
    }

    /// Brings [`OwnPresence`] up to date and times the reset and the custom status's end.
    fn update(&mut self, now: Timestamp, effects: &mut Effects<'_>) {
        let mut shown = self.shown();
        if self.own.loaded
            && let Some(resets_at) = shown.resets_at
        {
            let writing = self
                .own
                .pending
                .iter()
                .any(|(_, write)| matches!(write, Write::Status { .. }));
            if resets_at <= now && !writing && self.own.failed_reset != Some(resets_at) {
                // `StatusExpiry.handleExpiry`: back to what it resets to, for good.
                let status = shown.resets_to.clone().unwrap_or(UserStatus::Online);
                let id = self.write_status(status, None, None, effects);
                self.own.reset_write = Some((id, resets_at));
                shown = self.shown();
            } else if resets_at > now && self.own.reset_timer.is_none_or(|(_, at)| at != resets_at)
            {
                let id = effects.schedule(until(now, resets_at));
                self.own.reset_timer = Some((id, resets_at));
            }
        }
        if shown.resets_at.is_none() {
            self.own.reset_timer = None;
        }
        match shown.custom.as_ref().and_then(|custom| custom.expires_at) {
            Some(end) if end > now => {
                if self.own.custom_timer.is_none_or(|(_, at)| at != end) {
                    let id = effects.schedule(until(now, end));
                    self.own.custom_timer = Some((id, end));
                }
            }
            _ => self.own.custom_timer = None,
        }

        let afk_timeout = Duration::from_secs(u64::from(shown.afk_timeout));
        self.me.chosen = shown.status;
        self.me.resets_at = shown.resets_at;
        self.me.custom = shown.custom;
        let idle_for = self.inactive_for(now);
        self.me.idle = idle_for >= IDLE_AFTER;
        self.me.afk = idle_for >= afk_timeout;
    }

    /// Paces the activity and sends op 3 if the frame changed since the last one sent and
    /// [`OP3_BUDGET`] has room for it; otherwise holds it (not sent, not `last_sent`) and
    /// times the one-shot that looks again when a slot frees (#1154). Only the frame wanted
    /// then goes: nothing is queued.
    fn send(&mut self, now: Timestamp, mono: Duration, effects: &mut Effects<'_>) {
        if !self.own.loaded {
            return;
        }
        self.pace_activity(now, effects);
        let frame = self.frame(now);
        if !self.own.resend && self.me.last_sent.as_ref() == Some(&frame) {
            self.own.budget_timer = None;
            return;
        }
        let removal = is_removal(self.me.last_sent.as_ref(), &frame);
        self.own.budget.prune(mono);
        if self.own.connected
            && !self.own.budget.fits(removal)
            && let Some(due) = self.own.budget.frees_at(removal)
        {
            if self.own.budget_timer.is_none_or(|(_, at)| at != due) {
                let id = effects.schedule(due.saturating_sub(mono));
                self.own.budget_timer = Some((id, due));
            }
            return;
        }
        self.own.budget_timer = None;
        let shows = frame
            .activities
            .as_ref()
            .and_then(|activities| activities.first());
        if shows.is_some() && shows != self.last_sent_activity() {
            self.own.activity_shown_at = Some(now);
        }
        effects.push(Effect::SendGateway(Envelope::presence_update(&frame)));
        self.me.last_sent = Some(frame);
        self.own.resend = false;
        // Only a frame that reaches a socket counts: while the session is not up the machine
        // keeps it for IDENTIFY or RESUMED and sends nothing.
        if self.own.connected {
            self.own.budget.record(mono);
        }
    }

    /// The activity the last op 3 carried.
    fn last_sent_activity(&self) -> Option<&Activity> {
        self.me
            .last_sent
            .as_ref()
            .and_then(|frame| frame.activities.as_ref())
            .and_then(|activities| activities.first())
    }

    /// Decides what the frame carries (spec §5.2): nothing without the capability or while
    /// invisible; a removal at once; a show or change only [`PACE`] after the last, keeping
    /// meanwhile the game last sent if it is still the one to show. Times the one-shot that
    /// sends the held-back value, and forgets it when nothing is held back.
    fn pace_activity(&mut self, now: Timestamp, effects: &mut Effects<'_>) {
        let target = self.own.activity_wanted.clone().filter(|_| {
            self.own.activities_supported && self.sent_status() != UserStatus::Invisible
        });
        let last = self.last_sent_activity();
        let allowed = self
            .own
            .activity_shown_at
            .is_none_or(|at| until(at, now) >= PACE);
        let shown = match &target {
            None => None,
            // Adding or dropping only the Steam app id shows nothing new: not held back.
            Some(target)
                if Some(target) == last
                    || allowed
                    || last.is_some_and(|last| same_but_app_id(last, target)) =>
            {
                Some(target.clone())
            }
            // The game last sent, kept meanwhile; never with an id the wanted one does not
            // have (a READY that withdrew game icons: no frame may carry it then).
            Some(target) => {
                last.filter(|last| last.name == target.name)
                    .cloned()
                    .map(|mut last| {
                        if target.steam_app_id.is_none() {
                            last.steam_app_id = None;
                        }
                        last
                    })
            }
        };
        if target.is_some() && shown != target {
            if self.own.pace_timer.is_none() {
                let due = self.own.activity_shown_at.map_or(now, |at| after(at, PACE));
                self.own.pace_timer = Some(effects.schedule(until(now, due)));
            }
        } else {
            self.own.pace_timer = None;
        }
        self.own.activity_shown = shown;
    }

    /// The status the frame says: idle only over online.
    fn sent_status(&self) -> UserStatus {
        if self.me.chosen == UserStatus::Online && self.me.idle {
            UserStatus::Idle
        } else {
            self.me.chosen.clone()
        }
    }

    /// The presence to send: idle only over online, the custom status while it lasts;
    /// `invisible` until the settings have arrived. `activities` only with the capability:
    /// `[]` or the paced game.
    fn frame(&self, now: Timestamp) -> PresenceUpdate {
        let activities = self.own.activities_supported.then(|| {
            self.own
                .activity_shown
                .clone()
                .filter(|_| self.own.loaded)
                .into_iter()
                .collect()
        });
        if !self.own.loaded {
            return PresenceUpdate {
                status: UserStatus::Invisible,
                afk: false,
                mobile: false,
                custom_status: None,
                activities,
            };
        }
        PresenceUpdate {
            status: self.sent_status(),
            afk: self.me.afk,
            mobile: false,
            custom_status: self
                .me
                .custom
                .clone()
                .filter(|custom| !expired(custom, now)),
            activities,
        }
    }
}

/// Whether `a` and `b` differ at most in their Steam app id.
fn same_but_app_id(a: &Activity, b: &Activity) -> bool {
    let mut a = a.clone();
    a.steam_app_id = b.steam_app_id;
    a == *b
}

/// `at` plus `length`; `at` itself if that is out of range.
fn after(at: Timestamp, length: Duration) -> Timestamp {
    let millis = i64::try_from(length.as_millis()).unwrap_or(i64::MAX);
    Timestamp::from_unix_millis(at.unix_millis().saturating_add(millis)).unwrap_or(at)
}

/// How long from `now` to `end` (zero if it has passed).
fn until(now: Timestamp, end: Timestamp) -> Duration {
    let millis = end.unix_millis().saturating_sub(now.unix_millis());
    Duration::from_millis(u64::try_from(millis).unwrap_or(0))
}

/// Whether `custom` has ended (`isCustomStatusExpired`: at or before now).
fn expired(custom: &CustomStatus, now: Timestamp) -> bool {
    custom.expires_at.is_some_and(|end| end <= now)
}

/// The custom status a draft of the modal makes (`buildDraftStatus`, `normalizeCustomStatus`):
/// the text trimmed and cut to 128 characters, the emoji, the end of "Clear after"; `None`
/// with neither text nor emoji.
fn from_draft(draft: &CustomStatusDraft, now: Timestamp) -> Option<CustomStatus> {
    let text = draft.text.trim();
    let text = (!text.is_empty()).then(|| text.chars().take(CUSTOM_STATUS_TEXT_LIMIT).collect());
    let (emoji_id, emoji_name, emoji_animated) = match &draft.emoji {
        None => (None, None, false),
        Some(EmojiRef::Unicode(surrogates)) => {
            let name = surrogates.trim();
            (None, (!name.is_empty()).then(|| name.to_owned()), false)
        }
        Some(EmojiRef::Custom { id, name, animated }) => {
            let name = name.trim();
            (
                Some(*id),
                (!name.is_empty()).then(|| name.to_owned()),
                *animated,
            )
        }
    };
    if text.is_none() && emoji_id.is_none() && emoji_name.is_none() {
        return None;
    }
    Some(CustomStatus {
        text,
        expires_at: draft
            .clear_after
            .map(|clear_after| after(now, clear_after.as_duration())),
        emoji_id,
        emoji_name,
        emoji_animated,
    })
}

/// `toApiCustomStatusPayload`: a custom emoji goes by id alone, a Unicode one by name.
fn api_payload(custom: &CustomStatus) -> CustomStatus {
    let mut payload = custom.clone();
    if payload.emoji_id.is_some() {
        payload.emoji_name = None;
    }
    payload.emoji_animated = false;
    payload
}

// Selectors.

/// A custom status as the rows show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomStatusView {
    pub text: Option<String>,
    pub emoji: Option<EmojiRef>,
    /// When it disappears; the UI re-renders then.
    pub expires_at: Option<Timestamp>,
}

impl From<&CustomStatus> for CustomStatusView {
    fn from(custom: &CustomStatus) -> Self {
        let emoji = match (custom.emoji_id, &custom.emoji_name) {
            (Some(id), name) => Some(EmojiRef::Custom {
                id,
                name: name.clone().unwrap_or_default(),
                animated: custom.emoji_animated,
            }),
            (None, Some(name)) => Some(EmojiRef::Unicode(surrogate_of(name))),
            (None, None) => None,
        };
        Self {
            text: custom.text.clone(),
            emoji,
            expires_at: custom.expires_at,
        }
    }
}

/// A Unicode emoji's name as its surrogates (`UnicodeEmojis.normalizeEmojiNameToSurrogate`,
/// which `normalizeCustomStatus` applies when there is no `emoji_id`, #546): a shortcode,
/// with or without its colons (`smile`, `:smile:`, `:thumbsup::skin-tone-2:`), becomes its
/// emoji; anything else (the surrogates themselves) stays as it is, trimmed.
fn surrogate_of(name: &str) -> String {
    let trimmed = name.trim();
    let shortcode = trimmed
        .strip_prefix(':')
        .and_then(|inner| inner.strip_suffix(':'))
        .filter(|inner| !inner.is_empty())
        .unwrap_or(trimmed);
    flaxative_emoji::dataset()
        .by_shortcode(shortcode)
        .map_or_else(
            || trimmed.to_owned(),
            |(emoji, tone)| emoji.with_skin(tone).into_owned(),
        )
}

/// The custom status of `user_id` to show (member list rows, DM rows, friend rows, the user
/// area and profiles); `None` when they have none or it has ended.
#[must_use]
pub fn custom_status(app: &App, user_id: Snowflake) -> Option<CustomStatusView> {
    let custom = if is_me(app, user_id) {
        app.presence.me.custom.as_ref()
    } else {
        app.presence.custom_by_user.get(&user_id)
    };
    custom_view(app, custom)
}

/// `custom` as a row shows it at the store's clock: `None` when there is none or it has
/// ended.
pub(crate) fn custom_view(app: &App, custom: Option<&CustomStatus>) -> Option<CustomStatusView> {
    let now = app.notif_settings.now();
    custom
        .filter(|custom| !expired(custom, now))
        .map(CustomStatusView::from)
}

/// `activity` as the rows show it: its icon only while the server has game icons.
pub(crate) fn activity_view(app: &App, activity: &Activity) -> ActivityView {
    ActivityView {
        name: activity.name.clone(),
        started_at: activity.started_at,
        icon: activity.icon.filter(|_| app.session.game_icons),
    }
}

/// Another user's activity as the rows, cards and tiles show it (Game activity spec §9.1).
/// Its `Debug` names no game.
#[derive(Clone, PartialEq, Eq)]
pub struct ActivityView {
    /// The game's display name, as the server normalised it.
    pub name: String,
    /// Since when; `None` when the user shares no time. The UI counts from it with
    /// [`elapsed_label`].
    pub started_at: Option<Timestamp>,
    /// The game's stored icon (game icons spec §5.2), only while the server has game icons
    /// ([`Session::game_icons`](crate::Session::game_icons)); `None` otherwise, even when the
    /// presence carried one. The UI builds its URL with
    /// [`media_urls::game_icon`](crate::media_urls::game_icon).
    pub icon: Option<GameIcon>,
}

impl fmt::Debug for ActivityView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActivityView")
            .field("started", &self.started_at.is_some())
            .field("icon", &self.icon.is_some())
            .finish_non_exhaustive()
    }
}

/// What `user_id` is playing, from the presences the gateway reported; `None` when nothing,
/// and for users who show as offline. Its icon is the presence's only while the server has
/// game icons. The user's own activity is not in here (the gateway
/// does not send a user his own presence): [`own_activity`] is.
#[must_use]
pub fn activity_of(app: &App, user_id: Snowflake) -> Option<ActivityView> {
    if matches!(
        app.presence.status(user_id),
        UserStatus::Offline | UserStatus::Invisible
    ) {
        return None;
    }
    app.presence
        .activity_by_user
        .get(&user_id)
        .map(|activity| activity_view(app, activity))
}

/// The own activity line (Game activity spec §9.3): the game detected, how long it has been
/// played, and whether others see it. Its `Debug` names no game.
#[derive(Clone, PartialEq, Eq)]
pub struct OwnActivityView {
    /// The game's display name, normalised as others would see it.
    pub name: String,
    /// Seconds since the game started (zero for a start in the future).
    pub played_secs: u64,
    /// `Ok` when others see it; otherwise why not.
    pub shown: Result<(), Why>,
}

impl fmt::Debug for OwnActivityView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OwnActivityView")
            .field("played_secs", &self.played_secs)
            .field("shown", &self.shown)
            .finish_non_exhaustive()
    }
}

/// The game the user is playing, from the client's own detection (never from the server):
/// [`rules::current`], with [`rules::broadcast`]'s verdict at `now`. `None` without a game.
#[must_use]
pub fn own_activity(app: &App, now: Timestamp) -> Option<OwnActivityView> {
    let running = rules::current(app)?;
    let name = Activity::playing(&running.game.name, None)
        .map_or_else(|| running.game.name.clone(), |activity| activity.name);
    let now_ms = u64::try_from(now.unix_millis()).unwrap_or(0);
    let shown = match rules::broadcast(app, now) {
        Broadcast::Show(_) => Ok(()),
        Broadcast::Not(why) => Err(why),
    };
    Some(OwnActivityView {
        name,
        played_secs: now_ms.saturating_sub(running.since_ms) / 1000,
        shown,
    })
}

/// The time played since `started_at`, as the profile card and the own line count it:
/// `0:42`, `25:07`, `1:25:07`. A start in the future (clocks differ) counts as now.
#[must_use]
pub fn elapsed_label(started_at: Timestamp, now: Timestamp) -> String {
    let secs = until(started_at, now).as_secs();
    let (hours, minutes, seconds) = (secs / 3600, secs / 60 % 60, secs % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// The op 3 the user's presence makes now: `invisible` until the settings have arrived.
#[must_use]
pub fn own_frame(app: &App) -> PresenceUpdate {
    app.presence.frame(app.notif_settings.now())
}

/// Whether the own frame waits for a slot of [`OP3_BUDGET`] (#1154): it differs from
/// `last_sent` and a one-shot sends it when the window frees.
#[must_use]
pub fn op3_held(app: &App) -> bool {
    app.presence.own.budget_timer.is_some()
}

/// How many more op 3s that show or change the current connection's [`OP3_BUDGET`] takes
/// now, on the store's count: the budget less the slot kept for removals less the op 3s in
/// the window (a [removal](is_removal) may take one more).
#[must_use]
pub fn op3_room(app: &App) -> usize {
    let mut budget = app.presence.own.budget.clone();
    budget.prune(app.notif_settings.monotonic());
    Op3Budget::limit(false).saturating_sub(budget.sent.len())
}

/// The user's own status as shown (idle over online while away); `None` until the settings
/// have arrived.
#[must_use]
pub fn own_status(app: &App) -> Option<UserStatus> {
    app.presence.own.loaded.then(|| own_frame(app).status)
}

fn is_me(app: &App, user_id: Snowflake) -> bool {
    app.session.user().is_some_and(|user| user.id == user_id)
}

/// The name of a status (`getStatusTypeLabel`).
#[must_use]
pub fn status_label(status: &UserStatus) -> &'static str {
    match status {
        UserStatus::Online => t(msg!("Online")),
        UserStatus::Idle => t(msg!("Idle")),
        UserStatus::Dnd => t(msg!("Do not disturb")),
        UserStatus::Invisible => t(msg!("Invisible")),
        UserStatus::Offline | UserStatus::Unknown(_) => t(msg!("Offline")),
    }
}

/// The user area's status popout (`UserAreaPopout.tsx`).
#[derive(Clone, Debug)]
pub struct StatusPopoutModel {
    pub open: bool,
    /// The status the indicator shows.
    pub current: UserStatus,
    /// The custom status, or `None` for the "Set a custom status" placeholder.
    pub custom_status: Option<CustomStatusView>,
    /// `STATUS_ORDER`: Online, Idle, Do not disturb, Invisible.
    pub rows: Vec<StatusRow>,
}

/// A status of the popout.
#[derive(Clone, Debug)]
pub struct StatusRow {
    pub status: UserStatus,
    pub label: String,
    /// Under the label (Do not disturb and Invisible only).
    pub description: Option<&'static str>,
    /// A click on the row: the status until changed.
    pub action: UserAction,
    /// The caret's submenu; empty for Online.
    pub expiry: Vec<ExpiryOption>,
}

/// A duration of the status submenu.
#[derive(Clone, Debug)]
pub struct ExpiryOption {
    pub label: String,
    /// `None` for "Until I change it".
    pub duration: Option<StatusDuration>,
    pub action: UserAction,
}

/// The status popout's model.
#[must_use]
pub fn status_popout(app: &App) -> StatusPopoutModel {
    let me = app.session.user().map(|user| user.id);
    let rows = [
        UserStatus::Online,
        UserStatus::Idle,
        UserStatus::Dnd,
        UserStatus::Invisible,
    ]
    .into_iter()
    .map(|status| {
        let description = match status {
            UserStatus::Dnd => Some(t(msg!("You won't receive notifications on desktop"))),
            UserStatus::Invisible => Some(t(msg!("You'll appear offline"))),
            _ => None,
        };
        let expiry = if status == UserStatus::Online {
            Vec::new()
        } else {
            std::iter::once(None)
                .chain(StatusDuration::ALL.map(Some))
                .map(|duration| ExpiryOption {
                    label: duration.map_or_else(
                        || t(msg!("Until I change it")).to_owned(),
                        |duration| crate::menus::mute::for_window(window(duration)),
                    ),
                    duration,
                    action: UserAction::SetStatus {
                        status: status.clone(),
                        duration,
                    },
                })
                .collect()
        };
        StatusRow {
            label: status_label(&status).to_owned(),
            description,
            action: UserAction::SetStatus {
                status: status.clone(),
                duration: None,
            },
            expiry,
            status,
        }
    })
    .collect();
    StatusPopoutModel {
        open: app.presence.popout_open,
        current: own_status(app).unwrap_or(UserStatus::Online),
        custom_status: me.and_then(|me| custom_status(app, me)),
        rows,
    }
}

/// The custom status modal (`CustomStatusModal.tsx`), as it opens now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomStatusModalModel {
    /// The current custom status's text, or empty.
    pub text: String,
    pub emoji: Option<EmojiRef>,
    /// "Clear after": "Don't clear", then the finite durations with when they end.
    pub clear_after: Vec<ClearAfterOption>,
    /// The option picked at first: 24 hours for a new status, else the preset the current
    /// one's end fits (`getTimeWindowKeyForExpiresAt`); `None` is "Don't clear".
    pub selected: Option<StatusDuration>,
}

/// A "Clear after" choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClearAfterOption {
    /// "1 hour (today at 7:00 PM)".
    pub label: String,
    /// `None` for "Don't clear".
    pub duration: Option<StatusDuration>,
}

/// The custom status modal's model, with the ends of "Clear after" counted from now in the
/// system's time zone.
#[must_use]
pub fn custom_status_modal(app: &App) -> CustomStatusModalModel {
    let now = app.notif_settings.now();
    let offset = app.utc_offset();
    let settings = settings_pages::time_settings(app);
    let clear_after = std::iter::once(ClearAfterOption {
        label: t(msg!("Don't clear")).to_owned(),
        duration: None,
    })
    .chain(StatusDuration::ALL.map(|duration| {
        let end = after(now, duration.as_duration());
        ClearAfterOption {
            label: format!(
                "{} ({})",
                duration_label(duration),
                relative_day_time(now, end, offset, settings)
            ),
            duration: Some(duration),
        }
    }))
    .collect();
    let current = app
        .session
        .user()
        .and_then(|user| custom_status(app, user.id));
    let default = Some(StatusDuration::Hours(24));
    let selected = match &current {
        None => default,
        Some(current) => match current.expires_at {
            None => None,
            Some(end) if end <= now => default,
            Some(end) => {
                let remaining = until(now, end);
                StatusDuration::ALL
                    .into_iter()
                    .find(|duration| remaining <= duration.as_duration() + EXPIRY_MATCH_TOLERANCE)
                    .or(StatusDuration::ALL.last().copied())
            }
        },
    };
    CustomStatusModalModel {
        text: current
            .as_ref()
            .and_then(|current| current.text.clone())
            .unwrap_or_default(),
        emoji: current.and_then(|current| current.emoji),
        clear_after,
        selected,
    }
}

/// "15 minutes", "1 hour", "3 days" (`TIME_WINDOW_LABEL_MESSAGES`).
fn duration_label(duration: StatusDuration) -> String {
    match duration {
        StatusDuration::Minutes(minutes) => tf!(
            "{minutes, plural, one {# minute} other {# minutes}}",
            minutes = minutes
        ),
        StatusDuration::Hours(hours) => {
            tf!(
                "{hours, plural, one {# hour} other {# hours}}",
                hours = hours
            )
        }
        StatusDuration::Days(days) => {
            tf!("{days, plural, one {# day} other {# days}}", days = days)
        }
    }
}

/// The submenu's window for a status duration.
fn window(duration: StatusDuration) -> crate::menus::mute::Window {
    use crate::menus::mute::Window;
    match duration {
        StatusDuration::Minutes(n) => Window::Minutes(n),
        StatusDuration::Hours(n) => Window::Hours(n),
        StatusDuration::Days(n) => Window::Days(n),
    }
}

/// "{dayLabel} at {timeString}" (`formatRelativeDayTimeLabel`, `CustomStatusModal.tsx:
/// 109-116`): "today", "tomorrow" or `getFormattedShortDate` ("Nov 17, 2026"), then
/// `getFormattedTime` ("6:15 PM"), with the account's time and date formats.
fn relative_day_time(
    now: Timestamp,
    end: Timestamp,
    offset: UtcOffset,
    settings: TimeSettings,
) -> String {
    let (now, end) = (now.as_offset_date_time(), end.as_offset_date_time());
    let days = (format::local(end, offset).date() - format::local(now, offset).date()).whole_days();
    let day = match days {
        0 => t(msg!("today")).to_owned(),
        1 => t(msg!("tomorrow")).to_owned(),
        _ => format::short_date(end, offset, settings),
    };
    tf!(
        "{dayLabel} at {timeString}",
        dayLabel = day,
        timeString = format::time(end, offset, settings)
    )
}

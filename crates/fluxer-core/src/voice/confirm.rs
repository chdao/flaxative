//! "Voice connection confirmation" (#1539): the user is already in the voice channel they are
//! joining, from another device.
//!
//! A port of the fork's `checkMultipleConnections` (`voice/engine/VoiceChannelConnector.tsx`,
//! called by `MediaEngineFacade.connectToVoiceChannel` after the user-limit check) and of
//! `VoiceConnectionConfirmModal.tsx` with `VoiceConnectionConfirmModalUtils.ts`:
//!
//! - **When.** Every join the original sends through `connectToVoiceChannel` asks: a click on
//!   a voice channel, "Join voice" of the call view, a move from another channel, answering or
//!   starting a DM call, "Try again", watching a stream in another channel, and the rejoin after
//!   a restart (the original's "Reconnect" of its restart nagbar). It asks when the user's own
//!   voice states in that channel name another connection id than this client's; another
//!   channel the user is in elsewhere does not count. A gateway reconnect never asks: the
//!   connection is not joined again, its op 4 is sent again with its connection id. Nothing is
//!   asked while the gateway is down (`if (!socket) return true`).
//! - **This client's own stale connections are not another device** (a deliberate addition:
//!   the original counts them). A connection whose `session_id` is a gateway session this client
//!   has held (the sessions of this run, and the last one of the run before, which the cached
//!   `READY` names) is a leftover of this client: after a crash, a kill or the app's own
//!   restart, or a join that timed out and was answered late. It is not counted, and a join of
//!   its channel ends it first, as "Switch to this device" would: the user is never asked about
//!   their own ghost, and is not shown twice in the channel.
//! - **"Switch to this device"** sends, for each other connection still in the channel, the
//!   original's `sendVoiceStateDisconnect`: op 4 `{guild_id, channel_id: null, self_mute: true,
//!   self_deaf: true, connection_id}` (the gateway ends any connection of the same user,
//!   whichever session holds it, and answers nothing when it is gone already), then joins.
//!   Nothing waits for the answer: the original does not, and a refused disconnect is not
//!   reported by the gateway (only peer-to-peer refusals reach the client), so the join goes
//!   ahead and the other connection stays, as with "Just join".
//! - **"Just join (keep other connections)"** joins as any join does, with the user's own mute
//!   and deafen switches: neither the new connection nor the other ones are muted or deafened
//!   (the original's `onJustJoin` is the plain `connectDirectly`). At the channel's connection
//!   limit (`voice_connection_limit`, default 5) the button is not offered and the text says
//!   so.
//! - **"Do nothing, I don't want to join"**, the X, a click beside the card and Escape join
//!   nothing.
//! - The count in the text is the one when the modal opened (the original passes
//!   `existingConnectionsCount` along); a connection that leaves meanwhile is not disconnected
//!   by "Switch to this device".
//!
//! The modal belongs to the account that joins: each account compares its own user's voice
//! states (multi-instance spec §8), and the modal shows while that account is in front.

use std::collections::VecDeque;

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::VoiceStateUpdateParams;
use fluxer_proto::stream::StreamKey;

use crate::App;
use crate::channels::Channels;
use crate::effect::{Effect, Effects};
use crate::machine::MachineVoice;
use crate::voice::{Voice, VoiceConnection, VoiceTarget};

/// The modal's title (`VOICE_CONNECTION_CONFIRMATION_DESCRIPTOR`).
pub const TITLE: &str = "Voice connection confirmation";
/// The primary button (`<Trans>Switch to this device</Trans>`).
pub const SWITCH_DEVICE: &str = "Switch to this device";
/// The second button, left out at the connection limit
/// (`<Trans>Just join (keep other connections)</Trans>`).
pub const JUST_JOIN: &str = "Just join (keep other connections)";
/// The last button (`<Trans>Do nothing, I don't want to join</Trans>`).
pub const CANCEL: &str = "Do nothing, I don't want to join";

/// A channel's connections per user when it names none
/// (`VOICE_CHANNEL_CONNECTION_LIMIT_DEFAULT`, also for DM calls).
pub const DEFAULT_CONNECTION_LIMIT: u16 =
    fluxer_proto::models::channel::GuildChannelCreate::VOICE_CONNECTION_LIMIT_DEFAULT;

/// How many gateway sessions of this client are remembered as its own.
const OWN_SESSIONS: usize = 16;

/// The modal's text: the plural forms of `VoiceConnectionConfirmModal.tsx:45-60`. `others`
/// is the number of the user's other connections, `limit` the channel's connection limit.
#[must_use]
pub fn body(others: usize, limit: u16) -> String {
    if allows_just_join(others, limit) {
        if others == 1 {
            "You're already connected to this voice channel from 1 other device. What would \
             you like to do?"
                .to_owned()
        } else {
            format!(
                "You're already connected to this voice channel from {others} other devices. \
                 What would you like to do?"
            )
        }
    } else if limit == 1 {
        "You're already using the one allowed connection for this voice channel. Switch to \
         this device or cancel."
            .to_owned()
    } else {
        format!(
            "You're already using all {limit} allowed connections for this voice channel. \
             Switch to this device or cancel."
        )
    }
}

/// `allowJustJoin = userStates.length < connectionLimit`.
#[must_use]
pub fn allows_just_join(others: usize, limit: u16) -> bool {
    others < usize::from(limit)
}

/// A button of the modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VoiceConnectionChoice {
    /// "Switch to this device": the other connections are disconnected, then this one joins.
    SwitchDevice,
    /// "Just join (keep other connections)".
    JustJoin,
    /// "Do nothing, I don't want to join", the X, the backdrop, Escape.
    Cancel,
}

/// The modal the store asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionConfirmModal {
    /// The channel being joined.
    pub target: VoiceTarget,
    /// The user's other connections in it when the modal opened.
    pub others: usize,
    /// The channel's connection limit.
    pub limit: u16,
    pub title: &'static str,
    pub body: String,
    /// Whether "Just join (keep other connections)" is offered.
    pub just_join: bool,
}

/// The modal to show, if a join is waiting for the user's answer.
#[must_use]
pub fn connection_confirm(app: &App) -> Option<ConnectionConfirmModal> {
    let pending = app.voice.confirm.pending.as_ref()?;
    let others = pending.others.len();
    let limit = connection_limit(&app.channels, pending.target);
    Some(ConnectionConfirmModal {
        target: pending.target,
        others,
        limit,
        title: TITLE,
        body: body(others, limit),
        just_join: allows_just_join(others, limit),
    })
}

/// The connections a user may hold in `target` (`resolveVoiceConnectionLimit`): the channel's
/// `voice_connection_limit`, the default for a DM call or a channel that names none.
fn connection_limit(channels: &Channels, target: VoiceTarget) -> u16 {
    if target.guild_id.is_none() {
        return DEFAULT_CONNECTION_LIMIT;
    }
    channels
        .by_id
        .get(&target.channel_id)
        .and_then(|channel| channel.voice_connection_limit)
        .filter(|limit| *limit > 0)
        .unwrap_or(DEFAULT_CONNECTION_LIMIT)
}

/// What the join waiting for the answer was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    /// A click on a voice channel, "Join voice", "Try again", "Accept" on an incoming DM call
    /// ([`UserAction::JoinVoice`](crate::UserAction::JoinVoice) and the others).
    Join,
    /// A DM call that may ring (the `CallEligibility` answer of "Start call").
    Begin { silent: bool },
    /// "Watch" or "Add stream" of a stream in another channel.
    Watch { key: StreamKey, add: bool },
}

/// A join waiting for the user's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pending {
    pub(crate) target: VoiceTarget,
    /// The user's other connections in the channel when it was asked.
    pub(crate) others: Vec<String>,
    pub(crate) then: Then,
}

/// The confirmation's part of [`Voice`].
#[derive(Clone, Debug, Default)]
pub(crate) struct Confirm {
    /// The join waiting for the user's answer.
    pub(crate) pending: Option<Pending>,
    /// The signed-in user, as the connection machine last heard.
    me: Option<Snowflake>,
    /// The gateway sessions this client has held, newest last: this run's and the last one
    /// of the run before.
    own_sessions: VecDeque<String>,
    /// The connection ids this client has held in this run, newest last: one it left is
    /// listed until the server's answer arrives, and is never another device.
    own_connections: VecDeque<String>,
    /// The gateway said it is not live (`GatewayState` other than `Ready`). Unknown counts as
    /// live, as before the runtime reports anything.
    gateway_down: bool,
}

impl Confirm {
    /// A gateway session of this client's.
    pub(crate) fn remember_session(&mut self, session_id: &str) {
        if session_id.is_empty() || self.own_sessions.iter().any(|known| known == session_id) {
            return;
        }
        if self.own_sessions.len() == OWN_SESSIONS {
            self.own_sessions.pop_front();
        }
        self.own_sessions.push_back(session_id.to_owned());
    }

    /// A connection id the server gave this client.
    pub(crate) fn remember_connection(&mut self, connection_id: &str) {
        if self
            .own_connections
            .iter()
            .any(|known| known == connection_id)
        {
            return;
        }
        if self.own_connections.len() == OWN_SESSIONS {
            self.own_connections.pop_front();
        }
        self.own_connections.push_back(connection_id.to_owned());
    }

    pub(crate) fn set_me(&mut self, me: Snowflake) {
        self.me = Some(me);
    }

    pub(crate) fn set_gateway_live(&mut self, live: bool) {
        self.gateway_down = !live;
    }

    fn is_own_session(&self, session_id: Option<&String>) -> bool {
        session_id.is_some_and(|session| self.own_sessions.contains(session))
    }
}

impl Voice {
    /// The session of the last `READY` of the run before (the cached one), at startup: its
    /// connections are this client's leftovers, not another device.
    pub(crate) fn remember_previous_session(&mut self, session_id: &str) {
        self.confirm.remember_session(session_id);
    }

    /// The user's connections in `target` other than this client's, split into those of
    /// another device and those this client left behind (its own gateway sessions).
    fn own_elsewhere(&self, target: VoiceTarget) -> (Vec<String>, Vec<String>) {
        let Some(me) = self.confirm.me else {
            return (Vec::new(), Vec::new());
        };
        let own = self.connection.connection_id();
        let mut devices = Vec::new();
        let mut ghosts = Vec::new();
        for state in self.states.in_channel(target.channel_id) {
            if state.user_id != me
                || state.guild_id != target.guild_id
                || Some(state.connection_id.as_str()) == own
                // Left by this client already; the server's answer is on its way.
                || self.confirm.own_connections.contains(&state.connection_id)
            {
                continue;
            }
            if self.confirm.is_own_session(state.session_id.as_ref()) {
                ghosts.push(state.connection_id.clone());
            } else {
                devices.push(state.connection_id.clone());
            }
        }
        (devices, ghosts)
    }

    /// Starts the join `then` of `target`, or asks first when the user is in that channel on
    /// another device.
    pub(crate) fn join_or_ask(
        &mut self,
        machine: &MachineVoice,
        target: VoiceTarget,
        then: Then,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        if let Some(others) = self.must_ask(target) {
            tracing::info!(
                channel = %target.channel_id,
                others = others.len(),
                "voice: already connected from another device; asking"
            );
            self.confirm.pending = Some(Pending {
                target,
                others,
                then,
            });
            return;
        }
        self.proceed(machine, target, then, channels, effects);
    }

    /// The user's other connections that make a join of `target` ask, if it must.
    fn must_ask(&self, target: VoiceTarget) -> Option<Vec<String>> {
        if self.confirm.gateway_down {
            return None;
        }
        // Already there or on the way: the join changes nothing.
        let heading_there = !matches!(
            self.connection,
            VoiceConnection::Idle | VoiceConnection::Failed { .. }
        ) && self.connection.target() == Some(target);
        if heading_there {
            return None;
        }
        let (devices, _) = self.own_elsewhere(target);
        (!devices.is_empty()).then_some(devices)
    }

    /// The join itself: this client's leftovers in the channel end first, then `then` runs.
    fn proceed(
        &mut self,
        machine: &MachineVoice,
        target: VoiceTarget,
        then: Then,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        let (_, ghosts) = self.own_elsewhere(target);
        if !ghosts.is_empty() {
            tracing::info!(
                channel = %target.channel_id,
                count = ghosts.len(),
                "voice: ending this client's stale connections in the channel"
            );
        }
        for connection_id in ghosts {
            disconnect(target, connection_id, effects);
        }
        match then {
            Then::Join => self.join(machine, target, effects),
            Then::Begin { silent } => {
                if let Some(me) = self.confirm.me {
                    self.begin_call(machine, target.channel_id, silent, me, channels, effects);
                }
            }
            Then::Watch { key, add } => self.watch_now(machine, &key, add, effects),
        }
    }

    /// The user's answer to the modal.
    pub(crate) fn answer_confirm(
        &mut self,
        machine: &MachineVoice,
        choice: VoiceConnectionChoice,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        let Some(pending) = self.confirm.pending.take() else {
            return;
        };
        let Pending {
            target,
            others,
            then,
        } = pending;
        match choice {
            VoiceConnectionChoice::Cancel => {
                tracing::info!(channel = %target.channel_id, "voice: not joining (another device is in the channel)");
            }
            VoiceConnectionChoice::JustJoin => {
                let limit = connection_limit(channels, target);
                if !allows_just_join(others.len(), limit) {
                    tracing::debug!("voice: \"Just join\" is not offered at the connection limit");
                    return;
                }
                tracing::info!(channel = %target.channel_id, "voice: joining besides the other devices");
                self.proceed(machine, target, then, channels, effects);
            }
            VoiceConnectionChoice::SwitchDevice => {
                // Only those still there: one that left or moved meanwhile is not ended.
                let (still_there, _) = self.own_elsewhere(target);
                let leaving: Vec<String> = others
                    .into_iter()
                    .filter(|connection_id| still_there.contains(connection_id))
                    .collect();
                tracing::info!(
                    channel = %target.channel_id,
                    count = leaving.len(),
                    "voice: switching to this device"
                );
                for connection_id in leaving {
                    disconnect(target, connection_id, effects);
                }
                self.proceed(machine, target, then, channels, effects);
            }
        }
    }
}

/// `sendVoiceStateDisconnect(guildId, connectionId)`: op 4 with no channel for that connection.
fn disconnect(target: VoiceTarget, connection_id: String, effects: &mut Effects<'_>) {
    let leave = VoiceStateUpdateParams::leave(target.guild_id, Some(connection_id));
    effects.push(Effect::SendGateway(leave.into_envelope()));
}

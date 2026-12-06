//! DM and group-DM calls: who is being rung, the incoming call, and starting, answering,
//! declining and leaving one.
//!
//! A port of the fork's `CallState.ts` / `CallStateMachine.ts` (the calls the gateway
//! announced), `CallInitiator.ts` (whom this client rang), `CallCommands.ts` (what the
//! buttons do) and the ringing rule of `IncomingCallManager.tsx`. A call has no guild: its
//! voice connection is the ordinary one with `guild_id: null` in op 4.
//!
//! With several accounts (multi-instance spec §8) a call rings on whichever account it is
//! for, in front or not, and [`ringing`] names the account ([`ring_label`]). The ring is not
//! played over another account's call, as it is not over this account's own.

use std::collections::HashMap;
use std::time::Duration;

use fluxer_proto::gateway::{CallData, CallVoiceState};
use fluxer_proto::{GatewayEvent, Snowflake};

use crate::app::App;
use crate::channels::Channels;
use crate::client::{AccountKey, ClientView};
use crate::effect::{ApiRequest, Effect, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::{EffectId, TimerId};
use crate::machine::MachineVoice;
use crate::voice::confirm::Then;
use crate::voice::port::{AudioCommand, Chime};
use crate::voice::{Voice, VoiceConnection, VoiceTarget};

/// How often the ring is played again while a call rings: the length of the original's
/// `incoming-ring.mp3` (4.5715 s), which it plays in a loop.
pub const RING_PERIOD: Duration = Duration::from_millis(4572);

/// The API error code of a ring the server refuses because the account starts too many new
/// conversations (`APIErrorCodes.NEW_CONVERSATIONS_LIMITED`).
const NEW_CONVERSATIONS_LIMITED: &str = "NEW_CONVERSATIONS_LIMITED";

/// One call, as `CALL_CREATE` and `CALL_UPDATE` describe it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Call {
    /// The users still being rung.
    pub ringing: Vec<Snowflake>,
    /// Who is in the call.
    pub voice_states: Vec<CallVoiceState>,
    /// The "call started" message in the channel. A different one is a new call.
    pub message_id: Option<Snowflake>,
    /// The voice region the call runs in.
    pub region: Option<String>,
}

/// The calls the client knows of, by DM channel.
#[derive(Clone, Debug, Default)]
pub struct Calls {
    pub by_channel: HashMap<Snowflake, Call>,
    /// The call that rings for this user and that the UI offers to answer: the one that has
    /// been ringing longest. A call this client started or is in never is.
    pub incoming: Option<Snowflake>,
    /// The channel of a call that could not be started because the server does not let this
    /// user ring its recipients ("call not ringable" in the original). Stays until the next
    /// attempt to start a call.
    pub not_ringable: Option<Snowflake>,
    /// The incoming calls in order of arrival; `incoming` is the first.
    queue: Vec<Snowflake>,
    /// Whom this client rang, by channel (`CallInitiator`).
    initiated: HashMap<Snowflake, Vec<Snowflake>>,
    /// The eligibility question `StartCall` asked and has no answer to yet.
    checking: Option<(EffectId, Snowflake)>,
    /// A call that was started: its recipients are rung once the room is joined.
    pending_ring: Option<PendingRing>,
    /// The ring request that is on its way.
    ring_request: Option<(EffectId, Snowflake)>,
    /// The timer that plays the ring again; `None` while nothing rings.
    ring_timer: Option<TimerId>,
}

#[derive(Clone, Debug)]
struct PendingRing {
    channel_id: Snowflake,
    /// Empty when the client does not know the channel's recipients: everyone is rung.
    recipients: Vec<Snowflake>,
}

impl Calls {
    /// `CALL_CREATE` and `CALL_UPDATE`: the call as it is now. A call with another "call
    /// started" message than the known one is a new call in the same channel.
    fn upsert(&mut self, data: &CallData) {
        let channel_id = data.channel_id;
        let another_call = self
            .by_channel
            .get(&channel_id)
            .is_some_and(|call| is_different_call(call, data));
        if another_call {
            self.initiated.remove(&channel_id);
            self.by_channel.remove(&channel_id);
        }
        let call = self.by_channel.entry(channel_id).or_default();
        call.ringing = distinct_sorted(&data.ringing);
        call.voice_states.clone_from(&data.voice_states);
        // An update may leave these out; what is known stays.
        if data.message_id.is_some() {
            call.message_id = data.message_id;
        }
        if data.region.is_some() {
            call.region.clone_from(&data.region);
        }
    }

    fn remove(&mut self, channel_id: Snowflake) {
        self.by_channel.remove(&channel_id);
        self.initiated.remove(&channel_id);
    }

    /// A new gateway session: the server announces the calls that still exist again.
    fn forget_announced(&mut self) {
        self.by_channel.clear();
    }

    /// This user is no longer rung in `channel_id`, as far as this client is concerned (the
    /// server says so itself a moment later).
    fn stop_ringing_me(&mut self, channel_id: Snowflake, me: Snowflake) {
        if let Some(call) = self.by_channel.get_mut(&channel_id) {
            call.ringing.retain(|user| *user != me);
        }
    }

    /// Those in `channel_id` who are still being rung because of this client; everyone
    /// still being rung when this client rang nobody (`initiatedRingingRecipients`).
    fn ringing_because_of_me(&self, channel_id: Snowflake) -> Vec<Snowflake> {
        let ringing = self
            .by_channel
            .get(&channel_id)
            .map(|call| call.ringing.as_slice())
            .unwrap_or_default();
        match self.initiated.get(&channel_id) {
            Some(initiated) => ringing
                .iter()
                .copied()
                .filter(|user| initiated.contains(user))
                .collect(),
            None => ringing.to_vec(),
        }
    }
}

impl Voice {
    /// Runs the calls for one event. Called only while an account is logged in, after the
    /// connection machine took the event in: the ring and the incoming call depend on where
    /// the connection is.
    pub(crate) fn reduce_calls(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        me: Snowflake,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::Gateway(GatewayEvent::Ready(_)) => self.calls.forget_announced(),
            CoreEvent::Gateway(GatewayEvent::CallCreate(data) | GatewayEvent::CallUpdate(data)) => {
                self.calls.upsert(data);
            }
            CoreEvent::Gateway(GatewayEvent::CallDelete(deleted)) => {
                self.calls.remove(deleted.channel_id);
            }
            CoreEvent::User(UserAction::StartCall(channel_id)) => {
                self.start_call(*channel_id, effects);
            }
            CoreEvent::User(UserAction::AcceptCall(channel_id)) => {
                self.calls.stop_ringing_me(*channel_id, me);
                // `joinCall` → `connectToVoiceChannel`: asks when the user is in the call on
                // another device (#1539).
                self.join_or_ask(
                    machine,
                    call_target(*channel_id),
                    Then::Join,
                    channels,
                    effects,
                );
            }
            CoreEvent::User(UserAction::DeclineCall(channel_id)) => {
                self.decline_call(*channel_id, me, effects);
            }
            CoreEvent::User(UserAction::EndCall(channel_id)) => {
                self.end_call(*channel_id, effects);
            }
            CoreEvent::Api(ApiResult::CallEligibility {
                channel_id,
                eligibility,
            }) => {
                if self
                    .calls
                    .checking
                    .is_some_and(|(_, asked)| asked == *channel_id)
                {
                    self.calls.checking = None;
                    if eligibility.ringable {
                        // `startCall` → `connectToVoiceChannel` (#1539): nobody is rung
                        // unless the user goes ahead.
                        self.join_or_ask(
                            machine,
                            call_target(*channel_id),
                            Then::Begin {
                                silent: eligibility.silent,
                            },
                            channels,
                            effects,
                        );
                    } else {
                        self.calls.not_ringable = Some(*channel_id);
                    }
                }
            }
            CoreEvent::EffectFailed { id, error } => {
                self.on_call_request_failed(*id, error, effects)
            }
            CoreEvent::Timer(id) if self.calls.ring_timer == Some(*id) => {
                // The round is over; `settle` starts the next one if the call still rings.
                self.calls.ring_timer = None;
            }
            _ => {}
        }
        // Another account's call is a conversation too (spec §8).
        let in_call_elsewhere = machine.owner.is_some();
        self.settle_calls(me, in_call_elsewhere, effects);
    }

    /// The call button of a DM (`checkAndStartCall`): first ask the server whether its
    /// recipients may be rung.
    fn start_call(&mut self, channel_id: Snowflake, effects: &mut Effects<'_>) {
        self.calls.not_ringable = None;
        let already_there = !matches!(self.connection, VoiceConnection::Failed { .. })
            && self.connection.target() == Some(call_target(channel_id));
        if already_there {
            return;
        }
        let id = effects.api(ApiRequest::CallEligibility { channel_id });
        self.calls.checking = Some((id, channel_id));
    }

    /// The server lets the call start (`startCall`): join, and ring once in the room.
    pub(super) fn begin_call(
        &mut self,
        machine: &MachineVoice,
        channel_id: Snowflake,
        silent: bool,
        me: Snowflake,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        if !silent {
            let recipients: Vec<Snowflake> = channels
                .by_id
                .get(&channel_id)
                .map(|channel| {
                    channel
                        .recipients
                        .iter()
                        .map(|user| user.id)
                        .filter(|user| *user != me)
                        .collect()
                })
                .unwrap_or_default();
            if recipients.is_empty() {
                self.calls.initiated.remove(&channel_id);
            } else {
                self.calls.initiated.insert(channel_id, recipients.clone());
            }
            self.calls.pending_ring = Some(PendingRing {
                channel_id,
                recipients,
            });
        }
        self.join(machine, call_target(channel_id), effects);
    }

    /// "Decline" on an incoming call (`rejectCall`): nobody is rung for it any more.
    fn decline_call(&mut self, channel_id: Snowflake, me: Snowflake, effects: &mut Effects<'_>) {
        self.calls.stop_ringing_me(channel_id, me);
        if self.is_in_call(channel_id) {
            self.leave(effects);
        }
        effects.api(ApiRequest::StopRinging {
            channel_id,
            recipients: None,
        });
        self.calls.initiated.remove(&channel_id);
    }

    /// Hanging up (`leaveCall`): those this client rang and who have not answered are no
    /// longer rung, and the client leaves. The call itself ends on the server when its last
    /// participant has left; `POST /call/end` is not sent, as the original never sends it.
    fn end_call(&mut self, channel_id: Snowflake, effects: &mut Effects<'_>) {
        if self
            .calls
            .pending_ring
            .as_ref()
            .is_some_and(|pending| pending.channel_id == channel_id)
        {
            self.calls.pending_ring = None;
        }
        if self
            .calls
            .checking
            .is_some_and(|(_, asked)| asked == channel_id)
        {
            self.calls.checking = None;
        }
        let to_stop = self.calls.ringing_because_of_me(channel_id);
        if !to_stop.is_empty() {
            effects.api(ApiRequest::StopRinging {
                channel_id,
                recipients: Some(to_stop),
            });
        }
        self.calls.initiated.remove(&channel_id);
        let here = self
            .connection
            .target()
            .is_some_and(|target| target == call_target(channel_id));
        if here {
            self.leave(effects);
        }
    }

    fn on_call_request_failed(
        &mut self,
        id: EffectId,
        error: &CoreError,
        effects: &mut Effects<'_>,
    ) {
        if self.calls.checking.is_some_and(|(asked, _)| asked == id) {
            tracing::warn!(%error, "could not check whether the call can ring");
            self.calls.checking = None;
            return;
        }
        let Some((_, channel_id)) = self.calls.ring_request.filter(|(ring, _)| *ring == id) else {
            return;
        };
        self.calls.ring_request = None;
        let refused = matches!(
            error,
            CoreError::Http { code: Some(code), .. } if code == NEW_CONVERSATIONS_LIMITED
        );
        if refused {
            // As the original: a call nobody can be rung for is not held.
            self.calls.not_ringable = Some(channel_id);
            self.end_call(channel_id, effects);
        } else {
            tracing::warn!(%error, "could not ring the call's recipients");
        }
    }

    /// Whether the client is in the room of this channel's call.
    fn is_in_call(&self, channel_id: Snowflake) -> bool {
        match &self.connection {
            VoiceConnection::Connected { target, .. }
            | VoiceConnection::Reconnecting { target, .. } => *target == call_target(channel_id),
            _ => false,
        }
    }

    /// Brings what follows from the calls and the connection in line with them: the ring
    /// owed to a call this client started, the incoming call, and the ring sound.
    fn settle_calls(&mut self, me: Snowflake, in_call_elsewhere: bool, effects: &mut Effects<'_>) {
        // A started call rings its recipients once this client is in the room.
        if let Some(pending) = &self.calls.pending_ring {
            let channel_id = pending.channel_id;
            let target = self.connection.target();
            if matches!(self.connection, VoiceConnection::Connected { .. })
                && target == Some(call_target(channel_id))
            {
                let recipients =
                    (!pending.recipients.is_empty()).then(|| pending.recipients.clone());
                let id = effects.api(ApiRequest::Ring {
                    channel_id,
                    recipients,
                });
                self.calls.ring_request = Some((id, channel_id));
                self.calls.pending_ring = None;
            } else if target != Some(call_target(channel_id)) {
                // The join was given up.
                self.calls.pending_ring = None;
            }
        }

        // Incoming: rings for me, not started by me, and not the call I am in.
        let mut ringing_for_me: Vec<Snowflake> = self
            .calls
            .by_channel
            .iter()
            .filter(|(channel_id, call)| {
                call.ringing.contains(&me)
                    && !self.calls.initiated.contains_key(channel_id)
                    && !self.is_in_call(**channel_id)
            })
            .map(|(channel_id, _)| *channel_id)
            .collect();
        ringing_for_me.sort_unstable();
        self.calls
            .queue
            .retain(|channel_id| ringing_for_me.contains(channel_id));
        for channel_id in ringing_for_me {
            if !self.calls.queue.contains(&channel_id) {
                self.calls.queue.push(channel_id);
            }
        }
        self.calls.incoming = self.calls.queue.first().copied();

        // The ring: not over a conversation, nor while one is being joined.
        let should_ring = self.calls.incoming.is_some()
            && !in_call_elsewhere
            && matches!(
                self.connection,
                VoiceConnection::Idle | VoiceConnection::Failed { .. }
            );
        if !should_ring {
            self.calls.ring_timer = None;
        } else if self.calls.ring_timer.is_none() {
            effects.push(Effect::Audio(AudioCommand::PlayChime(Chime::IncomingCall)));
            self.calls.ring_timer = Some(effects.schedule(RING_PERIOD));
        }
    }
}

/// A call that rings for the user on one of the client's accounts (multi-instance spec §8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RingingCall {
    /// The account the call is for.
    pub account: AccountKey,
    /// The DM or group DM, on that account.
    pub channel_id: Snowflake,
    /// The account's group label when the client has several accounts
    /// ([`ring_label`]); `None` with one.
    pub label: Option<String>,
}

/// What names the account `app` in its ring: its group label from the machine when the
/// client has several accounts; `None` with one (the ring is today's).
#[must_use]
pub fn ring_label(app: &App) -> Option<String> {
    let accounts = &app.machine.accounts;
    if accounts.len() < 2 {
        return None;
    }
    accounts
        .iter()
        .find(|brief| brief.key == app.key())
        .map(|brief| brief.label.clone())
        .filter(|label| !label.is_empty())
}

/// The call that rings for the user, on any account (spec §8): the front account's when it
/// has one, else the first account's in rail order that has one, with the account's label.
#[must_use]
pub fn ringing(view: &ClientView<'_>) -> Option<RingingCall> {
    let front = view
        .front
        .and_then(|front| view.accounts.iter().find(|(key, _)| *key == front));
    front
        .into_iter()
        .chain(view.accounts.iter())
        .find_map(|(key, app)| {
            let channel_id = app.voice.calls.incoming?;
            Some(RingingCall {
                account: *key,
                channel_id,
                label: ring_label(app),
            })
        })
}

/// Where the voice connection of a call goes: the DM channel, without a guild.
fn call_target(channel_id: Snowflake) -> VoiceTarget {
    VoiceTarget {
        guild_id: None,
        channel_id,
    }
}

/// `isDifferentCallInstance`: both name their "call started" message and the two differ.
fn is_different_call(known: &Call, data: &CallData) -> bool {
    matches!((known.message_id, data.message_id), (Some(a), Some(b)) if a != b)
}

/// `normalizeCallUserIds`: each user once, in id order.
fn distinct_sorted(users: &[Snowflake]) -> Vec<Snowflake> {
    let mut users = users.to_vec();
    users.sort_unstable();
    users.dedup();
    users
}

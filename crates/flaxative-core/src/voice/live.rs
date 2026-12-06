//! The live room: who is in the LiveKit room with this client, what they publish, who is
//! speaking and how far away the server is (Voice spec §5.2 "Subscription policy", "Gain",
//! "Speaking" and "Chimes").
//!
//! The room reports its participants by LiveKit identity, `user_<user id>_<connection id>`.
//! After every event two things are brought in line with the state, each told only when it
//! changed:
//!
//! - the room receives a participant's microphone exactly while this client is not
//!   effectively deafened and the user is not locally muted
//!   ([`VoiceCommand::SetSubscribed`]);
//! - it receives a participant's screen share exactly while it is watched, and the share's
//!   sound while it is watched and this client is not effectively deafened (spec §6.3
//!   "Subscriptions"). Cameras are received while the call view shows them, which
//!   [`camera::remote`](crate::voice::camera::remote) decides and tells the room. Screen-share
//!   and camera publications are kept per participant ([`LiveParticipant::screen_share`],
//!   [`LiveParticipant::camera`]) for the streams and the cameras to find;
//! - the mixer plays a participant at the gain of their volume times the output volume, and
//!   a watched share's sound at the gain of its stream volume times the output volume
//!   ([`AudioCommand::SetGain`]).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

use fluxer_proto::gateway::VoiceState;
use fluxer_proto::{GatewayEvent, Snowflake};

use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::ids::TimerId;
use crate::machine::MachineVoice;
use crate::voice::Voice;
use crate::voice::connection::VoiceConnection;
use crate::voice::port::{
    AudioCommand, AudioEvent, Chime, PlaybackSource, TrackSource, VoiceCommand, VoiceEvent,
};
use crate::voice::speaking::{LevelDetector, speaking_threshold_rms};
use crate::voice::stream::stream_gain;
use crate::voice::volumes::participant_gain;

/// How many round-trip times the room keeps, for the connection details' graph.
pub const RTT_HISTORY_LEN: usize = 60;

/// For this long after the join sound of a connection, another join of the same connection
/// makes no sound (the original's `JOIN_CHIME_DUPLICATE_WINDOW_MS`).
pub const JOIN_CHIME_WINDOW: Duration = Duration::from_millis(2000);

/// How many connections the duplicate window remembers (the original's
/// `RECENT_JOIN_CHIME_MAX_ENTRIES`).
const RECENT_JOINS_MAX: usize = 64;

/// Splits a LiveKit identity, `user_<user id>_<connection id>` (the original's
/// `user_(\d+)_(.+)`), into the user and the connection. `None` for anything else.
#[must_use]
pub fn parse_identity(identity: &str) -> Option<(Snowflake, &str)> {
    let rest = identity.strip_prefix("user_")?;
    let (digits, connection_id) = rest.split_once('_')?;
    if digits.is_empty() || connection_id.is_empty() {
        return None;
    }
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let user_id = digits.parse::<u64>().ok()?;
    Some((Snowflake(user_id), connection_id))
}

/// A track a participant publishes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveTrack {
    /// LiveKit's id of the publication.
    pub sid: String,
    pub source: TrackSource,
    /// The publisher muted the track.
    pub muted: bool,
}

/// A remote participant of the room: one connection (device) of one user.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveParticipant {
    /// The LiveKit identity, `user_<user id>_<connection id>`.
    pub identity: String,
    pub user_id: Snowflake,
    /// The connection id, as in the participant's voice state.
    pub connection_id: String,
    /// What the participant publishes, in the order it was published.
    pub tracks: Vec<LiveTrack>,
    /// LiveKit counts the participant among the active speakers.
    pub active_speaker: bool,
    /// The level detector on the participant's received audio.
    level: LevelDetector,
    /// What the room was last told about receiving the microphone; `None` if nothing.
    told_subscribed: Option<bool>,
    /// The gain the mixer was last told; `None` if none.
    told_gain: Option<f32>,
    /// What the room was last told about receiving the screen share: the publication and
    /// whether; `None` if nothing.
    told_screen: Option<(String, bool)>,
    /// The same for the screen share's sound.
    told_screen_audio: Option<(String, bool)>,
    /// The gain of the screen share's sound the mixer was last told; `None` if none.
    told_stream_gain: Option<f32>,
}

impl LiveParticipant {
    fn new(identity: &str, user_id: Snowflake, connection_id: &str) -> Self {
        Self {
            identity: identity.to_owned(),
            user_id,
            connection_id: connection_id.to_owned(),
            tracks: Vec::new(),
            active_speaker: false,
            level: LevelDetector::default(),
            told_subscribed: None,
            told_gain: None,
            told_screen: None,
            told_screen_audio: None,
            told_stream_gain: None,
        }
    }

    /// Whether the participant publishes a microphone.
    #[must_use]
    pub fn has_microphone(&self) -> bool {
        self.microphone().next().is_some()
    }

    /// Whether the participant publishes a microphone that is not muted.
    #[must_use]
    pub fn microphone_enabled(&self) -> bool {
        self.microphone().any(|track| !track.muted)
    }

    /// Whether the participant makes sound: LiveKit says so, or the level of the received
    /// audio does. Whether that is shown is [`Voice::participant_speaking`]'s call.
    #[must_use]
    pub fn is_audible(&self) -> bool {
        self.active_speaker || self.level.speaking()
    }

    /// The participant's screen-share video publication, if it publishes one.
    #[must_use]
    pub fn screen_share(&self) -> Option<&LiveTrack> {
        self.track(TrackSource::ScreenShare)
    }

    /// The participant's screen-share audio publication, if it publishes one.
    #[must_use]
    pub fn screen_share_audio(&self) -> Option<&LiveTrack> {
        self.track(TrackSource::ScreenShareAudio)
    }

    /// The participant's camera publication, if it publishes one.
    #[must_use]
    pub fn camera(&self) -> Option<&LiveTrack> {
        self.track(TrackSource::Camera)
    }

    /// The latest publication of a source.
    fn track(&self, source: TrackSource) -> Option<&LiveTrack> {
        self.tracks
            .iter()
            .rev()
            .find(|track| track.source == source)
    }

    fn microphone(&self) -> impl Iterator<Item = &LiveTrack> {
        self.tracks
            .iter()
            .filter(|track| track.source == TrackSource::Microphone)
    }

    /// Forgets what the room and the mixer were told about the microphone, so that both
    /// are told again.
    fn forget_told(&mut self) {
        self.told_subscribed = None;
        self.told_gain = None;
    }

    /// Forgets what the room was told to receive of the screen share, so that it is told
    /// again; what it was told not to receive it does not receive anyway.
    fn forget_received_screen(&mut self) {
        let received = |told: &Option<(String, bool)>| told.as_ref().is_some_and(|told| told.1);
        if received(&self.told_screen) {
            self.told_screen = None;
        }
        if received(&self.told_screen_audio) {
            self.told_screen_audio = None;
            self.told_stream_gain = None;
        }
    }
}

/// The LiveKit room this client is in, as the session and the audio engine report it. Empty
/// outside a room.
#[derive(Clone, Debug, Default)]
pub struct LiveRoom {
    /// The remote participants by identity. This client's own connection is not among them.
    participants: BTreeMap<String, LiveParticipant>,
    rtt: Option<Duration>,
    rtt_history: VecDeque<Duration>,
    /// The level detector on this client's own processed microphone signal.
    local: LevelDetector,
    /// The channel `present` describes.
    chime_channel: Option<Snowflake>,
    /// The connections in this client's channel as of the last event, to tell a join and a
    /// leave from a change in place.
    present: BTreeSet<String>,
    /// Those of `present` that were streaming (`self_stream`) as of the last event, to tell a
    /// stream starting or ending from a state that merely arrives again (#1527).
    streaming: BTreeSet<String>,
    /// The connections whose join sound played within [`JOIN_CHIME_WINDOW`], each with the
    /// timer that ends its window.
    recent_joins: VecDeque<(String, TimerId)>,
}

impl LiveRoom {
    /// The remote participants, ordered by identity.
    pub fn participants(&self) -> impl Iterator<Item = &LiveParticipant> {
        self.participants.values()
    }

    /// One participant by LiveKit identity.
    #[must_use]
    pub fn participant(&self, identity: &str) -> Option<&LiveParticipant> {
        self.participants.get(identity)
    }

    /// The participants that are devices of one user.
    pub fn of_user(&self, user_id: Snowflake) -> impl Iterator<Item = &LiveParticipant> {
        self.participants()
            .filter(move |participant| participant.user_id == user_id)
    }

    /// The last round-trip time of the signalling connection the room reported.
    #[must_use]
    pub fn rtt(&self) -> Option<Duration> {
        self.rtt
    }

    /// The last [`RTT_HISTORY_LEN`] round-trip times, oldest first.
    pub fn rtt_history(&self) -> impl Iterator<Item = Duration> + '_ {
        self.rtt_history.iter().copied()
    }

    /// Forgets everything: this client left the room.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Forgets the room but not what was heard in the channel: the room is being replaced
    /// (a new token, another region) and will announce its participants again.
    pub(crate) fn reset_room(&mut self) {
        self.participants.clear();
        self.rtt = None;
        self.rtt_history.clear();
        self.local = LevelDetector::default();
    }

    /// The participant with this identity, created if the room has not announced it yet
    /// (a track can be reported before its participant). `None` for an identity that is
    /// not a user's connection, and for this client's own.
    fn ensure(&mut self, identity: &str, own: Option<&Own<'_>>) -> Option<&mut LiveParticipant> {
        let (user_id, connection_id) = parse_identity(identity)?;
        if own.is_some_and(|own| own.user_id == user_id && own.connection_id == connection_id) {
            return None;
        }
        Some(
            self.participants
                .entry(identity.to_owned())
                .or_insert_with(|| LiveParticipant::new(identity, user_id, connection_id)),
        )
    }

    fn record_rtt(&mut self, rtt: Duration) {
        self.rtt = Some(rtt);
        if self.rtt_history.len() >= RTT_HISTORY_LEN {
            self.rtt_history.pop_front();
        }
        self.rtt_history.push_back(rtt);
    }
}

/// This client's own connection, which the room reports like any other participant.
struct Own<'a> {
    user_id: Snowflake,
    connection_id: &'a str,
}

impl Voice {
    /// Runs the live room for one event. Called only while an account is logged in, after
    /// the voice states and the connection machine took the event in.
    pub(crate) fn reduce_live(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        me: Snowflake,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::SetUserVolume { user_id, percent }) => {
                self.volumes.set_volume(*user_id, *percent);
            }
            CoreEvent::User(UserAction::SetLocalMute { user_id, muted }) => {
                self.volumes.set_local_mute(*user_id, *muted);
            }
            CoreEvent::Voice(event) => {
                if self.has_room() {
                    self.on_live_room(event, me, effects);
                }
            }
            // About 40 of these a second, and none of them changes what the room or the
            // mixer has to be told.
            CoreEvent::Audio(event) => {
                if self.has_room() {
                    self.on_levels(machine, event);
                }
                return;
            }
            CoreEvent::Timer(id) => self.live.recent_joins.retain(|(_, timer)| timer != id),
            CoreEvent::Gateway(GatewayEvent::VoiceStateUpdate(state)) => {
                self.chime_for(state, me, effects);
            }
            _ => {}
        }
        self.follow_channel();
        self.sync_live(machine, effects);
    }

    /// Whether a room was asked for and not left: what it reports is about the current
    /// connection.
    pub(crate) fn has_room(&self) -> bool {
        matches!(self.connection, VoiceConnection::Connecting { .. }) || self.connection.is_live()
    }

    /// The channel this client is in right now. While a move waits for the server, that is
    /// still the channel it comes from.
    pub(crate) fn live_channel(&self) -> Option<Snowflake> {
        match &self.connection {
            VoiceConnection::Connected { target, .. }
            | VoiceConnection::Reconnecting { target, .. } => Some(target.channel_id),
            VoiceConnection::AwaitingServer {
                moving: Some(from), ..
            } => Some(from.channel_id),
            _ => None,
        }
    }

    fn on_live_room(&mut self, event: &VoiceEvent, me: Snowflake, effects: &mut Effects<'_>) {
        let own = self.connection.connection_id().map(|connection_id| Own {
            user_id: me,
            connection_id,
        });
        let live = &mut self.live;
        match event {
            VoiceEvent::ParticipantJoined { identity } => {
                if live.ensure(identity, own.as_ref()).is_none() {
                    tracing::debug!("ignoring a participant that is not a user's connection");
                }
            }
            VoiceEvent::ParticipantLeft { identity } => {
                live.participants.remove(identity);
            }
            VoiceEvent::TrackPublished {
                identity,
                sid,
                source,
            } => {
                let Some(participant) = live.ensure(identity, own.as_ref()) else {
                    return;
                };
                participant.tracks.retain(|track| track.sid != *sid);
                participant.tracks.push(LiveTrack {
                    sid: sid.clone(),
                    source: *source,
                    muted: false,
                });
                match source {
                    // A new publication: the room knows nothing about it yet.
                    TrackSource::Microphone => participant.forget_told(),
                    // Received while watched; told with the others below.
                    TrackSource::ScreenShare | TrackSource::ScreenShareAudio => {}
                    // Received while shown: `camera::remote` tells the room, after this.
                    TrackSource::Camera => {}
                    // Not received. The room is told so, as the original does, rather
                    // than left to its defaults.
                    TrackSource::Unknown => {
                        effects.push(Effect::Voice(VoiceCommand::SetSubscribed {
                            identity: identity.clone(),
                            source: *source,
                            subscribed: false,
                        }));
                    }
                }
            }
            VoiceEvent::TrackUnpublished { identity, sid } => {
                if let Some(participant) = live.participants.get_mut(identity) {
                    participant.tracks.retain(|track| track.sid != *sid);
                    if !participant.has_microphone() {
                        participant.forget_told();
                    }
                }
            }
            VoiceEvent::TrackMuted {
                identity,
                sid,
                muted,
            } => {
                if let Some(track) = live.participants.get_mut(identity).and_then(|participant| {
                    participant
                        .tracks
                        .iter_mut()
                        .find(|track| track.sid == *sid)
                }) {
                    track.muted = *muted;
                }
            }
            VoiceEvent::ActiveSpeakers(speakers) => {
                for participant in live.participants.values_mut() {
                    participant.active_speaker = speakers.contains(&participant.identity);
                }
            }
            VoiceEvent::Rtt(rtt) => live.record_rtt(*rtt),
            // The restored connection may be a new one underneath, on which nothing is
            // received until asked for.
            VoiceEvent::Reconnected => {
                for participant in live.participants.values_mut() {
                    participant.forget_told();
                    participant.forget_received_screen();
                }
            }
            _ => {}
        }
    }

    fn on_levels(&mut self, machine: &MachineVoice, event: &AudioEvent) {
        let threshold = speaking_threshold_rms(machine.vad_threshold());
        match event {
            AudioEvent::RemoteLevels(levels) => {
                for participant in self.live.participants.values_mut() {
                    // A report that leaves a participant out heard nothing from them.
                    let rms = levels
                        .iter()
                        .find(|(identity, _)| *identity == participant.identity)
                        .map_or(0.0, |(_, rms)| *rms);
                    participant.level.advance(rms, threshold);
                }
            }
            AudioEvent::LocalLevel { rms, gate_open, .. } => {
                // Behind a closed gate nothing is sent, whatever the microphone picks up.
                let rms = if *gate_open { *rms } else { 0.0 };
                self.live.local.advance(rms, threshold);
            }
            _ => {}
        }
    }

    /// The join and leave sounds for a `VOICE_STATE_UPDATE` of someone else's connection
    /// (the original's `handleVoiceStateUpdate`): a join when the connection newly enters
    /// this client's channel, a leave when it was there and no longer is. Both play while
    /// deafened too.
    ///
    /// And the stream sounds (#1527, a Flaxative addition), under the same rules: a
    /// connection that stays in the channel and starts streaming plays
    /// [`Chime::UserStreamStart`], one that stops [`Chime::UserStreamStop`]. A streamer who
    /// leaves plays the leave sound alone, one who joins already streaming the join sound
    /// alone.
    fn chime_for(&mut self, state: &VoiceState, me: Snowflake, effects: &mut Effects<'_>) {
        let Some(channel_id) = self.live_channel() else {
            return;
        };
        // The connection moved here with this very event, or just joined: who is already
        // there is not news.
        if self.live.chime_channel != Some(channel_id) {
            return;
        }
        let connection_id = state.connection_id.as_str();
        if connection_id.is_empty()
            || (state.user_id == me && self.connection.connection_id() == Some(connection_id))
        {
            return;
        }
        let was_here = self.live.present.contains(connection_id);
        let stored = self
            .states
            .by_connection(connection_id)
            .filter(|_| state.channel_id == Some(channel_id));
        let is_here = stored.is_some();
        if was_here && is_here {
            let was_streaming = self.live.streaming.contains(connection_id);
            let is_streaming = stored.is_some_and(|stored| stored.self_stream);
            if is_streaming && !was_streaming {
                effects.push(Effect::Audio(AudioCommand::PlayChime(
                    Chime::UserStreamStart,
                )));
            } else if was_streaming && !is_streaming {
                effects.push(Effect::Audio(AudioCommand::PlayChime(
                    Chime::UserStreamStop,
                )));
            }
        } else if is_here && !was_here {
            let live = &mut self.live;
            if live
                .recent_joins
                .iter()
                .any(|(recent, _)| recent == connection_id)
            {
                tracing::debug!("not repeating a join sound within the duplicate window");
                return;
            }
            if live.recent_joins.len() >= RECENT_JOINS_MAX {
                live.recent_joins.pop_front();
            }
            let timer = effects.schedule(JOIN_CHIME_WINDOW);
            live.recent_joins
                .push_back((connection_id.to_owned(), timer));
            // Their entrance sound is already here and plays instead (#781, a divergence:
            // the original plays both).
            if self.entrance.waits_for(state.user_id, channel_id) {
                tracing::debug!("no join sound: the entrance sound plays instead");
                return;
            }
            effects.push(Effect::Audio(AudioCommand::PlayChime(Chime::UserJoin)));
        } else if was_here && !is_here {
            self.live
                .recent_joins
                .retain(|(recent, _)| recent != connection_id);
            effects.push(Effect::Audio(AudioCommand::PlayChime(Chime::UserLeave)));
        }
    }

    /// Whether a connection of `user_id` in `channel_id` made its join sound within the
    /// last [`JOIN_CHIME_WINDOW`].
    pub(crate) fn joined_recently(&self, user_id: Snowflake, channel_id: Snowflake) -> bool {
        self.live.recent_joins.iter().any(|(connection_id, _)| {
            self.states
                .by_connection(connection_id)
                .is_some_and(|state| {
                    state.user_id == user_id && state.channel_id == Some(channel_id)
                })
        })
    }

    /// Notes who is in this client's channel now, for the next `VOICE_STATE_UPDATE`.
    fn follow_channel(&mut self) {
        let channel_id = self.live_channel();
        self.live.chime_channel = channel_id;
        self.live.present.clear();
        self.live.streaming.clear();
        if let Some(channel_id) = channel_id {
            for state in self.states.in_channel(channel_id) {
                self.live.present.insert(state.connection_id.clone());
                if state.self_stream {
                    self.live.streaming.insert(state.connection_id.clone());
                }
            }
        }
    }

    /// Tells the room and the mixer what changed for the participants with a microphone,
    /// and for the screen shares.
    fn sync_live(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        if !self.has_room() {
            return;
        }
        self.sync_screen_shares(machine, effects);
        let deaf = self.effective_deaf(machine);
        let output_percent = machine.output_volume_percent();
        for participant in self.live.participants.values_mut() {
            if !participant.has_microphone() {
                continue;
            }
            let subscribed = !deaf && !self.volumes.is_locally_muted(participant.user_id);
            if participant.told_subscribed != Some(subscribed) {
                effects.push(Effect::Voice(VoiceCommand::SetSubscribed {
                    identity: participant.identity.clone(),
                    source: TrackSource::Microphone,
                    subscribed,
                }));
                participant.told_subscribed = Some(subscribed);
            }
            let gain = participant_gain(self.volumes.volume(participant.user_id), output_percent);
            if participant.told_gain != Some(gain) {
                effects.push(Effect::Audio(AudioCommand::SetGain {
                    source: PlaybackSource::Participant(participant.identity.clone()),
                    gain,
                }));
                participant.told_gain = Some(gain);
            }
        }
    }

    /// Tells the room which screen shares to receive, and the mixer how loud their sound
    /// plays: each only when it changed. This client's own share is not in the room's
    /// participants, so it is never received.
    pub(crate) fn sync_screen_shares(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        let deaf = self.effective_deaf(machine);
        let output_percent = machine.output_volume_percent();
        let watched: Vec<(String, Option<(u8, bool)>)> = self
            .live
            .participants
            .values()
            .map(|participant| {
                let prefs = self.watched_key_of(&participant.connection_id).map(|key| {
                    let prefs = &self.streams.audio_prefs;
                    (prefs.volume(key), prefs.is_muted(key))
                });
                (participant.identity.clone(), prefs)
            })
            .collect();
        for (identity, prefs) in watched {
            let Some(participant) = self.live.participants.get_mut(&identity) else {
                continue;
            };
            let watched = prefs.is_some();
            if let Some(sid) = participant.screen_share().map(|track| track.sid.clone()) {
                let told = Some((sid, watched));
                if participant.told_screen != told {
                    effects.push(Effect::Voice(VoiceCommand::SetSubscribed {
                        identity: identity.clone(),
                        source: TrackSource::ScreenShare,
                        subscribed: watched,
                    }));
                    participant.told_screen = told;
                }
            }
            let Some(sid) = participant
                .screen_share_audio()
                .map(|track| track.sid.clone())
            else {
                participant.told_stream_gain = None;
                continue;
            };
            let subscribed = watched && !deaf;
            let told = Some((sid, subscribed));
            if participant.told_screen_audio != told {
                effects.push(Effect::Voice(VoiceCommand::SetSubscribed {
                    identity: identity.clone(),
                    source: TrackSource::ScreenShareAudio,
                    subscribed,
                }));
                participant.told_screen_audio = told;
            }
            match prefs {
                Some((volume, muted)) => {
                    let gain = stream_gain(volume, muted, output_percent);
                    if participant.told_stream_gain != Some(gain) {
                        effects.push(Effect::Audio(AudioCommand::SetGain {
                            source: PlaybackSource::Stream(identity.clone()),
                            gain,
                        }));
                        participant.told_stream_gain = Some(gain);
                    }
                }
                // Told again when it is watched again.
                None => participant.told_stream_gain = None,
            }
        }
    }

    /// Whether a participant is shown speaking: LiveKit's active speakers or the level
    /// detector say so, and the participant does not show as muted (by themselves, by a
    /// moderator, or for lack of the permission to speak).
    #[must_use]
    pub fn participant_speaking(&self, participant: &LiveParticipant) -> bool {
        if !participant.is_audible() {
            return false;
        }
        match self.states.by_connection(&participant.connection_id) {
            Some(state) => !(state.self_mute || state.mute || state.suppress),
            // No voice state to go by: the microphone track tells.
            None => participant.microphone_enabled(),
        }
    }

    /// Whether every voice state of a user in this client's channel shows them muted; false
    /// without one.
    fn shown_muted(&self, user_id: Snowflake) -> bool {
        let Some(channel_id) = self.live_channel() else {
            return false;
        };
        let mut states = self
            .states
            .in_channel(channel_id)
            .filter(|state| state.user_id == user_id)
            .peekable();
        states.peek().is_some()
            && states.all(|state| state.self_mute || state.mute || state.suppress)
    }

    /// Whether this client itself is shown speaking: the processed microphone signal,
    /// behind the gate, carries speech, and the call gets it (not effectively muted, no
    /// microphone test, #1353).
    #[must_use]
    pub fn self_speaking(&self, machine: &MachineVoice) -> bool {
        self.connection.is_live() && self.live.local.speaking() && !self.mic_withheld(machine)
    }

    /// Whether this client sends the user's voice right now (#1008): connected, the
    /// microphone not effectively muted (self or server mute, deafened, push-to-talk not
    /// held, push-to-mute held, no microphone test, #1353), and either speech behind an open
    /// gate or push-to-talk held. Sitting in a channel silent, muted or deafened is not
    /// transmitting. The presence counts it as activity
    /// ([`PresenceState`](crate::presence::PresenceState)).
    #[must_use]
    pub fn transmitting_voice(&self, machine: &MachineVoice) -> bool {
        self.connection.is_live()
            && !self.mic_withheld(machine)
            && (self.live.local.speaking() || (machine.ptt_active() && machine.transmit.held()))
    }

    /// Whether one connection of a user is shown speaking. `me` is the logged-in user.
    #[must_use]
    pub fn connection_speaking(
        &self,
        machine: &MachineVoice,
        user_id: Snowflake,
        connection_id: &str,
        me: Option<Snowflake>,
    ) -> bool {
        if me == Some(user_id) && self.connection.connection_id() == Some(connection_id) {
            return self.self_speaking(machine);
        }
        self.live
            .of_user(user_id)
            .find(|participant| participant.connection_id == connection_id)
            .is_some_and(|participant| self.participant_speaking(participant))
    }

    /// Whether a user is shown speaking on any of their devices. `me` is the logged-in user.
    #[must_use]
    pub fn user_speaking(
        &self,
        machine: &MachineVoice,
        user_id: Snowflake,
        me: Option<Snowflake>,
    ) -> bool {
        (me == Some(user_id) && self.self_speaking(machine))
            // A soundboard or entrance sound plays for them, unless they show as muted.
            || (self.soundboard.is_sounding(user_id) && !self.shown_muted(user_id))
            || self
                .live
                .of_user(user_id)
                .any(|participant| self.participant_speaking(participant))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_user_and_connection() {
        assert_eq!(
            parse_identity("user_42_amber-kestrel"),
            Some((Snowflake(42), "amber-kestrel"))
        );
        assert_eq!(
            parse_identity("user_18446744073709551615_x"),
            Some((Snowflake(u64::MAX), "x"))
        );
        for malformed in ["user_18446744073709551616_x", "user_42", "user_42_", "42_x"] {
            assert_eq!(parse_identity(malformed), None, "{malformed}");
        }
    }
}

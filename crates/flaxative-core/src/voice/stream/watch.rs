//! Watching other people's screen shares (spec §3.5, §6.3 "Watch", "Subscriptions" and
//! "Remote stream state").
//!
//! - The watch list ([`Streams::watching`]) changes with the user's actions: watching
//!   replaces it, "Add stream" appends, stopping removes. A key is taken only if its
//!   streamer is in the key's channel right now; a key of another channel than this
//!   client's moves the connection there (or joins it), as the original's "Watch" does.
//! - It follows the voice states: a key whose streamer left its channel is dropped, and a
//!   key is rewritten when its streamer's client comes back under a new connection id.
//! - A watched stream that ends stops being watched by itself (#867), as in the original:
//!   at once when its streamer's voice state no longer shares and the room has no
//!   publication of it (the original call view's `pruneInactiveWatchedStreamsForChannel`);
//!   [`REPUBLISH_GRACE`] after its publication went while the voice state still shares,
//!   unless it is published again meanwhile (`deferStopWatchingStreamKey`). The grace runs
//!   only while this client's own room is joined, so that its own reconnect drops nothing.
//!   Leaving voice, or moving to another channel, forgets the keys of the old one.
//! - Each op 4 carries the keys that the gateway accepts right now (the connection's own
//!   channel, a streamer present there), with the current flags: one bad key fails the
//!   whole op 4. The connection machine sends it ([`Voice::announced_keys`]).
//! - The room receives a watched stream's video, and its sound unless deafened
//!   ([`Voice::sync_screen_shares`]); the sound plays at [`stream_gain`].
//! - The local viewer hears `viewer-join` / `viewer-leave` when its own watch list changes,
//!   debounced and cooled down as the original's sound queue does.
//!
//! [`stream_gain`]: crate::voice::stream::stream_gain

use std::collections::BTreeMap;
use std::time::Duration;

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::VoiceState;
use fluxer_proto::stream::StreamKey;

use crate::channels::Channels;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::ids::TimerId;
use crate::machine::MachineVoice;
use crate::voice::Voice;
use crate::voice::confirm::Then;
use crate::voice::connection::{VoiceConnection, VoiceTarget};
use crate::voice::port::{AudioCommand, Chime, VoiceEvent};
use crate::voice::stream::audio_prefs::STREAM_AUDIO_PREFS_PRUNE_INTERVAL;

/// A viewer chime waits this long for further changes (the original's
/// `stream-viewer-presence` debounce).
pub const VIEWER_CHIME_DEBOUNCE: Duration = Duration::from_millis(180);
/// After a viewer chime, the next one waits at least this long.
pub const VIEWER_CHIME_COOLDOWN: Duration = Duration::from_millis(900);
/// A viewer chime that keeps being debounced plays after this long all the same.
pub const VIEWER_CHIME_MAX_WAIT: Duration = Duration::from_millis(1100);
/// A watched stream that has not shown a frame this long after it was subscribed is shown
/// buffering.
pub const BUFFERING_AFTER: Duration = Duration::from_secs(5);
/// A watched stream whose publication went, while its streamer still shares, stays watched
/// this long for it to come back (the original's `PUBLISHER_REPUBLISH_GRACE_MS`).
pub const REPUBLISH_GRACE: Duration = Duration::from_secs(4);

/// How a watched stream plays, for its tile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteStreamState {
    /// Subscribed; no frame yet.
    Waiting,
    /// No frame [`BUFFERING_AFTER`] the subscription ("Stream buffering").
    Buffering,
    /// Frames arrive, at this size.
    Playing { width: u32, height: u32 },
    /// The streamer unpublished the share while it was watched ("Stream ended", with
    /// "Stop watching"). It stops being watched once its voice state no longer shares, or
    /// [`REPUBLISH_GRACE`] later if it is not published again.
    Ended,
    /// The room could not receive it ("Watching failed"); `code` is the session's words.
    Failed { code: String },
}

/// The playback of one watched screen-share publication.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteStream {
    /// The watched stream.
    pub key: StreamKey,
    /// The streamer's LiveKit identity.
    pub identity: String,
    /// LiveKit's id of the video publication.
    pub sid: String,
    pub state: RemoteStreamState,
    /// Fires [`BUFFERING_AFTER`] the subscription.
    pub(crate) buffering: Option<TimerId>,
    /// While [`RemoteStreamState::Ended`] and this client's room is joined: fires
    /// [`REPUBLISH_GRACE`] after, when the stream stops being watched.
    pub(crate) grace: Option<TimerId>,
}

/// What the watching keeps besides the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WatchLink {
    /// The viewer chime waiting to play, and the cooldown of the last one.
    chimes: ViewerChimes,
    /// The connections sharing in this client's channel after the last event, with their
    /// users, to recognise a streamer's new connection.
    streamers: BTreeMap<String, Snowflake>,
    /// The prune timer of the stream audio preferences, while one runs.
    prune_timer: Option<TimerId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ViewerChimes {
    pending: Option<PendingChime>,
    /// Fires when the last chime's cooldown is over.
    cooldown: Option<TimerId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingChime {
    chime: Chime,
    /// The latest debounce; earlier ones are ignored.
    debounce: TimerId,
    max_wait: TimerId,
    /// The debounce (or the longest wait) is over; it plays once the cooldown is.
    ready: bool,
}

impl ViewerChimes {
    fn request(&mut self, chime: Chime, effects: &mut Effects<'_>) {
        let debounce = effects.schedule(VIEWER_CHIME_DEBOUNCE);
        match &mut self.pending {
            // The latest request decides the sound and restarts the debounce; the longest
            // wait still counts from the first.
            Some(pending) => {
                pending.chime = chime;
                pending.debounce = debounce;
                pending.ready = false;
            }
            None => {
                self.pending = Some(PendingChime {
                    chime,
                    debounce,
                    max_wait: effects.schedule(VIEWER_CHIME_MAX_WAIT),
                    ready: false,
                });
            }
        }
    }

    /// Takes a timer in; the chime to play now, if any. `silent`: the user is deafened,
    /// and the chime is dropped.
    fn on_timer(&mut self, id: TimerId, silent: bool, effects: &mut Effects<'_>) -> Option<Chime> {
        if self.cooldown == Some(id) {
            self.cooldown = None;
        } else if let Some(pending) = &mut self.pending
            && (pending.debounce == id || pending.max_wait == id)
        {
            pending.ready = true;
        } else {
            return None;
        }
        if self.cooldown.is_some() || !self.pending.as_ref().is_some_and(|pending| pending.ready) {
            return None;
        }
        let pending = self.pending.take()?;
        if silent {
            return None;
        }
        self.cooldown = Some(effects.schedule(VIEWER_CHIME_COOLDOWN));
        Some(pending.chime)
    }
}

impl Voice {
    /// Runs the watch list for one event, before the connection tells the gateway about
    /// it. Called only while an account is logged in.
    pub(crate) fn reduce_watch(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => self.on_watch_action(machine, action, channels, effects),
            CoreEvent::Gateway(fluxer_proto::GatewayEvent::VoiceStateUpdate(state)) => {
                self.rewrite_for(state);
            }
            CoreEvent::Timer(id) => self.on_watch_timer(machine, *id, effects),
            // About 40 level reports a second; none changes what is watched.
            CoreEvent::Audio(_) => return,
            _ => {}
        }
        self.prune_watching();
        self.note_streamers();
        let prefs = &mut self.streams.audio_prefs;
        if self.streams.watch.prune_timer.is_none() && !prefs.entries.is_empty() {
            self.streams.watch.prune_timer =
                Some(effects.schedule(STREAM_AUDIO_PREFS_PRUNE_INTERVAL));
        }
    }

    fn on_watch_action(
        &mut self,
        machine: &MachineVoice,
        action: &UserAction,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::WatchStream(key) => self.watch(machine, key, false, channels, effects),
            UserAction::AddStream(key) => self.watch(machine, key, true, channels, effects),
            UserAction::StopWatching(key) => {
                let before = self.streams.watching.len();
                self.streams.watching.retain(|watched| watched != key);
                if self.streams.watching.len() != before {
                    self.streams
                        .watch
                        .chimes
                        .request(Chime::ViewerLeave, effects);
                }
            }
            UserAction::StopWatchingAll => {
                if !self.streams.watching.is_empty() {
                    self.streams.watching.clear();
                    self.streams
                        .watch
                        .chimes
                        .request(Chime::ViewerLeave, effects);
                }
            }
            UserAction::SetStreamVolume { key, percent } => {
                self.streams.audio_prefs.set_volume(key, *percent);
            }
            UserAction::SetStreamMuted { key, muted } => {
                self.streams.audio_prefs.set_muted(key, *muted);
            }
            _ => {}
        }
    }

    /// "Watch" (`add: false`) or "Add stream" (`add: true`). Outside the key's channel both
    /// watch it alone and go there.
    fn watch(
        &mut self,
        machine: &MachineVoice,
        key: &StreamKey,
        add: bool,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        let Some(target) = self.watchable(key) else {
            tracing::debug!("not watching a stream that cannot be watched");
            return;
        };
        if self.watch_target() == Some(target) {
            self.watch_now(machine, key, add, effects);
        } else {
            // The original's `connectToVoiceChannel` with the key (#1539): nothing changes
            // while the user is asked about their other device.
            let then = Then::Watch {
                key: key.clone(),
                add,
            };
            self.join_or_ask(machine, target, then, channels, effects);
        }
    }

    /// "Watch" or "Add stream" once the join, if any, goes ahead.
    pub(in crate::voice) fn watch_now(
        &mut self,
        machine: &MachineVoice,
        key: &StreamKey,
        add: bool,
        effects: &mut Effects<'_>,
    ) {
        let Some(target) = self.watchable(key) else {
            tracing::debug!("not watching a stream that cannot be watched");
            return;
        };
        let here = self.watch_target() == Some(target);
        let before = self.streams.watching.clone();
        if add && here {
            if !self.streams.watching.contains(key) {
                self.streams.watching.push(key.clone());
            }
        } else {
            self.streams.watching = vec![key.clone()];
        }
        if !here {
            self.join(machine, target, effects);
        }
        if self.streams.watching != before {
            // Starting, adding and switching are all joins; the original plays the same.
            self.streams
                .watch
                .chimes
                .request(Chime::ViewerJoin, effects);
        }
    }

    /// The channel of a key, if it can be watched now: it names a channel, its streamer is
    /// there (and in its guild), and it is not this client's own share.
    fn watchable(&self, key: &StreamKey) -> Option<VoiceTarget> {
        if !key.is_sendable() || self.connection.connection_id() == Some(key.connection_id.as_str())
        {
            return None;
        }
        let channel_id = key.channel_id?;
        let state = self.states.by_connection(&key.connection_id)?;
        (state.channel_id == Some(channel_id) && state.guild_id == key.guild_id()).then_some(
            VoiceTarget {
                guild_id: key.guild_id(),
                channel_id,
            },
        )
    }

    /// Where the connection is or is heading, unless it failed.
    fn watch_target(&self) -> Option<VoiceTarget> {
        match self.connection {
            VoiceConnection::Idle | VoiceConnection::Failed { .. } => None,
            _ => self.connection.target(),
        }
    }

    /// Whether the gateway accepts `key` from a connection in `target`: the key is of that
    /// channel and its streamer is there.
    fn key_valid_in(&self, key: &StreamKey, target: VoiceTarget) -> bool {
        key.is_sendable()
            && key.channel_id == Some(target.channel_id)
            && key.guild_id() == target.guild_id
            && self
                .states
                .by_connection(&key.connection_id)
                .is_some_and(|state| state.channel_id == Some(target.channel_id))
    }

    /// The `viewer_stream_keys` of an op 4 for a connection in `target`: the watched keys
    /// the gateway accepts there, in the order they were added.
    pub(crate) fn announced_keys(&self, target: VoiceTarget) -> Vec<String> {
        self.streams
            .watching
            .iter()
            .filter(|key| self.key_valid_in(key, target))
            .map(ToString::to_string)
            .collect()
    }

    /// Drops the keys that cannot be watched any more: the connection left voice or moved
    /// away from their channel, their streamer left it, or their stream ended
    /// ([`Self::stream_over`]). No chime: the user did nothing.
    fn prune_watching(&mut self) {
        let Some(target) = self.watch_target() else {
            self.streams.watching.clear();
            return;
        };
        let keep: Vec<bool> = self
            .streams
            .watching
            .iter()
            .map(|key| self.key_valid_in(key, target) && !self.stream_over(key))
            .collect();
        let mut keep = keep.into_iter();
        self.streams
            .watching
            .retain(|_| keep.next().unwrap_or(false));
    }

    /// Whether the stream of `key` is over: its streamer's voice state no longer shares, and
    /// the room has no publication of it either (the original's
    /// `pruneInactiveWatchedStreamsForChannel`).
    fn stream_over(&self, key: &StreamKey) -> bool {
        let shares = self
            .states
            .by_connection(&key.connection_id)
            .is_some_and(|state| state.self_stream);
        let published = self.live.participants().any(|participant| {
            participant.connection_id == key.connection_id && participant.screen_share().is_some()
        });
        !shares && !published
    }

    /// A streamer's client came back under a new connection id while sharing (the
    /// original's `migrateWatchedRemoteStreamConnection`): the key of its old connection
    /// becomes the new one's. Only a connection that newly shares counts, so that a user
    /// sharing from two devices does not move the viewer between them.
    fn rewrite_for(&mut self, state: &VoiceState) {
        let Some(channel_id) = state.channel_id else {
            return;
        };
        let next = state.connection_id.as_str();
        if !state.self_stream || next.is_empty() || self.streams.watch.streamers.contains_key(next)
        {
            return;
        }
        let streamers = &self.streams.watch.streamers;
        let mut changed = false;
        for key in &mut self.streams.watching {
            if key.channel_id == Some(channel_id)
                && key.guild_id() == state.guild_id
                && key.connection_id != next
                && streamers.get(&key.connection_id) == Some(&state.user_id)
            {
                key.connection_id = next.to_owned();
                changed = true;
            }
        }
        if changed {
            tracing::debug!("following a watched stream to its streamer's new connection");
            let mut seen = Vec::new();
            self.streams.watching.retain(|key| {
                let new = !seen.contains(key);
                seen.push(key.clone());
                new
            });
        }
    }

    /// Notes who shares in this client's channel, for [`Self::rewrite_for`].
    fn note_streamers(&mut self) {
        let target = self.watch_target();
        let streamers = &mut self.streams.watch.streamers;
        streamers.clear();
        let Some(target) = target else {
            return;
        };
        streamers.extend(
            self.states
                .in_channel(target.channel_id)
                .filter(|state| state.self_stream)
                .map(|state| (state.connection_id.clone(), state.user_id)),
        );
    }

    fn on_watch_timer(&mut self, machine: &MachineVoice, id: TimerId, effects: &mut Effects<'_>) {
        // A stream that ended was not published again in time: it is no longer watched.
        if let Some(ended) = self
            .streams
            .remote
            .values()
            .find(|stream| stream.grace == Some(id) && stream.state == RemoteStreamState::Ended)
        {
            let key = ended.key.clone();
            tracing::debug!("a watched stream ended: no longer watching it");
            self.streams.watching.retain(|watched| *watched != key);
            return;
        }
        if self.streams.watch.prune_timer == Some(id) {
            self.streams.watch.prune_timer = None;
            let prefs = &mut self.streams.audio_prefs;
            prefs.tick();
            // A watched stream's preference is in use.
            for key in &self.streams.watching {
                prefs.touch(key);
            }
            prefs.prune();
            return;
        }
        let silent = machine.local.self_deaf;
        if let Some(chime) = self.streams.watch.chimes.on_timer(id, silent, effects) {
            effects.push(Effect::Audio(AudioCommand::PlayChime(chime)));
        }
    }

    /// Takes the room's reports about watched streams in, then brings the playback states in
    /// line with what is watched and published. Called after the live room took the event.
    pub(crate) fn reduce_remote_streams(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        effects: &mut Effects<'_>,
    ) {
        let remote = &mut self.streams.remote;
        match event {
            CoreEvent::Voice(VoiceEvent::VideoFrameInfo {
                sid, width, height, ..
            }) => {
                if let Some(stream) = remote.get_mut(sid)
                    && stream.state != RemoteStreamState::Ended
                {
                    stream.state = RemoteStreamState::Playing {
                        width: *width,
                        height: *height,
                    };
                    stream.buffering = None;
                }
            }
            CoreEvent::Voice(VoiceEvent::SubscriptionFailed { sid, error, .. }) => {
                if let Some(stream) = remote.get_mut(sid) {
                    stream.state = RemoteStreamState::Failed {
                        code: error.clone(),
                    };
                    stream.buffering = None;
                }
            }
            CoreEvent::Timer(id) => {
                if let Some(stream) = remote
                    .values_mut()
                    .find(|stream| stream.buffering == Some(*id))
                {
                    stream.buffering = None;
                    if stream.state == RemoteStreamState::Waiting {
                        stream.state = RemoteStreamState::Buffering;
                    }
                }
            }
            _ => {}
        }
        self.sync_remote_streams(effects);
        // A publication that went with its voice state already not sharing ends the watch
        // now; the gateway hears of it in this same event.
        let before = self.streams.watching.len();
        self.prune_watching();
        if self.streams.watching.len() != before {
            self.streams
                .remote
                .retain(|_, stream| self.streams.watching.contains(&stream.key));
            self.sync_announced(machine, effects);
        }
    }

    /// One playback state per watched stream the room publishes, created when its video is
    /// subscribed; a publication that went while watched is `Ended`.
    fn sync_remote_streams(&mut self, effects: &mut Effects<'_>) {
        let has_room = self.has_room();
        let watching = &self.streams.watching;
        let remote = &mut self.streams.remote;
        remote.retain(|_, stream| watching.contains(&stream.key));
        let mut published = Vec::new();
        if has_room {
            for participant in self.live.participants() {
                let Some(track) = participant.screen_share() else {
                    continue;
                };
                let Some(key) = watching
                    .iter()
                    .find(|key| key.connection_id == participant.connection_id)
                else {
                    continue;
                };
                published.push(track.sid.clone());
                if let Some(stream) = remote.get_mut(&track.sid) {
                    // The same publication is back (the room was replaced meanwhile).
                    if stream.state == RemoteStreamState::Ended {
                        stream.state = RemoteStreamState::Waiting;
                        stream.buffering = Some(effects.schedule(BUFFERING_AFTER));
                        stream.grace = None;
                    }
                    continue;
                }
                // A new publication of the stream replaces what was shown of the old one.
                remote.retain(|_, stream| stream.key != *key);
                remote.insert(
                    track.sid.clone(),
                    RemoteStream {
                        key: key.clone(),
                        identity: participant.identity.clone(),
                        sid: track.sid.clone(),
                        state: RemoteStreamState::Waiting,
                        buffering: Some(effects.schedule(BUFFERING_AFTER)),
                        grace: None,
                    },
                );
            }
        }
        // The grace counts only while this client's room is joined: a room of its own
        // that is replaced or reconnecting announces the publications again.
        let joined = matches!(self.connection, VoiceConnection::Connected { .. });
        for (sid, stream) in remote.iter_mut() {
            if !published.contains(sid) && stream.state != RemoteStreamState::Ended {
                stream.state = RemoteStreamState::Ended;
                stream.buffering = None;
            }
            if stream.state != RemoteStreamState::Ended || !joined {
                stream.grace = None;
            } else if stream.grace.is_none() {
                stream.grace = Some(effects.schedule(REPUBLISH_GRACE));
            }
        }
    }

    /// The watched key of a participant's screen share in this client's channel, if it is
    /// watched.
    pub(crate) fn watched_key_of(&self, connection_id: &str) -> Option<&StreamKey> {
        let channel_id = self.live_channel()?;
        self.streams
            .watching
            .iter()
            .find(|key| key.connection_id == connection_id && key.channel_id == Some(channel_id))
    }
}

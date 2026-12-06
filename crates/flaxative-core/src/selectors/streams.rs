//! Screen shares as the UI shows them (spec §6.2): the streams of a voice channel, who
//! watches each one, and who is live. Who shares and who watches what comes from the voice
//! states (`self_stream`, `viewer_stream_keys`); what the room publishes from the live room.

use std::collections::BTreeSet;

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::VoiceState;
use fluxer_proto::stream::StreamKey;

use crate::app::App;
use crate::selectors::members::display_name;
use crate::selectors::voice::{collate, voice_channel_participants};

/// One screen share in a voice channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamRow {
    pub key: StreamKey,
    /// Who shares.
    pub user_id: Snowflake,
    /// The sharing connection.
    pub connection_id: String,
    /// As [`display_name`] gives it for the channel's guild.
    pub display_name: String,
    /// This client's own share.
    pub own: bool,
    /// This connection watches the stream.
    pub watching: bool,
    /// The users watching it, each once, in [`spectators`]' order; the sharer and this
    /// client are not among them.
    pub viewers: Vec<Snowflake>,
    /// The room carries the share's sound (a `screen_share_audio` publication).
    pub has_audio: bool,
    /// The LiveKit id of the share's video publication, once the room has announced it.
    pub video_sid: Option<String>,
}

/// One connection watching a stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spectator {
    pub user_id: Snowflake,
    pub connection_id: String,
    /// As [`display_name`] gives it for the viewer's guild.
    pub display_name: String,
    pub is_mobile: bool,
}

/// The screen shares of a voice channel or call, in the sidebar's order of their sharers.
/// Empty for a channel nobody shares in.
#[must_use]
pub fn streams_in_channel(app: &App, channel_id: Snowflake) -> Vec<StreamRow> {
    let me = app.session.user().map(|user| user.id);
    let own_connection = app.voice.connection.connection_id();
    voice_channel_participants(app, channel_id)
        .into_iter()
        .filter_map(|row| {
            let state = app.voice.states.by_connection(&row.connection_id)?;
            let key = key_of(state)?;
            let publication = app
                .voice
                .live
                .of_user(row.user_id)
                .find(|participant| participant.connection_id == row.connection_id);
            let viewers = viewers(&spectators(app, &key));
            Some(StreamRow {
                own: me == Some(row.user_id) && own_connection == Some(row.connection_id.as_str()),
                watching: app.voice.streams.is_watching(&key),
                viewers,
                has_audio: publication
                    .is_some_and(|participant| participant.screen_share_audio().is_some()),
                video_sid: publication
                    .and_then(|participant| participant.screen_share())
                    .map(|track| track.sid.clone()),
                key,
                user_id: row.user_id,
                connection_id: row.connection_id,
                display_name: row.display_name,
            })
        })
        .collect()
}

/// The connections watching a stream (the original's `useStreamSpectators`): every voice
/// state that lists the key in its `viewer_stream_keys`, except this client's own
/// connection and the sharer's own devices. A state without the list (the server did not
/// say) watches nothing here. Ordered by display name, then user, then connection.
#[must_use]
pub fn spectators(app: &App, key: &StreamKey) -> Vec<Spectator> {
    let own_connection = app.voice.connection.connection_id();
    let streamer = app
        .voice
        .states
        .by_connection(&key.connection_id)
        .map(|state| state.user_id);
    let mut seen = BTreeSet::new();
    let mut spectators: Vec<Spectator> = app
        .voice
        .states
        .iter()
        .filter(|state| lists_key(state, key))
        .filter(|state| own_connection != Some(state.connection_id.as_str()))
        .filter(|state| streamer != Some(state.user_id))
        .filter(|state| seen.insert(state.connection_id.clone()))
        .map(|state| Spectator {
            user_id: state.user_id,
            connection_id: state.connection_id.clone(),
            display_name: display_name(app, state.user_id, state.guild_id),
            is_mobile: state.is_mobile,
        })
        .collect();
    spectators.sort_by(|a, b| {
        collate(&a.display_name, &b.display_name)
            .then_with(|| a.user_id.cmp(&b.user_id))
            .then_with(|| a.connection_id.cmp(&b.connection_id))
    });
    spectators
}

/// Whether a user shares a screen on any device, for the LIVE badges.
#[must_use]
pub fn is_streaming(app: &App, user_id: Snowflake) -> bool {
    app.voice
        .states
        .of_user(user_id)
        .any(|state| key_of(state).is_some())
}

/// The key of a connection's share, if that connection is the user's and shares.
#[must_use]
pub fn stream_of(app: &App, user_id: Snowflake, connection_id: &str) -> Option<StreamKey> {
    app.voice
        .states
        .by_connection(connection_id)
        .filter(|state| state.user_id == user_id)
        .and_then(key_of)
}

/// The key of the share of a voice state; `None` when it does not share.
fn key_of(state: &VoiceState) -> Option<StreamKey> {
    let channel_id = state.channel_id?;
    state.self_stream.then(|| {
        StreamKey::new(
            state.guild_id,
            Some(channel_id),
            state.connection_id.clone(),
        )
    })
}

/// Whether a voice state watches `key`. Keys that do not parse watch nothing.
fn lists_key(state: &VoiceState, key: &StreamKey) -> bool {
    state.viewer_stream_keys.as_ref().is_some_and(|keys| {
        keys.iter()
            .any(|raw| raw.parse::<StreamKey>().is_ok_and(|parsed| parsed == *key))
    })
}

/// The users among the spectators, each once, in their order.
fn viewers(spectators: &[Spectator]) -> Vec<Snowflake> {
    let mut seen = BTreeSet::new();
    spectators
        .iter()
        .map(|spectator| spectator.user_id)
        .filter(|user_id| seen.insert(*user_id))
        .collect()
}

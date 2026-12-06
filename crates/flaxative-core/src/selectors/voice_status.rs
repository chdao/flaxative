//! What the local status API tells companion apps about the user's voice connection (Voice
//! spec §5.2 "Status payload", facts §9).
//!
//! A port of `buildVoiceStatus` in the fork's
//! `fluxer_app/src/features/platform/utils/DesktopVoiceStatusBridge.ts` and of
//! `resolveVoiceParticipantDisplayState` (`VoiceParticipantDisplayState.ts`), which it calls
//! for every connection. The runtime publishes the result after every `App::apply`.

use std::collections::HashMap;
use std::fmt;
use std::net::SocketAddr;

use fluxer_proto::status::{
    VoiceStatusChannel, VoiceStatusConnectionState, VoiceStatusParticipant, VoiceStatusPayload,
};
use fluxer_proto::{Snowflake, UserPartial};
use url::Url;

use crate::app::App;
use crate::client::ClientView;
use crate::media_urls::{AvatarSource, default_avatar_index, member_avatar, user_avatar};
use crate::selectors::members::{display_name, status_of};
use crate::selectors::profile::AVATAR_UNSET;
use crate::voice::stream::GoLive;
use crate::voice::{Voice, VoiceConnection, VoiceTarget};

/// The edge of the avatars in the payload, in pixels (the original asks for 160).
const AVATAR_SIZE: u16 = 160;

/// The voice status snapshot for companion apps. `None` only before login: the fork
/// publishes `null` while it has no state to report.
///
/// - `connectionState`: waiting for the server and joining the room are `connecting`; a
///   failed connection is `disconnected`; a move between channels of a guild stays
///   `connected` in the channel it comes from until the server answers.
/// - `channel` is `None` while disconnected. Its participants are one per user: mute and
///   deafen come from this client's own connection for the local user (the switches, before
///   the server echoes them) and from the first connection otherwise; speaking, camera and
///   streaming are true if any device of the user does it. A user who may not speak shows as
///   muted.
/// - `speaking` is what the sidebar rings for each connection
///   ([`Voice::connection_speaking`](crate::voice::Voice::connection_speaking)):
///   LiveKit's active speakers or the level of the connection's audio, for this client's own
///   connection its processed microphone, and never while the connection shows as muted.
///   Like the original, a soundboard sound playing for a user does not make them speak here.
/// - `avatarUrl` is the member's avatar for the guild when they set one, else the user's
///   avatar (`getGuildMemberDisplayAvatarURL` / `getUserAvatarURL`).
/// - Order: the local user, then by display name without case, then by user id as text.
///
/// - `selfStream` is this client's own share, once the room published it, and shows on the
///   local connection's participant at once, before the server echoes it
///   (`LocalVoiceState.getSelfStream`, `resolveVoiceParticipantDisplayState`). `selfVideo`
///   is this client's own camera from the moment it is turned on (starting or live, Camera
///   spec §12), and shows as the local connection's `cameraOn` at once too; the other
///   participants' cameras come from the voice states.
///
/// - `game` (the native client's own member, #1146) is the display name of the game the
///   user plays, [`status_api_game`](crate::games::rules::status_api_game): `None` while
///   detection is off, the game is hidden, the user is invisible or streaming privacy is
///   on.
///
/// `avatarUrl` is `None` for users who show the default avatar: [`voice_status_with`] gives
/// them the status API's own URL of the bundled image. `displayName` knows no friend
/// nicknames.
#[must_use]
pub fn voice_status(app: &App) -> Option<VoiceStatusPayload> {
    voice_status_with(app, None)
}

/// [`voice_status`] of the client (multi-instance spec §8): of the account the call follows
/// ([`ClientView::call_app`]), the call's owner and not the front account.
#[must_use]
pub fn client_voice_status(view: &ClientView<'_>) -> Option<VoiceStatusPayload> {
    voice_status(view.call_app()?.1)
}

/// [`voice_status_with`] of the account the call follows ([`client_voice_status`]).
#[must_use]
pub fn client_voice_status_with(
    view: &ClientView<'_>,
    default_avatars: Option<&DefaultAvatarBase>,
) -> Option<VoiceStatusPayload> {
    voice_status_with(view.call_app()?.1, default_avatars)
}

/// Where the status API serves the bundled default avatars
/// (`GET /avatars/default/<index>.png?token=…`, Desktop shell spec §11): its address and
/// its token. `Debug` does not print the token.
#[derive(Clone, PartialEq, Eq)]
pub struct DefaultAvatarBase {
    addr: SocketAddr,
    token: String,
}

impl DefaultAvatarBase {
    /// The base of the status API listening on `addr` with `token`.
    #[must_use]
    pub fn new(addr: SocketAddr, token: String) -> Self {
        Self { addr, token }
    }

    /// The URL of default avatar `index`.
    #[must_use]
    pub fn url(&self, index: u8) -> String {
        let path = format!("http://{}/avatars/default/{index}.png", self.addr);
        match Url::parse_with_params(&path, [("token", self.token.as_str())]) {
            Ok(url) => url.into(),
            // A socket address and a number always make a URL.
            Err(_) => path,
        }
    }
}

impl fmt::Debug for DefaultAvatarBase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DefaultAvatarBase")
            .field("addr", &self.addr)
            .field("token", &"[redacted]")
            .finish()
    }
}

/// [`voice_status`], with default avatars as URLs under `default_avatars` (the status API's
/// address and token, which the runtime knows; `None` while it does not listen).
#[must_use]
pub fn voice_status_with(
    app: &App,
    default_avatars: Option<&DefaultAvatarBase>,
) -> Option<VoiceStatusPayload> {
    let me = app.session.user()?;
    let (connection_state, target) = connection_state(&app.voice.connection);
    let self_stream = local_stream(&app.voice);
    let self_video = app.voice.camera.is_on();
    let channel = target.map(|target| {
        channel(
            app,
            me.id,
            target,
            Local {
                stream: self_stream,
                video: self_video,
            },
            default_avatars,
        )
    });
    Some(VoiceStatusPayload {
        connection_state,
        connected: connection_state == VoiceStatusConnectionState::Connected,
        self_user_id: Some(me.id.0.to_string()),
        presence_status: Some(status_of(app, me.id).as_str().to_owned()),
        self_mute: app.machine.voice.local.self_mute,
        self_deaf: app.machine.voice.local.self_deaf,
        self_video,
        self_stream,
        channel,
        game: crate::games::rules::status_api_game(app),
    })
}

/// `LocalVoiceState.getSelfStream`: this client's share is published (what op 4 says as
/// `self_stream`).
fn local_stream(voice: &Voice) -> bool {
    voice.running_share().is_some_and(GoLive::is_published)
}

/// `resolveConnectionState`, and the channel the status names.
fn connection_state(
    connection: &VoiceConnection,
) -> (VoiceStatusConnectionState, Option<VoiceTarget>) {
    match connection {
        VoiceConnection::Idle | VoiceConnection::Failed { .. } => {
            (VoiceStatusConnectionState::Disconnected, None)
        }
        VoiceConnection::AwaitingServer {
            guild_id,
            channel_id,
            moving,
            ..
        } => match moving {
            // Still in the room the move started from.
            Some(from) => (
                VoiceStatusConnectionState::Connected,
                Some(VoiceTarget {
                    guild_id: *guild_id,
                    channel_id: from.channel_id,
                }),
            ),
            None => (
                VoiceStatusConnectionState::Connecting,
                Some(VoiceTarget {
                    guild_id: *guild_id,
                    channel_id: *channel_id,
                }),
            ),
        },
        VoiceConnection::Connecting { target, .. } => {
            (VoiceStatusConnectionState::Connecting, Some(*target))
        }
        VoiceConnection::Connected { target, .. } => {
            (VoiceStatusConnectionState::Connected, Some(*target))
        }
        VoiceConnection::Reconnecting { target, .. } => {
            (VoiceStatusConnectionState::Reconnecting, Some(*target))
        }
    }
}

/// What this client's own connection does before the server echoes it.
#[derive(Clone, Copy)]
struct Local {
    stream: bool,
    video: bool,
}

fn channel(
    app: &App,
    me: Snowflake,
    target: VoiceTarget,
    own: Local,
    default_avatars: Option<&DefaultAvatarBase>,
) -> VoiceStatusChannel {
    let local_connection = app.voice.connection.connection_id();
    let local = app.machine.voice.local;

    let mut participants: Vec<VoiceStatusParticipant> = Vec::new();
    let mut index: HashMap<Snowflake, usize> = HashMap::new();
    for state in app.voice.states.in_channel(target.channel_id) {
        let is_self = state.user_id == me;
        let is_local = is_self && local_connection == Some(state.connection_id.as_str());
        let speaking = app.voice.connection_speaking(
            &app.machine.voice,
            state.user_id,
            &state.connection_id,
            Some(me),
        );
        let camera_on = state.self_video || (is_local && own.video);
        let streaming = state.self_stream || (is_local && own.stream);

        let known = index.get(&state.user_id).copied();
        // Activity is OR-ed across a user's devices; mute and deafen come from this
        // client's own connection when it is one of them.
        if let Some(existing) = known.and_then(|at| participants.get_mut(at))
            && !is_local
        {
            existing.speaking |= speaking;
            existing.camera_on |= camera_on;
            existing.streaming |= streaming;
            continue;
        }
        let earlier = known.and_then(|at| participants.get(at));
        let user = user_of(app, state.user_id, target.guild_id);
        let participant = VoiceStatusParticipant {
            user_id: state.user_id.0.to_string(),
            username: user.map(|user| user.username.clone()).unwrap_or_default(),
            display_name: match user {
                Some(_) => display_name(app, state.user_id, target.guild_id),
                None => state.user_id.0.to_string(),
            },
            avatar_url: user.and_then(|user| avatar(app, user, target.guild_id, default_avatars)),
            is_self,
            speaking: speaking || earlier.is_some_and(|earlier| earlier.speaking),
            self_mute: if is_local {
                local.self_mute
            } else {
                state.self_mute
            } || state.suppress,
            self_deaf: if is_local {
                local.self_deaf
            } else {
                state.self_deaf
            },
            server_mute: state.mute,
            server_deaf: state.deaf,
            camera_on: camera_on || earlier.is_some_and(|earlier| earlier.camera_on),
            streaming: streaming || earlier.is_some_and(|earlier| earlier.streaming),
        };
        match known.and_then(|at| participants.get_mut(at)) {
            Some(slot) => *slot = participant,
            None => {
                index.insert(state.user_id, participants.len());
                participants.push(participant);
            }
        }
    }
    // `compareParticipants`. The original compares names with the locale's collation; this
    // compares them without case.
    participants.sort_by(|a, b| {
        b.is_self
            .cmp(&a.is_self)
            .then_with(|| {
                a.display_name
                    .to_lowercase()
                    .cmp(&b.display_name.to_lowercase())
            })
            .then_with(|| a.user_id.cmp(&b.user_id))
    });

    VoiceStatusChannel {
        guild_id: target.guild_id.map(|guild| guild.0.to_string()),
        guild_name: target
            .guild_id
            .and_then(|guild| app.guilds.by_id.get(&guild))
            .map(|record| record.guild.name.clone()),
        channel_id: target.channel_id.0.to_string(),
        channel_name: app
            .channels
            .by_id
            .get(&target.channel_id)
            .and_then(|channel| channel.name.clone()),
        participants,
    }
}

/// The user as the store or the guild's member list knows them.
fn user_of(app: &App, user_id: Snowflake, guild_id: Option<Snowflake>) -> Option<&UserPartial> {
    app.users.get(user_id).or_else(|| {
        guild_id
            .and_then(|guild| app.guilds.by_id.get(&guild))
            .and_then(|record| record.members.get(&user_id))
            .and_then(|member| member.user.full())
    })
}

/// `resolveAvatarUrl`: the member's display avatar in the guild (their avatar for the
/// guild, else their own; the default one when unset for the guild), else the user's own,
/// as a static image. The default avatar is a URL under `default_avatars`, `None` without
/// them; `None` also when the instance's media endpoint is unknown.
fn avatar(
    app: &App,
    user: &UserPartial,
    guild_id: Option<Snowflake>,
    default_avatars: Option<&DefaultAvatarBase>,
) -> Option<String> {
    let member = guild_id.and_then(|guild_id| {
        app.guilds
            .by_id
            .get(&guild_id)
            .and_then(|record| record.members.get(&user.id))
            .map(|member| (guild_id, member))
    });
    let unset = |index: u8| default_avatars.map(|base| base.url(index));
    if member.is_some_and(|(_, member)| member.profile_flags.unwrap_or(0) & AVATAR_UNSET != 0) {
        // `getUserAvatarURL({id, avatar: null})`.
        return unset(default_avatar_index(user.id));
    }
    let endpoints = app.session.endpoints.as_ref()?;
    let avatar = match member {
        Some((guild_id, member)) => member_avatar(
            endpoints,
            guild_id,
            user,
            member.avatar.as_deref(),
            AVATAR_SIZE,
        ),
        None => user_avatar(endpoints, user, AVATAR_SIZE),
    };
    match avatar.still() {
        AvatarSource::Url(url) => Some(url.to_string()),
        AvatarSource::Default(index) => unset(index),
    }
}

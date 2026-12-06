//! The remote cameras (Camera spec §8.2, §9, §10.2, §10.3): which of them the room
//! receives, "Disable video locally", the pinned participant, and the selectors the call
//! view reads (the tile states, the non-video filter, the default focus).
//!
//! **What is shown decides what is received** (spec §9, row 34). The call view sends
//! [`CameraAction::SetShown`] with the connections whose camera tiles it draws. A camera is
//! received while its connection is in that set, and for [`CAMERA_UNSUBSCRIBE_GRACE`] after
//! it left it, so a tile scrolled out and back in does not flap; never while it is disabled
//! locally (row 36), which stops it at once. The disabled connections and the pin are
//! dropped when the call ends; the set is the call view's, which reports only changes, so it
//! is kept, also from before the room exists (the view draws the channel's tiles while the
//! join waits for the server, #1160). As for the screen shares, the room is told only what
//! changed, and once that a camera nobody shows is not wanted.
//!
//! **Tile states** ([`tile_camera`]): a subscribed camera is [`TileCamera::Loading`] until
//! its first frame (`VoiceEvent::VideoFrameInfo`), [`TileCamera::Unavailable`] when no frame
//! came [`CAMERA_FRAME_TIMEOUT`] after subscribing (a codec this build cannot decode, §8.2)
//! or the room could not receive it.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;

use crate::App;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::ids::TimerId;
use crate::machine::MachineVoice;
use crate::selectors::voice_channel_participants;
use crate::voice::Voice;
use crate::voice::camera::{CameraAction, ConnectionRef};
use crate::voice::port::{AudioEvent, TrackSource, VoiceCommand, VoiceEvent};
use crate::voice::settings::CallLayout;

/// A camera stays received this long after its tile stopped being shown (the original's
/// 2000 ms in `voice_participant_tile/hooks.ts`).
pub const CAMERA_UNSUBSCRIBE_GRACE: Duration = Duration::from_millis(2000);

/// A subscribed camera that delivered no frame this long after subscribing is shown as
/// [`TileCamera::Unavailable`] (spec §8.2).
pub const CAMERA_FRAME_TIMEOUT: Duration = Duration::from_secs(5);

/// How many connections the "most recent speaker" order remembers.
const RECENT_SPEAKERS_MAX: usize = 64;

/// The remote cameras' state (spec §9). Empty outside a call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteCameras {
    /// The call this state belongs to: its channel and this client's connection id.
    call: Option<(Snowflake, String)>,
    /// The connections whose camera tiles the call view draws, never this client's own.
    shown: BTreeSet<String>,
    /// Connections that left [`Self::shown`] and stay received until their timer fires.
    leaving: BTreeMap<String, TimerId>,
    /// "Disable video locally", per connection.
    disabled: BTreeSet<String>,
    /// What the room was last told about each participant's camera, by identity: the
    /// publication and whether it is received.
    told: BTreeMap<String, (String, bool)>,
    /// How each received camera publication plays, by sid.
    frames: BTreeMap<String, FrameState>,
    /// The participant pinned with "Focus this person" / "Focus this device".
    pinned: Option<ConnectionRef>,
    /// The connections shown speaking at the last look.
    speaking: BTreeSet<String>,
    /// Connections by the last time they started speaking, most recent first.
    recent_speakers: Vec<String>,
}

/// How a received camera publication plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameState {
    /// Subscribed, no frame yet; the timer ends the wait.
    Waiting(TimerId),
    /// Frames arrive.
    Playing,
    /// No frame in time, or the room could not receive it.
    Unavailable,
}

impl RemoteCameras {
    /// The connections whose camera tiles the call view draws now.
    pub fn shown(&self) -> impl Iterator<Item = &str> {
        self.shown.iter().map(String::as_str)
    }

    /// Whether "Disable video locally" is on for a connection.
    #[must_use]
    pub fn is_disabled_locally(&self, connection_id: &str) -> bool {
        self.disabled.contains(connection_id)
    }

    /// The pinned participant.
    #[must_use]
    pub fn pinned(&self) -> Option<&ConnectionRef> {
        self.pinned.as_ref()
    }

    /// Whether the room was told to receive the camera of the participant `identity`.
    #[must_use]
    pub fn is_received(&self, identity: &str) -> bool {
        self.told
            .get(identity)
            .is_some_and(|(_, received)| *received)
    }

    fn wanted(&self, connection_id: &str) -> bool {
        (self.shown.contains(connection_id) || self.leaving.contains_key(connection_id))
            && !self.disabled.contains(connection_id)
    }

    fn recency(&self, connection_id: &str) -> usize {
        self.recent_speakers
            .iter()
            .position(|recent| recent == connection_id)
            .unwrap_or(usize::MAX)
    }
}

impl Voice {
    /// Runs the remote cameras for one event, after the live room took it in.
    pub(crate) fn reduce_remote_cameras(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        effects: &mut Effects<'_>,
    ) {
        self.follow_call();
        if matches!(event, CoreEvent::Audio(_)) {
            // About 40 of these a second: they change who speaks, nothing the room is told.
            if let CoreEvent::Audio(AudioEvent::RemoteLevels(_) | AudioEvent::LocalLevel { .. }) =
                event
            {
                self.note_speakers(machine);
            }
            return;
        }
        if self.camera.remote.call.is_none() {
            // The call view draws a channel's tiles while the join still waits for the
            // server, and reports them then, once (#1160): kept for the room to come.
            if let CoreEvent::User(UserAction::Camera(CameraAction::SetShown(connections))) = event
            {
                self.camera.remote.shown = connections.iter().cloned().collect();
            }
            return;
        }
        match event {
            CoreEvent::User(UserAction::Camera(action)) => self.on_remote_action(action, effects),
            CoreEvent::Timer(id) => self.on_remote_timer(*id),
            CoreEvent::Voice(event) => self.on_remote_room(event),
            _ => {}
        }
        self.note_speakers(machine);
        self.sync_cameras(effects);
    }

    /// Forgets everything when the call ends or another begins.
    fn follow_call(&mut self) {
        let call = self.has_room().then(|| {
            let channel = self.connection.target().map(|target| target.channel_id);
            channel.zip(self.connection.connection_id().map(str::to_owned))
        });
        let call = call.flatten();
        if self.camera.remote.call != call {
            // What the call view draws is its own to report, and it reports only changes:
            // the set outlives the call, or a camera already on when this client joins
            // would never be received (#1160). Everything else belongs to the call.
            let own = call
                .as_ref()
                .map(|(_, connection_id)| connection_id.as_str());
            let shown = std::mem::take(&mut self.camera.remote.shown)
                .into_iter()
                .filter(|connection| Some(connection.as_str()) != own)
                .collect();
            self.camera.remote = RemoteCameras {
                call,
                shown,
                ..RemoteCameras::default()
            };
        }
    }

    fn on_remote_action(&mut self, action: &CameraAction, effects: &mut Effects<'_>) {
        let own = self.connection.connection_id().map(str::to_owned);
        let remote = &mut self.camera.remote;
        match action {
            CameraAction::SetShown(connections) => {
                let shown: BTreeSet<String> = connections
                    .iter()
                    .filter(|connection| Some(connection.as_str()) != own.as_deref())
                    .cloned()
                    .collect();
                for gone in remote.shown.difference(&shown) {
                    if !remote.disabled.contains(gone) {
                        let timer = effects.schedule(CAMERA_UNSUBSCRIBE_GRACE);
                        remote.leaving.insert(gone.clone(), timer);
                    }
                }
                for back in &shown {
                    remote.leaving.remove(back);
                }
                remote.shown = shown;
            }
            CameraAction::SetDisabledLocally {
                connection_id,
                disabled,
            } => {
                if *disabled {
                    remote.disabled.insert(connection_id.clone());
                    remote.leaving.remove(connection_id);
                } else {
                    remote.disabled.remove(connection_id);
                }
            }
            CameraAction::Focus(connection) => remote.pinned = Some(connection.clone()),
            CameraAction::Unfocus => remote.pinned = None,
            _ => {}
        }
    }

    fn on_remote_timer(&mut self, id: TimerId) {
        let remote = &mut self.camera.remote;
        remote.leaving.retain(|_, timer| *timer != id);
        for state in remote.frames.values_mut() {
            if *state == FrameState::Waiting(id) {
                *state = FrameState::Unavailable;
            }
        }
    }

    fn on_remote_room(&mut self, event: &VoiceEvent) {
        let remote = &mut self.camera.remote;
        match event {
            VoiceEvent::VideoFrameInfo { sid, .. } => {
                if let Some(state) = remote.frames.get_mut(sid) {
                    *state = FrameState::Playing;
                }
            }
            VoiceEvent::SubscriptionFailed { sid, .. } => {
                if let Some(state) = remote.frames.get_mut(sid) {
                    *state = FrameState::Unavailable;
                }
            }
            // The restored connection may be a new one underneath, on which nothing is
            // received until asked for again.
            VoiceEvent::Reconnected => {
                remote.told.retain(|_, (_, received)| !*received);
            }
            _ => {}
        }
    }

    /// Notes who started speaking, for the "most recent speaker" focus (row 39).
    fn note_speakers(&mut self, machine: &MachineVoice) {
        let mut speaking = BTreeSet::new();
        if self.self_speaking(machine)
            && let Some(own) = self.connection.connection_id()
        {
            speaking.insert(own.to_owned());
        }
        for participant in self.live.participants() {
            if self.participant_speaking(participant) {
                speaking.insert(participant.connection_id.clone());
            }
        }
        let remote = &mut self.camera.remote;
        if speaking == remote.speaking {
            return;
        }
        for started in speaking.difference(&remote.speaking) {
            remote.recent_speakers.retain(|recent| recent != started);
            remote.recent_speakers.insert(0, started.clone());
        }
        remote.recent_speakers.truncate(RECENT_SPEAKERS_MAX);
        remote.speaking = speaking;
    }

    /// Tells the room which cameras to receive, each only when it changed.
    fn sync_cameras(&mut self, effects: &mut Effects<'_>) {
        let publications: Vec<(String, String, String)> = self
            .live
            .participants()
            .filter_map(|participant| {
                participant.camera().map(|track| {
                    (
                        participant.identity.clone(),
                        participant.connection_id.clone(),
                        track.sid.clone(),
                    )
                })
            })
            .collect();
        let remote = &mut self.camera.remote;
        // Gone publications: nothing to tell, nothing to keep.
        remote.told.retain(|identity, (sid, _)| {
            publications
                .iter()
                .any(|(other, _, other_sid)| other == identity && other_sid == sid)
        });
        for (identity, connection_id, sid) in publications {
            let wanted = remote.wanted(&connection_id);
            let told = (sid.clone(), wanted);
            if remote.told.get(&identity) == Some(&told) {
                continue;
            }
            effects.push(Effect::Voice(VoiceCommand::SetSubscribed {
                identity: identity.clone(),
                source: TrackSource::Camera,
                subscribed: wanted,
            }));
            remote.told.insert(identity, told);
            if wanted {
                let timer = effects.schedule(CAMERA_FRAME_TIMEOUT);
                remote.frames.insert(sid, FrameState::Waiting(timer));
            } else {
                remote.frames.remove(&sid);
            }
        }
        let told = &remote.told;
        remote.frames.retain(|sid, _| {
            told.values()
                .any(|(told, received)| told == sid && *received)
        });
    }

    /// Whether a remote camera is shown and received: it keeps the display awake.
    pub(crate) fn remote_camera_shown(&self) -> bool {
        let remote = &self.camera.remote;
        self.live.participants().any(|participant| {
            remote.shown.contains(&participant.connection_id)
                && !remote.disabled.contains(&participant.connection_id)
                && remote.is_received(&participant.identity)
        })
    }

    /// Whether `connection_id` is this client's own connection.
    fn is_own_connection(&self, connection_id: &str) -> bool {
        self.connection.connection_id() == Some(connection_id)
    }
}

/// Which picture a tile's camera shows: a key of the frame bus, named here as the core has
/// no frame bus (`flaxative_video::VideoKey::LocalCamera` and `VideoKey::Remote { sid }`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CameraVideoKey {
    /// This client's own camera.
    LocalCamera,
    /// A remote camera, by publication sid.
    Remote { sid: String },
}

/// What a participant tile shows of the participant's camera (spec §10.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TileCamera {
    /// No camera: the avatar tile.
    None,
    /// A camera whose first frame has not arrived: "Camera loading".
    Loading,
    /// The camera's picture; `mirrored` for the own camera with "Mirror camera" on.
    Video { key: CameraVideoKey, mirrored: bool },
    /// The own camera with "Show my own camera" off: "Camera hidden", "Show camera".
    Hidden,
    /// "Disable video locally": the slashed camera over the avatar.
    DisabledLocally,
    /// No frame came (a codec this build cannot decode), or the room could not receive it:
    /// the avatar with the camera icon.
    Unavailable,
}

/// What the tile of `connection_id` shows of its camera.
#[must_use]
pub fn tile_camera(app: &App, connection_id: &str) -> TileCamera {
    let voice = &app.voice;
    if voice.is_own_connection(connection_id) {
        if !has_live_camera(app, connection_id) {
            return TileCamera::None;
        }
        let video = &app.machine.voice.settings.video;
        return if video.show_my_own_camera {
            TileCamera::Video {
                key: CameraVideoKey::LocalCamera,
                mirrored: video.mirror_camera,
            }
        } else {
            TileCamera::Hidden
        };
    }
    if !has_live_camera(app, connection_id) {
        return TileCamera::None;
    }
    let remote = &voice.camera.remote;
    if remote.is_disabled_locally(connection_id) {
        return TileCamera::DisabledLocally;
    }
    let Some(track) = voice
        .live
        .participants()
        .find(|participant| participant.connection_id == connection_id)
        .and_then(|participant| participant.camera())
    else {
        // The voice state says it is on; the publication is on its way.
        return TileCamera::Loading;
    };
    match remote.frames.get(&track.sid) {
        Some(FrameState::Playing) => TileCamera::Video {
            key: CameraVideoKey::Remote {
                sid: track.sid.clone(),
            },
            mirrored: false,
        },
        Some(FrameState::Unavailable) => TileCamera::Unavailable,
        Some(FrameState::Waiting(_)) | None => TileCamera::Loading,
    }
}

/// Whether the connection's camera is on (row 28): the room's camera publication, not
/// muted; while the room has none, the voice state's `self_video`. This client's own
/// connection: its voice state.
#[must_use]
pub fn has_live_camera(app: &App, connection_id: &str) -> bool {
    let voice = &app.voice;
    let from_state = || {
        voice
            .states
            .by_connection(connection_id)
            .is_some_and(|state| state.self_video)
    };
    if voice.is_own_connection(connection_id) {
        return from_state();
    }
    let track = voice
        .live
        .participants()
        .find(|participant| participant.connection_id == connection_id)
        .and_then(|participant| participant.camera());
    match track {
        Some(track) => !track.muted,
        None => from_state(),
    }
}

/// "Show non-video participants" off (row 40): the connections among `connections` whose
/// camera is on, in their order; all of them when none has one.
#[must_use]
pub fn non_video_filter(app: &App, connections: &[String]) -> Vec<String> {
    let with_camera: Vec<String> = connections
        .iter()
        .filter(|connection| has_live_camera(app, connection))
        .cloned()
        .collect();
    if with_camera.is_empty() {
        connections.to_vec()
    } else {
        with_camera
    }
}

/// What the call view focuses when nothing is pinned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FocusDefault {
    /// A watched stream.
    Stream(StreamKey),
    /// A participant's camera.
    Camera(ConnectionRef),
}

/// The default focus (spec §10.3, row 39): the first watched stream; else, in the Focus
/// layout, the camera of whoever speaks now or spoke most recently (the first in the
/// participants' order when nobody has); else nothing, and the grid shows.
#[must_use]
pub fn focus_default(app: &App) -> Option<FocusDefault> {
    let voice = &app.voice;
    if let Some(key) = voice.streams.watching.first() {
        return Some(FocusDefault::Stream(key.clone()));
    }
    if app.machine.voice.settings.video.call_layout != CallLayout::Focus {
        return None;
    }
    let channel_id = voice.live_channel()?;
    let remote = &voice.camera.remote;
    let own_hidden = !app.machine.voice.settings.video.show_my_own_camera;
    voice_channel_participants(app, channel_id)
        .into_iter()
        .enumerate()
        .filter(|(_, row)| !(own_hidden && voice.is_own_connection(&row.connection_id)))
        .filter(|(_, row)| has_live_camera(app, &row.connection_id))
        .min_by_key(|(order, row)| {
            (
                !remote.speaking.contains(&row.connection_id),
                remote.recency(&row.connection_id),
                *order,
            )
        })
        .map(|(_, row)| {
            FocusDefault::Camera(ConnectionRef {
                user_id: row.user_id,
                connection_id: row.connection_id,
            })
        })
}

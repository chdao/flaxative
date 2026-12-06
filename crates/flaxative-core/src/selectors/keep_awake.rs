//! Whether the display must be kept awake (#913): no dimming, no screen lock, no display
//! sleep.
//!
//! What users of the original experience, which comes from two places:
//!
//! - The desktop app holds Electron's `powerSaveBlocker.start('prevent-display-sleep')` while
//!   "streaming priority" is acquired (`fluxer_desktop/src/main/StreamingPriority.ts`). Its
//!   only callers are the screen-share flows of the renderer
//!   (`VoiceEngineV2AppScreenShareLiveKitFlows.ts`, through
//!   `VoiceEngineV2AppScreenShareExecutionAdapter.setStreamingPriorityInternal`): acquired when
//!   the user's own share starts (`setEnabled(true)`, before the capture and its system picker;
//!   a device share and the restore after a room reconnect also acquire), kept while the
//!   source is switched or the codec republished, released when the share stops, fails, is
//!   cancelled, or the room disconnects, and when the renderer dies or navigates.
//! - Chromium itself holds a display wake lock while a visible `<video>` plays. In a call that
//!   is a watched stream's tile and every camera tile (the own preview included). The fork's
//!   source never asks for it, and the web client does not use the Screen Wake Lock API, but
//!   users of the original do see the display stay awake then.
//!
//! So the display stays awake while any of these holds:
//!
//! 1. the own share is [`Starting`](GoLive::Starting) or [`Live`](GoLive::Live), also while
//!    the switch picker changes its source ([`Picking { switch: true }`](GoLive::Picking)); not
//!    while the in-app picker is open before a share (the original opens it before
//!    `setEnabled`), not while [`Stopping`](GoLive::Stopping);
//! 2. a remote stream is watched whose video arrives or is expected: a key in
//!    [`Streams::watching`] whose playback is not [`Failed`](RemoteStreamState::Failed). An
//!    [`Ended`](RemoteStreamState::Ended) tile counts while the watch lasts (its grace period),
//!    not once the watch is dropped;
//! 3. a camera is shown: the own camera on (the own voice state's `self_video`, or the
//!    camera's machine) or in its preview (the capture is open), or a remote camera the
//!    client receives and the call view shows (`camera::remote`); not one disabled locally,
//!    nor one off screen that is still received during its grace.
//!
//! A voice-only call keeps nothing awake.
//!
//! Chromium holds its lock only while the video is visible, so reasons 2 and 3 hold only while
//! the window is shown ([`WindowState::shown`]: not hidden to the tray, not minimised; #916).
//! Reason 1 is Electron's blocker, which ignores the window.

use fluxer_proto::stream::StreamKey;

use crate::app::App;
use crate::ids::TimerId;
use crate::shell::WindowState;
use crate::voice::Voice;
use crate::voice::stream::{GoLive, RemoteStreamState, Streams};

/// Why the display is kept awake.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AwakeReason {
    /// The own screen share runs.
    Sharing,
    /// A remote stream is watched.
    Watching,
    /// A camera is shown in the call.
    Camera,
}

/// Whether the display must be kept awake now. The runtime holds one inhibitor while this
/// is true, whatever the reasons and however they change.
#[must_use]
pub fn keep_display_awake(app: &App) -> bool {
    keep_awake_demand(&app.voice, &app.machine.shell.window).awake()
}

/// What keeps the display awake, in enough detail to tell one stretch of demand from another:
/// the reasons, the stage of the own share and the streams watched. The runtime retries a
/// refused or failed inhibition whenever this changes, even when it never saw
/// [`keep_display_awake`] turn false in between (it sees the state only now and then: a share
/// stopped and started again between two looks is a new demand, #913).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeepAwakeDemand {
    /// [`keep_awake_reasons`], without those of the video while the window is not shown;
    /// empty: the display may sleep.
    pub reasons: Vec<AwakeReason>,
    /// The stage of the own share, while it keeps the display awake.
    pub share: Option<ShareStage>,
    /// The watched streams that keep the display awake (none while the window is not shown).
    pub watched: Vec<StreamKey>,
}

impl KeepAwakeDemand {
    /// Whether the display must be kept awake.
    #[must_use]
    pub fn awake(&self) -> bool {
        !self.reasons.is_empty()
    }
}

/// The stage of the own share that keeps the display awake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareStage {
    /// Starting, with the start's timer (a new one for every start).
    Starting(TimerId),
    /// Live, with its video publication once the room confirmed it.
    Live(Option<String>),
    /// Live, the switch picker open.
    Switching,
}

/// [`KeepAwakeDemand`] now, for the call's `voice` and the `window` (#916: a window that is not
/// shown keeps only the own share's reason).
#[must_use]
pub fn keep_awake_demand(voice: &Voice, window: &WindowState) -> KeepAwakeDemand {
    let shown = window.shown();
    let share = match &voice.streams.outgoing {
        GoLive::Starting { since, .. } => Some(ShareStage::Starting(*since)),
        GoLive::Live { video_sid, .. } => Some(ShareStage::Live(video_sid.clone())),
        GoLive::Picking { switch: true } => Some(ShareStage::Switching),
        GoLive::Idle | GoLive::Picking { switch: false } | GoLive::Stopping => None,
    };
    let watched = voice
        .streams
        .watching
        .iter()
        .filter(|_| shown)
        .filter(|key| watched_keeps_display_awake(&voice.streams, key))
        .cloned()
        .collect();
    let mut reasons = keep_awake_reasons(voice);
    if !shown {
        reasons.retain(|reason| *reason == AwakeReason::Sharing);
    }
    KeepAwakeDemand {
        reasons,
        share,
        watched,
    }
}

/// Every reason that holds now with the window shown, in [`AwakeReason`]'s order.
#[must_use]
pub fn keep_awake_reasons(voice: &Voice) -> Vec<AwakeReason> {
    let mut reasons = Vec::new();
    if share_keeps_display_awake(&voice.streams.outgoing) {
        reasons.push(AwakeReason::Sharing);
    }
    if watching_keeps_display_awake(&voice.streams) {
        reasons.push(AwakeReason::Watching);
    }
    if camera_keeps_display_awake(voice) {
        reasons.push(AwakeReason::Camera);
    }
    reasons
}

/// Reason 1, for the own share's state alone.
#[must_use]
pub fn share_keeps_display_awake(share: &GoLive) -> bool {
    match share {
        GoLive::Starting { .. } | GoLive::Live { .. } | GoLive::Picking { switch: true } => true,
        GoLive::Idle | GoLive::Picking { switch: false } | GoLive::Stopping => false,
    }
}

/// Reason 2: a watched stream whose video arrives or is expected.
#[must_use]
pub fn watching_keeps_display_awake(streams: &Streams) -> bool {
    streams
        .watching
        .iter()
        .any(|key| watched_keeps_display_awake(streams, key))
}

/// A watched stream's video arrives or is expected: it is not [`Failed`](RemoteStreamState::Failed).
fn watched_keeps_display_awake(streams: &Streams, key: &StreamKey) -> bool {
    streams
        .remote_for(key)
        .is_none_or(|stream| !matches!(stream.state, RemoteStreamState::Failed { .. }))
}

/// Reason 3: the own camera is on (the own voice state's `self_video`) or its capture is
/// open (the camera's machine: on, or in the preview), or a remote camera is received and
/// shown.
#[must_use]
pub fn camera_keeps_display_awake(voice: &Voice) -> bool {
    voice.own_state().is_some_and(|state| state.self_video)
        || voice.camera.capture_open()
        || voice.remote_camera_shown()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fluxer_proto::Snowflake;

    use crate::voice::stream::RemoteStream;
    use crate::voice::{Degradation, EncodeParams, EncoderBackend, SourceChoice, VideoCodec};

    fn live(video_sid: Option<&str>) -> GoLive {
        GoLive::Live {
            source: SourceChoice::Source("screen-1".to_owned()),
            video_sid: video_sid.map(str::to_owned),
            audio_sid: None,
            codec: VideoCodec::H264,
            params: EncodeParams {
                width: 1920,
                height: 1080,
                fps: 30,
                max_bitrate: 4_000_000,
                degradation: Degradation::default(),
                scalability_mode: None,
                backend: EncoderBackend::default(),
                encoder_gpu: None,
                motion: false,
            },
        }
    }

    #[test]
    fn the_table() {
        let table = [
            (GoLive::Idle, false, "not sharing"),
            (
                GoLive::Picking { switch: false },
                false,
                "in-app picker before a share",
            ),
            (
                GoLive::Starting {
                    source: SourceChoice::SystemPicker,
                    since: TimerId(1),
                },
                true,
                "capture starting, system picker open",
            ),
            (
                GoLive::Starting {
                    source: SourceChoice::Source("screen-1".to_owned()),
                    since: TimerId(1),
                },
                true,
                "capture starting",
            ),
            (live(None), true, "live, publication not yet confirmed"),
            (live(Some("TR_video")), true, "live"),
            (
                GoLive::Picking { switch: true },
                true,
                "live, switch picker open",
            ),
            (GoLive::Stopping, false, "stopping"),
        ];
        for (share, awake, what) in table {
            assert_eq!(
                share_keeps_display_awake(&share),
                awake,
                "{what}: {share:?}"
            );
        }
    }

    fn streams(watched: bool, state: Option<RemoteStreamState>) -> Streams {
        let key = StreamKey::new(Some(Snowflake(1)), Some(Snowflake(2)), "amber-kestrel");
        let mut streams = Streams::default();
        if watched {
            streams.watching.push(key.clone());
        }
        if let Some(state) = state {
            streams.remote.insert(
                "TR_screen".to_owned(),
                RemoteStream {
                    key,
                    identity: "user_3_amber-kestrel".to_owned(),
                    sid: "TR_screen".to_owned(),
                    state,
                    buffering: None,
                    grace: None,
                },
            );
        }
        streams
    }

    #[test]
    fn the_watching_table() {
        let playing = RemoteStreamState::Playing {
            width: 1920,
            height: 1080,
        };
        let failed = RemoteStreamState::Failed {
            code: "no route".to_owned(),
        };
        let table = [
            (streams(false, None), false, "nothing watched"),
            (
                streams(true, None),
                true,
                "watched, not published yet: video expected",
            ),
            (
                streams(true, Some(RemoteStreamState::Waiting)),
                true,
                "subscribed, no frame yet",
            ),
            (
                streams(true, Some(RemoteStreamState::Buffering)),
                true,
                "buffering",
            ),
            (streams(true, Some(playing.clone())), true, "playing"),
            (
                streams(true, Some(RemoteStreamState::Ended)),
                true,
                "ended, still watched (republish grace)",
            ),
            (
                streams(false, Some(RemoteStreamState::Ended)),
                false,
                "ended tile left after the watch was dropped",
            ),
            (
                streams(false, Some(playing)),
                false,
                "a playback entry without a watch",
            ),
            (streams(true, Some(failed)), false, "watching failed"),
        ];
        for (streams, awake, what) in table {
            assert_eq!(watching_keeps_display_awake(&streams), awake, "{what}");
        }
    }

    fn window(visible: bool, minimized: bool) -> WindowState {
        let mut window = WindowState::default();
        window.visible = visible;
        window.minimized = minimized;
        window
    }

    /// Chromium's wake lock (watching, cameras) holds only while the video is visible;
    /// Electron's blocker for the own share ignores the window (#916).
    #[test]
    fn the_window_table() {
        let sharing = || {
            let mut voice = Voice::default();
            voice.streams.outgoing = live(Some("TR_video"));
            voice
        };
        let watching = || Voice {
            streams: streams(true, Some(RemoteStreamState::Waiting)),
            ..Voice::default()
        };
        let both = || {
            let mut voice = watching();
            voice.streams.outgoing = live(Some("TR_video"));
            voice
        };
        let shown = window(true, false);
        let minimized = window(true, true);
        let hidden = window(false, false);
        let table = [
            (
                sharing(),
                shown.clone(),
                vec![AwakeReason::Sharing],
                "sharing, shown",
            ),
            (
                sharing(),
                minimized.clone(),
                vec![AwakeReason::Sharing],
                "sharing, minimised",
            ),
            (
                sharing(),
                hidden.clone(),
                vec![AwakeReason::Sharing],
                "sharing, in the tray",
            ),
            (
                watching(),
                shown.clone(),
                vec![AwakeReason::Watching],
                "watching, shown",
            ),
            (watching(), minimized.clone(), vec![], "watching, minimised"),
            (watching(), hidden.clone(), vec![], "watching, in the tray"),
            (
                both(),
                shown,
                vec![AwakeReason::Sharing, AwakeReason::Watching],
                "sharing and watching, shown",
            ),
            (
                both(),
                minimized,
                vec![AwakeReason::Sharing],
                "both, minimised",
            ),
            (
                both(),
                hidden.clone(),
                vec![AwakeReason::Sharing],
                "both, in the tray",
            ),
            (Voice::default(), hidden, vec![], "nothing, in the tray"),
        ];
        for (voice, window, reasons, what) in table {
            let demand = keep_awake_demand(&voice, &window);
            assert_eq!(demand.reasons, reasons, "{what}");
            assert_eq!(demand.awake(), !reasons.is_empty(), "{what}");
            if !window.shown() {
                assert!(demand.watched.is_empty(), "{what}");
            }
        }
    }

    #[test]
    fn a_new_start_is_a_new_demand() {
        let mut voice = Voice::default();
        let shown = WindowState::default();
        let keep_awake_demand = |voice: &Voice| keep_awake_demand(voice, &shown);
        assert_eq!(keep_awake_demand(&voice), KeepAwakeDemand::default());
        assert!(!keep_awake_demand(&voice).awake());
        let starting = |since| GoLive::Starting {
            source: SourceChoice::SystemPicker,
            since: TimerId(since),
        };
        voice.streams.outgoing = starting(1);
        let first = keep_awake_demand(&voice);
        assert!(first.awake());
        assert_eq!(first.reasons, vec![AwakeReason::Sharing]);
        // Stopped and started again between two looks: the same reasons, another demand.
        voice.streams.outgoing = starting(2);
        let second = keep_awake_demand(&voice);
        assert_eq!(second.reasons, first.reasons);
        assert_ne!(second, first);
        voice.streams.outgoing = live(Some("TR_a"));
        let live_a = keep_awake_demand(&voice);
        voice.streams.outgoing = live(Some("TR_b"));
        assert_ne!(keep_awake_demand(&voice), live_a);
        // Watching another stream changes it too; a failed watch does not count.
        voice.streams = streams(true, Some(RemoteStreamState::Waiting));
        let watching = keep_awake_demand(&voice);
        assert_eq!(watching.reasons, vec![AwakeReason::Watching]);
        assert_eq!(watching.watched.len(), 1);
        voice.streams = streams(
            true,
            Some(RemoteStreamState::Failed {
                code: "no route".to_owned(),
            }),
        );
        assert_eq!(keep_awake_demand(&voice), KeepAwakeDemand::default());
    }
}

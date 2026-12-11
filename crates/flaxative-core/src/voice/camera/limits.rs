//! When the own camera may be turned on (Camera spec §6.1 "Limits", inventory rows 2–3 and
//! 6): the camera button of the control bar and of the voice panel, with the original's
//! tooltips, and the same rules for the reducer.
//!
//! As the original's `selectCameraLabel` (`VoiceControlBarStateMachine.ts:88-119`), every
//! disabled state applies to a camera that is off; one that is on can always be turned off.
//! Off, the camera is refused, in this order:
//!
//! 1. not connected ("Waiting for connection...", `LocalParticipantControls.tsx:53`);
//! 2. no capture back end in this build (a native addition, spec §11's last row);
//! 3. no STREAM in the channel (always allowed in a DM call): "You can't turn on your camera
//!    in this channel";
//! 4. more than 25 connections in the channel, on the control bar only (the voice panel has
//!    no participant check, row 6; the preview's "Turn on camera" follows the voice panel):
//!    "Cameras are off above 25 participants";
//! 5. 25 distinct users with `self_video` in the channel, none of them this user
//!    (`VoiceCameraCapacity.ts:33`): "Camera limit reached — up to 25 people can share video
//!    in this channel."

use std::collections::BTreeSet;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::{Permissions, Snowflake};

use crate::app::App;
use crate::channels::Channels;
use crate::guilds::Guilds;
use crate::voice::Voice;
use crate::voice::connection::{VoiceConnection, VoiceTarget};

/// The most users with a camera on in a voice channel, and the most participants with
/// which cameras can be turned on (`VOICE_CHANNEL_CAMERA_USER_LIMIT`, `LimitConstants.ts:17`).
pub const CAMERA_USER_LIMIT: usize = 25;

/// The button's tooltip with the camera off (`VoiceMessageDescriptors.ts:214`).
pub const TURN_ON_CAMERA: &str = msg!("Turn on camera");
/// The button's tooltip with the camera on (`CommonMessageDescriptors.ts:516`).
pub const TURN_OFF_CAMERA: &str = msg!("Turn off camera");
/// Without STREAM (`VoiceSharedMessageDescriptors.ts:80`).
pub const NO_CAMERA_PERMISSION: &str = msg!("You can't turn on your camera in this channel");
/// While connecting (`LocalParticipantControls.tsx:53`).
pub const WAITING_FOR_CONNECTION: &str = msg!("Waiting for connection...");
/// **New string** (not in the original, whose browser always has a camera API): this build
/// or this system has no camera capture (`CameraFailure::Unsupported`, spec §11).
pub const UNSUPPORTED: &str = msg!("Camera capture isn't available on this system.");

/// "Cameras are off above {voiceChannelCameraUserLimit} participants" (`VoiceControlBar.tsx:128`).
#[must_use]
pub fn cameras_off_above() -> String {
    tf!(
        "Cameras are off above {voiceChannelCameraUserLimit} participants",
        voiceChannelCameraUserLimit = CAMERA_USER_LIMIT
    )
}

/// "Camera limit reached — up to {voiceChannelCameraUserLimit} people can share video in
/// this channel." (`media_engine_facade/shared.ts:27`).
#[must_use]
pub fn camera_limit_reached() -> String {
    tf!(
        "Camera limit reached — up to {voiceChannelCameraUserLimit} people can share video in this channel.",
        voiceChannelCameraUserLimit = CAMERA_USER_LIMIT
    )
}

/// Where a camera button is: the two differ in the participant check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CameraSurface {
    /// The call view's control bar (and the shortcut).
    ControlBar,
    /// The sidebar's voice panel (and the preview's "Turn on camera").
    VoicePanel,
}

/// Why the camera cannot be turned on now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CameraDisabled {
    NotConnected,
    Unsupported,
    NoPermission,
    TooManyParticipants,
    CameraLimit,
}

impl CameraDisabled {
    /// The tooltip that says why.
    #[must_use]
    pub fn tooltip(self) -> String {
        match self {
            Self::NotConnected => t(WAITING_FOR_CONNECTION).to_owned(),
            Self::Unsupported => t(UNSUPPORTED).to_owned(),
            Self::NoPermission => t(NO_CAMERA_PERMISSION).to_owned(),
            Self::TooManyParticipants => cameras_off_above(),
            Self::CameraLimit => camera_limit_reached(),
        }
    }
}

/// What a camera button shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CameraButtonState {
    /// The camera is on (starting or live): pressed; a click turns it off.
    On,
    /// Off; a click opens the preview.
    Off,
    /// Off, and cannot be turned on.
    Disabled(CameraDisabled),
}

/// A camera button: its state and its tooltip.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CameraButton {
    pub state: CameraButtonState,
    pub tooltip: String,
}

/// The control bar's camera button (rows 1–5).
#[must_use]
pub fn camera_button(app: &App) -> CameraButton {
    camera_button_on(app, CameraSurface::ControlBar)
}

/// The camera button of `surface`.
#[must_use]
pub fn camera_button_on(app: &App, surface: CameraSurface) -> CameraButton {
    if app.voice.camera.is_on() {
        return CameraButton {
            state: CameraButtonState::On,
            tooltip: t(TURN_OFF_CAMERA).to_owned(),
        };
    }
    match camera_block(app, surface) {
        Some(reason) => CameraButton {
            state: CameraButtonState::Disabled(reason),
            tooltip: reason.tooltip(),
        },
        None => CameraButton {
            state: CameraButtonState::Off,
            tooltip: t(TURN_ON_CAMERA).to_owned(),
        },
    }
}

/// Why the camera cannot be turned on from `surface` now; `None` when it can, or is on.
#[must_use]
pub fn camera_block(app: &App, surface: CameraSurface) -> Option<CameraDisabled> {
    let Some(me) = app.session.user().map(|user| user.id) else {
        return Some(CameraDisabled::NotConnected);
    };
    app.voice
        .camera_block(me, &app.guilds, &app.channels, surface)
}

impl Voice {
    /// [`camera_block`], from the parts of the store it reads.
    pub(crate) fn camera_block(
        &self,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
        surface: CameraSurface,
    ) -> Option<CameraDisabled> {
        if self.camera.is_on() {
            return None;
        }
        let VoiceConnection::Connected { target, .. } = &self.connection else {
            return Some(CameraDisabled::NotConnected);
        };
        if self.camera.unsupported() {
            return Some(CameraDisabled::Unsupported);
        }
        if !camera_allowed(*target, me, guilds, channels) {
            return Some(CameraDisabled::NoPermission);
        }
        if surface == CameraSurface::ControlBar
            && self.states.in_channel(target.channel_id).count() > CAMERA_USER_LIMIT
        {
            return Some(CameraDisabled::TooManyParticipants);
        }
        if self.camera_cap_reached(me, *target) {
            return Some(CameraDisabled::CameraLimit);
        }
        None
    }

    /// `isCameraUserCapBlocked`: 25 distinct users have their camera on in the channel, and
    /// none of this user's connections is one of them.
    fn camera_cap_reached(&self, me: Snowflake, target: VoiceTarget) -> bool {
        let mut users = BTreeSet::new();
        for state in self.states.in_channel(target.channel_id) {
            if !state.self_video {
                continue;
            }
            if state.user_id == me {
                return false;
            }
            users.insert(state.user_id);
        }
        users.len() >= CAMERA_USER_LIMIT
    }
}

/// Whether `me` may have a camera on in `target`: STREAM there (which ADMINISTRATOR and
/// owning the guild give); a DM call always allows it (`VoiceControlBar.tsx:237`).
pub(crate) fn camera_allowed(
    target: VoiceTarget,
    me: Snowflake,
    guilds: &Guilds,
    channels: &Channels,
) -> bool {
    if target.guild_id.is_none() {
        return true;
    }
    channels
        .by_id
        .get(&target.channel_id)
        .is_some_and(|channel| {
            guilds
                .permissions_in(me, channel)
                .contains(Permissions::STREAM)
        })
}

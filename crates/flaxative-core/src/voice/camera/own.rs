//! This client's own camera (Camera spec §6.1, §11, §13.1–2).
//!
//! ```text
//! Off ──OpenPreview──▶ Previewing ──TurnOn──▶ Starting ──published──▶ Live ──TurnOff──▶ Off
//!  │  ◀──ClosePreview──┘     │ capture Failed ▶ Previewing(error)         │ lost / denied / left
//!  └──Toggle (shortcut)──────────────────────▶ Starting                   └────────────▶ Off
//! ```
//!
//! - **The capture is open exactly while something uses it**: the preview (the modal or the
//!   settings' camera test, while it shows no error) or the camera being on.
//!   [`CameraCommand::Start`] is sent when the first use begins, [`CameraCommand::Stop`]
//!   when the last ends; "Turn on camera" in the preview keeps the running capture. Nothing
//!   else opens it: not a listing, a join, a reconnect or a device plugged in.
//! - **Turning on** (the preview's "Turn on camera", or the shortcut without the preview) is
//!   refused as [`limits`](super::limits) says. The capture's first frame →
//!   `VoiceCommand::PublishCamera` → the room confirms → op 4 `self_video: true` →
//!   `Chime::CameraOn`. The gateway never hears of a camera that is not published.
//! - **Turning off**: `CameraCommand::Stop` at once (unless the preview holds the capture),
//!   op 4 `self_video: false`, `UnpublishCamera`, `Chime::CameraOff`. The capture's stop
//!   waits for neither the room nor the gateway.
//! - **It also ends** when the connection is left, lost, moved or replaced (the room and the
//!   gateway go with it; the capture is stopped before either is told), when STREAM goes or
//!   the gateway clears the `self_video` it had accepted (no message, as the original), when
//!   the device is lost or stalls ([`STALL_GRACE`] after the backend's `Stalled`: "Your
//!   camera was disconnected."), when the capture fails, when the room refuses the
//!   publication (none confirmed within [`PUBLISH_TIMEOUT`]) or drops it outside a
//!   reconnect, and with `VOICE_CAMERA_USER_LIMIT`.
//! - **Reconnect of the same room**: the capture stays open; a publication the room lost on
//!   the way is published again when the room is back, and op 4 is said again. Not after
//!   [`RECONNECT_TIMEOUT`] without the room.
//! - **Device or quality changed** while the capture is open: it restarts on the new device
//!   or mode (`Stop`, `Start`); the publication follows the new frames: a new frame rate or
//!   size at once (`UpdateCameraEncoding`), a new maximum bitrate or new layers by
//!   publishing again (`UnpublishCamera`, `PublishCamera`; #997, as the original); a capture
//!   not back within [`CAPTURE_RESTART_TIMEOUT`] counts as failed.
//! - **The preview** closes when the modal or the settings page closes
//!   ([`CameraAction::ClosePreview`]), when the window is hidden, and when the session locks
//!   or suspends.
//! - **Failures** map to [`CameraNotice`]s (spec §11): after any of them the camera is off
//!   (or previewing with the error shown) and the device is closed.
//!
//! Logs carry device ids only as [`device_hash`] and never anything of a frame (spec §13).

use std::time::Duration;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::gateway::{GatewayErrorCode, VoiceState, VoiceStateUpdateParams};
use fluxer_proto::{GatewayEvent, Snowflake};

use crate::channels::Channels;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::TimerId;
use crate::machine::MachineVoice;
use crate::selectors::profile::PRODUCT_NAME;
use crate::shell::ports::{SessionEvent, ShellAction, ShellEvent, WindowRequest};
use crate::voice::Voice;
use crate::voice::camera::CameraState;
use crate::voice::camera::backgrounds::{CameraFxCommand, FxConfig, FxState};
use crate::voice::camera::limits::{CameraSurface, camera_allowed};
use crate::voice::camera::params;
use crate::voice::camera::ports::{
    CameraAction, CameraCommand, CameraEncode, CameraEvent, CameraFailure, CameraId, CameraTarget,
    LocalPublication, device_hash,
};
use crate::voice::connection::{VoiceConnection, VoiceTarget};
use crate::voice::port::{AudioCommand, Chime, DeviceId, VideoCodec, VoiceCommand, VoiceEvent};
use crate::voice::settings::VoiceSettingChange;
use crate::voice::stream::entitlement::QualityEntitlement;

/// How long a restarted capture (another device or quality) may take to deliver again.
pub const CAPTURE_RESTART_TIMEOUT: Duration = Duration::from_secs(5);
/// How long after the backend's `Stalled` (itself 3 s without a frame) the camera counts
/// as lost.
pub const STALL_GRACE: Duration = Duration::from_secs(3);
/// How long the camera waits for its room to come back from a reconnect.
pub const RECONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the room has to confirm the camera's publication. The session reports nothing
/// for a publication it could not make (as for the screen share), so a refusal is this.
pub const PUBLISH_TIMEOUT: Duration = Duration::from_secs(10);

/// The preview's error title (`CameraPreviewModal.tsx`).
pub const CAMERA_ERROR: &str = msg!("Camera error");
/// The preview's error when the camera cannot be opened (`CameraPreviewModal.tsx:62`).
pub const PREVIEW_FAILED: &str =
    msg!("Failed to start camera preview. Check your camera permissions.");
/// **New string** (spec §16 D4): the camera is held by another program.
pub const CAMERA_IN_USE: &str =
    msg!("Your camera is being used by another app. Close it and try again.");
/// **New string** (spec §16 D5): the toast when the camera is unplugged or stalls.
pub const CAMERA_DISCONNECTED: &str = msg!("Your camera was disconnected.");
/// Turning on failed (`CameraPreviewModal.tsx:67`).
pub const FAILED_TO_ENABLE: &str = msg!("Failed to enable camera.");
/// The title of the generic error modal (`CommonMessageDescriptors.ts:292`).
pub const SOMETHING_WENT_WRONG: &str = msg!("Something went wrong");
/// The title of the permission modal (`MediaPermissionBlockedModal.tsx`).
pub const PERMISSION_REQUIRED: &str = msg!("Camera permission required");

/// The body of the permission modal on Windows and Linux (`MediaPermissionBlockedModal.tsx`,
/// `CAMERA_DESKTOP_DESCRIPTOR`).
#[must_use]
pub fn permission_required_body() -> String {
    tf!(
        "{productName} needs access to your camera. Allow camera access in your operating \
         system privacy settings and restart the app.",
        productName = PRODUCT_NAME
    )
}

/// What the preview says under "Camera error" for a failure (spec §11).
#[must_use]
pub fn preview_error_text(failure: &CameraFailure) -> &'static str {
    t(match failure {
        CameraFailure::Busy => CAMERA_IN_USE,
        CameraFailure::StreamedDevice => crate::voice::stream::device::DEVICE_STREAMED,
        CameraFailure::NotFound
        | CameraFailure::NotAllowed
        | CameraFailure::Unsupported
        | CameraFailure::Other(_) => PREVIEW_FAILED,
    })
}

/// Where this client's own camera is (spec §6.1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OwnCamera {
    /// Nothing uses the camera.
    #[default]
    Off,
    /// The preview is open and the camera is not on. With an `error` the capture is closed
    /// and the preview says why ([`preview_error_text`]).
    Previewing { error: Option<CameraFailure> },
    /// Turned on: the capture is starting, or the room has not confirmed the publication
    /// yet. The gateway has not heard of it.
    Starting,
    /// The room confirmed the publication `sid`; op 4 says `self_video: true`.
    Live { sid: String },
}

/// The capture as the store asked for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OwnCapture {
    Closed,
    /// Asked to start (or to restart on another device or mode); no frame yet.
    Opening,
    /// Delivering frames of this size and rate ("Initializing camera..." until then).
    Open {
        width: u32,
        height: u32,
        fps: u32,
    },
}

/// What the user is told about the camera (spec §11), until
/// [`UserAction::DismissVoiceError`] or the next camera action. The preview's own errors
/// are in [`OwnCamera::Previewing`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CameraNotice {
    /// The system refused access: the "Camera permission required" modal.
    PermissionRequired,
    /// Turning on failed, or the room refused or dropped the camera: "Something went
    /// wrong" — "Failed to enable camera.".
    EnableFailed,
    /// Turning on from the shortcut found the camera held by another program (a toast).
    InUse,
    /// The camera was unplugged or stalled (a toast, with the camera-off sound).
    Disconnected,
    /// The gateway's `VOICE_CAMERA_USER_LIMIT` (a toast, spec §16 D3).
    CameraLimit,
    /// The background effect cannot run while the camera is live and the preview closed (a
    /// toast, once per camera session; camera backgrounds spec §5.5).
    BackgroundUnavailable,
    /// Turning on from the shortcut found the camera's device being streamed (a toast,
    /// Capture card spec §3).
    DeviceStreamed,
}

/// How a [`CameraNotice`] is shown.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum NoticeView {
    /// A modal with one button.
    Modal { title: &'static str, body: String },
    /// A toast.
    Toast(String),
}

impl CameraNotice {
    /// The modal or toast of spec §11.
    #[must_use]
    pub fn view(self) -> NoticeView {
        match self {
            Self::PermissionRequired => NoticeView::Modal {
                title: t(PERMISSION_REQUIRED),
                body: permission_required_body(),
            },
            Self::EnableFailed => NoticeView::Modal {
                title: t(SOMETHING_WENT_WRONG),
                body: t(FAILED_TO_ENABLE).to_owned(),
            },
            Self::InUse => NoticeView::Toast(t(CAMERA_IN_USE).to_owned()),
            Self::Disconnected => NoticeView::Toast(t(CAMERA_DISCONNECTED).to_owned()),
            Self::CameraLimit => NoticeView::Toast(super::limits::camera_limit_reached()),
            Self::DeviceStreamed => {
                NoticeView::Toast(t(crate::voice::stream::device::DEVICE_STREAMED).to_owned())
            }
            Self::BackgroundUnavailable => {
                NoticeView::Toast(t(super::backgrounds::UNAVAILABLE).to_owned())
            }
        }
    }
}

/// What the own camera's machine keeps besides [`OwnCamera`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OwnLink {
    /// The preview is open.
    preview: bool,
    /// The capture failed while the preview was open: it shows this, and does not hold the
    /// capture until it is closed or another device or quality is chosen.
    preview_error: Option<CameraFailure>,
    capture: Capture,
    /// The camera is on.
    on: Option<TurnedOn>,
    /// The timer that ends a stalled capture.
    stall: Option<TimerId>,
    /// The id of the last camera publication asked for; it outlives the account so that no
    /// two publications of the process have the same.
    last_id: CameraId,
    /// The backend said it cannot capture a camera.
    unsupported: bool,
    /// What the background effect was last configured to, while the capture is open
    /// (camera backgrounds spec §8.2); `None` while it is closed.
    fx_sent: Option<FxConfig>,
    /// The effect was reported unavailable in this camera session: the user was told.
    fx_noticed: bool,
}

/// The capture as the store last asked for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Capture {
    #[default]
    Closed,
    Opening {
        device: DeviceId,
        target: CameraTarget,
        /// For a restart: the timer that ends a capture that does not come back.
        restart: Option<TimerId>,
    },
    Open {
        device: DeviceId,
        target: CameraTarget,
        width: u32,
        height: u32,
        fps: u32,
    },
}

/// The camera is on.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TurnedOn {
    /// Where it was turned on; it ends when the connection is anywhere else.
    channel: VoiceTarget,
    publication: Publication,
    /// The gateway reported `self_video: true` for this connection: a later `false` means
    /// it took the camera away.
    confirmed: bool,
    /// `Chime::CameraOn` played (a republish after a reconnect plays nothing).
    chimed: bool,
    /// The timer that ends the camera when the room does not come back.
    reconnect: Option<TimerId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Publication {
    /// Waiting for the capture's first frame, or for the room after a reconnect.
    Waiting,
    /// `PublishCamera` sent; `since` is the [`PUBLISH_TIMEOUT`]. `again`: published anew
    /// for a new bitrate or layers (#997), so op 4 keeps saying `self_video: true`.
    Asked {
        id: CameraId,
        codec: VideoCodec,
        encode: CameraEncode,
        since: TimerId,
        again: bool,
    },
    Published {
        id: CameraId,
        sid: String,
        codec: VideoCodec,
        encode: CameraEncode,
    },
    /// The room lost it while reconnecting.
    Lost,
}

impl CameraState {
    /// The capture as the store asked for it.
    #[must_use]
    pub fn capture(&self) -> OwnCapture {
        match &self.link.capture {
            Capture::Closed => OwnCapture::Closed,
            Capture::Opening { .. } => OwnCapture::Opening,
            Capture::Open {
                width, height, fps, ..
            } => OwnCapture::Open {
                width: *width,
                height: *height,
                fps: *fps,
            },
        }
    }

    /// Whether the device is open, or being opened.
    #[must_use]
    pub fn capture_open(&self) -> bool {
        self.link.capture != Capture::Closed
    }

    /// Whether something uses the capture: the preview showing no error, or the camera
    /// being on. The capture is open exactly while this holds.
    #[must_use]
    pub fn in_use(&self) -> bool {
        (self.link.preview && self.link.preview_error.is_none()) || self.link.on.is_some()
    }

    /// Whether the preview is open (also with an error, and while the camera is on).
    #[must_use]
    pub fn preview_open(&self) -> bool {
        self.link.preview
    }

    /// Whether the camera is on: starting or live. What the button, the status API's
    /// `selfVideo` and the tray read.
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.link.on.is_some()
    }

    /// Whether the room confirmed the camera's publication.
    #[must_use]
    pub fn is_published(&self) -> bool {
        matches!(
            self.link.on,
            Some(TurnedOn {
                publication: Publication::Published { .. },
                ..
            })
        )
    }

    /// The codec and encoding of the camera's confirmed publication.
    #[must_use]
    pub fn published_encode(&self) -> Option<(VideoCodec, &CameraEncode)> {
        match &self.link.on {
            Some(TurnedOn {
                publication: Publication::Published { codec, encode, .. },
                ..
            }) => Some((*codec, encode)),
            _ => None,
        }
    }

    /// Whether the backend said it cannot capture a camera.
    #[must_use]
    pub fn unsupported(&self) -> bool {
        self.link.unsupported
    }

    /// Brings [`Self::own`] in line with the machine.
    fn refresh(&mut self) {
        self.own = match &self.link.on {
            Some(TurnedOn {
                publication: Publication::Published { sid, .. },
                ..
            }) => OwnCamera::Live { sid: sid.clone() },
            Some(_) => OwnCamera::Starting,
            None if self.link.preview => OwnCamera::Previewing {
                error: self.link.preview_error.clone(),
            },
            None => OwnCamera::Off,
        };
    }
}

/// A device id for logs.
fn hashed(device: &DeviceId) -> String {
    if device.is_system_default() {
        "default".to_owned()
    } else {
        device_hash(&device.0)
    }
}

impl Voice {
    /// Runs the own camera's machine for one event, after the connection, the live room and
    /// the screen share took it in. Called only while an account is logged in.
    pub(crate) fn reduce_own_camera(
        &mut self,
        machine: &mut MachineVoice,
        event: &CoreEvent,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        let mut reconfigure = false;
        match event {
            // About 40 level reports a second; none concerns the camera.
            CoreEvent::Audio(_) => return,
            CoreEvent::User(action) => {
                reconfigure = matches!(
                    action,
                    UserAction::Camera(CameraAction::SelectDevice(_))
                        | UserAction::SetVoiceSetting(
                            VoiceSettingChange::VideoDevice(_)
                                | VoiceSettingChange::CameraResolution(_)
                        )
                );
                self.on_camera_action(machine, action, me, guilds, channels, quality, effects);
            }
            // The list is the machine's (every account's picker, the capture's pairing).
            CoreEvent::Camera(CameraEvent::Devices(devices)) => {
                machine.camera_devices.clone_from(devices);
            }
            CoreEvent::Camera(event) => self.on_camera_event(machine, event, quality, effects),
            CoreEvent::Voice(event) => self.on_camera_room(machine, event, quality, effects),
            CoreEvent::Timer(id) => self.on_camera_timer(machine, *id, effects),
            CoreEvent::Gateway(GatewayEvent::VoiceStateUpdate(state)) => {
                self.on_own_video_state(machine, state, me, effects);
            }
            CoreEvent::GatewayError(error)
                if error.code == GatewayErrorCode::VoiceCameraUserLimit && self.camera.is_on() =>
            {
                tracing::info!("voice: the gateway refused the camera (camera user limit)");
                self.end_camera(machine, true, effects);
                self.camera.notice = Some(CameraNotice::CameraLimit);
            }
            CoreEvent::Shell(ShellEvent::Session(
                SessionEvent::Locked | SessionEvent::Suspending,
            )) => {
                self.close_camera_preview();
            }
            _ => {}
        }
        self.enforce_camera(machine, me, guilds, channels, effects);
        self.sync_camera_capture(machine, quality, reconfigure, effects);
        self.publish_camera_if_ready(machine, quality, effects);
        self.sync_announced(machine, effects);
        self.sync_camera_fx(machine, effects);
        self.camera.refresh();
    }

    /// Tells the background effect what to do while the capture is open, whenever that
    /// changed (camera backgrounds spec §8.2, §8.3); forgets it, and the session's notice,
    /// once the capture is closed.
    fn sync_camera_fx(&mut self, machine: &mut MachineVoice, effects: &mut Effects<'_>) {
        if self.camera.link.capture == Capture::Closed {
            self.camera.link.fx_sent = None;
            self.camera.link.fx_noticed = false;
            machine.backgrounds.fx = FxState::Off;
            return;
        }
        let wanted = FxConfig::of(&machine.settings.video, &machine.backgrounds);
        if self.camera.link.fx_sent.as_ref() != Some(&wanted) {
            self.configure_camera_fx(wanted, effects);
        }
    }

    fn configure_camera_fx(&mut self, config: FxConfig, effects: &mut Effects<'_>) {
        tracing::info!(
            mode = ?config.mode,
            strength = config.strength,
            "voice: camera background configured"
        );
        effects.push(Effect::CameraFx(CameraFxCommand::Configure(config.clone())));
        self.camera.link.fx_sent = Some(config);
    }

    /// The runtime reported the background effect unavailable: the preview says so under
    /// its Background row; a live camera with the preview closed gets a toast. Once per
    /// camera session (spec §5.5).
    pub(crate) fn camera_fx_unavailable(&mut self) {
        if self.camera.link.fx_noticed {
            return;
        }
        self.camera.link.fx_noticed = true;
        tracing::warn!("voice: the camera background effect is unavailable; fully blurred");
        if self.camera.is_on() && !self.camera.link.preview {
            self.camera.notice = Some(CameraNotice::BackgroundUnavailable);
        }
    }

    fn on_camera_action(
        &mut self,
        machine: &mut MachineVoice,
        action: &UserAction,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::Camera(action) => match action {
                CameraAction::Toggle => {
                    self.camera.notice = None;
                    if self.camera.is_on() {
                        self.end_camera(machine, true, effects);
                    } else if self
                        .camera_block(me, guilds, channels, CameraSurface::ControlBar)
                        .is_none()
                    {
                        self.turn_camera_on(machine, quality, effects);
                    }
                }
                CameraAction::OpenPreview => {
                    self.camera.notice = None;
                    self.camera.link.preview = true;
                    self.camera.link.preview_error = None;
                }
                CameraAction::ClosePreview => self.close_camera_preview(),
                CameraAction::TurnOn => {
                    self.camera.notice = None;
                    if !self.camera.is_on()
                        && self
                            .camera_block(me, guilds, channels, CameraSurface::VoicePanel)
                            .is_none()
                    {
                        self.turn_camera_on(machine, quality, effects);
                    }
                }
                CameraAction::TurnOff => {
                    if self.camera.is_on() {
                        self.end_camera(machine, true, effects);
                    }
                }
                CameraAction::SelectDevice(device) => {
                    machine
                        .settings
                        .apply(&VoiceSettingChange::VideoDevice(device.clone()));
                    self.camera.link.preview_error = None;
                }
                CameraAction::TurnOffDevice(connection_id) => {
                    if self.connection.connection_id() == Some(connection_id.as_str()) {
                        if self.camera.is_on() {
                            self.end_camera(machine, true, effects);
                        }
                    } else {
                        self.turn_off_device_camera(connection_id, me, effects);
                    }
                }
                CameraAction::TurnOffAllDevices => {
                    let own = self.connection.connection_id();
                    let others: Vec<String> = self
                        .states
                        .of_user(me)
                        .filter(|state| state.self_video)
                        .filter(|state| Some(state.connection_id.as_str()) != own)
                        .map(|state| state.connection_id.clone())
                        .collect();
                    for connection_id in others {
                        self.turn_off_device_camera(&connection_id, me, effects);
                    }
                }
                // The remote cameras' actions (Camera plan, Task 8).
                // Listing opens nothing (spec §7.2).
                CameraAction::ListDevices => effects.push(Effect::Camera(CameraCommand::List)),
                CameraAction::SetShown(_)
                | CameraAction::SetDisabledLocally { .. }
                | CameraAction::Focus(_)
                | CameraAction::Unfocus => {}
            },
            UserAction::SetVoiceSetting(
                VoiceSettingChange::VideoDevice(_) | VoiceSettingChange::CameraResolution(_),
            ) => self.camera.link.preview_error = None,
            UserAction::DismissVoiceError => self.camera.notice = None,
            UserAction::Shell(ShellAction::Window(WindowRequest::Hidden)) => {
                self.close_camera_preview();
            }
            _ => {}
        }
    }

    /// The preview's use of the capture ends.
    fn close_camera_preview(&mut self) {
        self.camera.link.preview = false;
        self.camera.link.preview_error = None;
    }

    /// "Turn off device camera": op 4 for another connection of this user, with its own
    /// switches and `self_video: false`, as the original's `updateConnectionProperty`.
    fn turn_off_device_camera(
        &self,
        connection_id: &str,
        me: Snowflake,
        effects: &mut Effects<'_>,
    ) {
        let Some(state) = self
            .states
            .by_connection(connection_id)
            .filter(|state| state.user_id == me)
        else {
            return;
        };
        let params = VoiceStateUpdateParams {
            guild_id: state.guild_id,
            channel_id: state.channel_id,
            self_mute: state.self_mute,
            self_deaf: state.self_deaf,
            self_video: false,
            self_stream: state.self_stream,
            viewer_stream_keys: state.viewer_stream_keys.clone().unwrap_or_default(),
            connection_id: Some(connection_id.to_owned()),
        };
        effects.push(Effect::SendGateway(params.into_envelope()));
    }

    /// The camera is turned on in the connection's channel: the capture opens (or the
    /// preview's is kept) and is published once it delivers.
    fn turn_camera_on(
        &mut self,
        machine: &MachineVoice,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        let Some(channel) = self.connection.target() else {
            return;
        };
        tracing::info!(
            device = %hashed(&self.camera_device(machine)),
            "voice: camera turned on"
        );
        self.camera.link.on = Some(TurnedOn {
            channel,
            publication: Publication::Waiting,
            confirmed: false,
            chimed: false,
            reconnect: None,
        });
        self.sync_camera_capture(machine, quality, false, effects);
        self.publish_camera_if_ready(machine, quality, effects);
    }

    /// Ends the camera being on, in the original's order: the capture stops (unless the
    /// preview holds it), op 4 says `self_video: false` (if it said `true`), the room
    /// unpublishes, and with `chime` the camera-off sound plays.
    pub(crate) fn end_camera(
        &mut self,
        machine: &MachineVoice,
        chime: bool,
        effects: &mut Effects<'_>,
    ) {
        let Some(on) = self.camera.link.on.take() else {
            return;
        };
        self.release_camera_capture(effects);
        self.sync_announced(machine, effects);
        if on.publication != Publication::Waiting {
            effects.push(Effect::Voice(VoiceCommand::UnpublishCamera));
        }
        if chime {
            effects.push(Effect::Audio(AudioCommand::PlayChime(Chime::CameraOff)));
        }
        tracing::info!("voice: camera turned off");
        self.camera.refresh();
    }

    /// The connection is closing (left, lost, failed, logged out): the camera's use ends
    /// and the capture stops before the room or the gateway is told; both go with the
    /// connection, so neither hears of the camera.
    pub(crate) fn camera_connection_closed(&mut self, effects: &mut Effects<'_>) {
        if self.camera.link.on.take().is_some() {
            tracing::info!("voice: camera off with the connection");
            self.release_camera_capture(effects);
            self.camera.refresh();
        }
    }

    /// Everything stops when the account logs out: the preview too.
    pub(crate) fn drop_own_camera(&mut self, effects: &mut Effects<'_>) {
        self.camera_connection_closed(effects);
        self.close_camera_preview();
        self.release_camera_capture(effects);
        self.camera.notice = None;
        self.camera.refresh();
    }

    /// Whether op 4 for a connection in `target` says `self_video: true`: the room
    /// confirmed the camera's publication there.
    pub(crate) fn camera_announced(&self, target: VoiceTarget) -> bool {
        self.camera.link.on.as_ref().is_some_and(|on| {
            on.channel == target
                && matches!(
                    on.publication,
                    Publication::Published { .. } | Publication::Asked { again: true, .. }
                )
        })
    }

    /// The camera to open: the stored one, or the system's when the stored one is not
    /// among those listed (spec §16 D6: the stored choice is kept).
    fn camera_device(&self, machine: &MachineVoice) -> DeviceId {
        let stored = &machine.settings.video_device;
        let devices = &machine.camera_devices;
        if stored.is_system_default()
            || devices.is_empty()
            || devices.iter().any(|device| device.id == *stored)
        {
            stored.clone()
        } else {
            DeviceId::system_default()
        }
    }

    /// The device the camera's capture holds (open or opening), the system default as the
    /// first device listed: what may not be streamed (Capture card spec §3).
    pub(crate) fn camera_capture_device(&self, machine: &MachineVoice) -> Option<DeviceId> {
        let device = match &self.camera.link.capture {
            Capture::Closed => return None,
            Capture::Opening { device, .. } | Capture::Open { device, .. } => device,
        };
        if device.is_system_default() {
            machine.camera_devices.first().map(|first| first.id.clone())
        } else {
            Some(device.clone())
        }
    }

    /// Whether `device`, as the camera would open it, is the one a share streams or the
    /// share picker previews.
    fn camera_device_streamed(&self, machine: &MachineVoice, device: &DeviceId) -> bool {
        if device.is_system_default() {
            machine
                .camera_devices
                .first()
                .is_some_and(|first| self.device_in_share_use(&first.id))
        } else {
            self.device_in_share_use(device)
        }
    }

    /// The camera's device is being streamed: nothing is opened, the preview says so, and
    /// a camera that was being turned on ends with the toast (Capture card spec §3).
    fn refuse_streamed_camera(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        tracing::info!("voice: the camera's device is being streamed; not opened");
        let preview = self.camera.link.preview;
        if preview {
            self.camera.link.preview_error = Some(CameraFailure::StreamedDevice);
        }
        if self.camera.is_on() {
            self.end_camera(machine, false, effects);
            if !preview {
                self.camera.notice = Some(CameraNotice::DeviceStreamed);
            }
        }
        self.release_camera_capture(effects);
    }

    /// Stops the capture when nothing uses it any more.
    fn release_camera_capture(&mut self, effects: &mut Effects<'_>) {
        if !self.camera.in_use() && self.camera.link.capture != Capture::Closed {
            effects.push(Effect::Camera(CameraCommand::Stop));
            self.camera.link.capture = Capture::Closed;
            self.camera.link.stall = None;
        }
    }

    /// Opens the capture when something uses it and closes it when nothing does; with
    /// `reconfigure` (the device or the quality was chosen) restarts it when it runs on
    /// another device or mode.
    fn sync_camera_capture(
        &mut self,
        machine: &MachineVoice,
        quality: QualityEntitlement,
        reconfigure: bool,
        effects: &mut Effects<'_>,
    ) {
        if !self.camera.in_use() {
            self.release_camera_capture(effects);
            return;
        }
        let device = self.camera_device(machine);
        if self.camera_device_streamed(machine, &device) {
            self.refuse_streamed_camera(machine, effects);
            return;
        }
        let target = params::target(machine.settings.video.camera_resolution, quality);
        let running = match &self.camera.link.capture {
            Capture::Closed => None,
            Capture::Opening {
                device: current,
                target: asked,
                ..
            }
            | Capture::Open {
                device: current,
                target: asked,
                ..
            } => Some((current.clone(), *asked)),
        };
        let restart = match running {
            None => None,
            Some(running) if reconfigure && running != (device.clone(), target) => {
                effects.push(Effect::Camera(CameraCommand::Stop));
                Some(effects.schedule(CAPTURE_RESTART_TIMEOUT))
            }
            Some(_) => return,
        };
        tracing::info!(
            device = %hashed(&device),
            width = target.width,
            height = target.height,
            fps = target.fps,
            restart = restart.is_some(),
            "voice: camera capture starts"
        );
        // The effect first: no frame of the new capture may take the raw path when a
        // background is chosen (camera backgrounds spec §8.2).
        self.configure_camera_fx(
            FxConfig::of(&machine.settings.video, &machine.backgrounds),
            effects,
        );
        effects.push(Effect::Camera(CameraCommand::Start {
            device: device.clone(),
            target,
        }));
        self.camera.link.capture = Capture::Opening {
            device,
            target,
            restart,
        };
        self.camera.link.stall = None;
    }

    /// Publishes the camera once it is on, the capture delivers and the connection is in
    /// the camera's room.
    fn publish_camera_if_ready(
        &mut self,
        machine: &MachineVoice,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        let Capture::Open {
            width, height, fps, ..
        } = self.camera.link.capture
        else {
            return;
        };
        let Some(on) = &self.camera.link.on else {
            return;
        };
        let in_room = matches!(
            &self.connection,
            VoiceConnection::Connected { target, .. } if *target == on.channel
        );
        if on.publication != Publication::Waiting || !in_room {
            return;
        }
        let codec = params::codec(
            machine.settings.video.preferred_video_codec,
            self.streams.codecs.as_ref(),
        );
        let encode = params::encode(
            machine.settings.video.camera_resolution,
            quality,
            codec,
            width,
            height,
            fps,
        );
        let id = CameraId(self.camera.link.last_id.0.wrapping_add(1));
        self.camera.link.last_id = id;
        tracing::info!(
            ?codec,
            width = encode.width,
            height = encode.height,
            fps = encode.fps,
            max_bitrate = encode.max_bitrate,
            "voice: camera publishes"
        );
        effects.push(Effect::Voice(VoiceCommand::PublishCamera {
            id,
            codec,
            encode: encode.clone(),
        }));
        let since = effects.schedule(PUBLISH_TIMEOUT);
        if let Some(on) = &mut self.camera.link.on {
            on.publication = Publication::Asked {
                id,
                codec,
                encode,
                since,
                again: false,
            };
        }
    }

    fn on_camera_event(
        &mut self,
        machine: &MachineVoice,
        event: &CameraEvent,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        match event {
            // Taken by `reduce_own_camera`, into the machine.
            CameraEvent::Devices(_) => {}
            CameraEvent::Started { width, height, fps } => {
                let (device, target) = match &self.camera.link.capture {
                    Capture::Closed => return,
                    Capture::Opening { device, target, .. }
                    | Capture::Open { device, target, .. } => (device.clone(), *target),
                };
                tracing::info!(width, height, fps, "voice: camera capture delivers");
                self.camera.link.capture = Capture::Open {
                    device,
                    target,
                    width: *width,
                    height: *height,
                    fps: *fps,
                };
                self.camera.link.stall = None;
                self.refresh_camera_encoding(machine, quality, effects);
            }
            CameraEvent::Stalled => {
                if self.camera.capture_open() {
                    tracing::warn!("voice: camera capture stalled");
                    self.camera.link.stall = Some(effects.schedule(STALL_GRACE));
                }
            }
            CameraEvent::Resumed => self.camera.link.stall = None,
            CameraEvent::Ended { reason } => {
                tracing::warn!(?reason, "voice: camera capture ended");
                self.camera_lost(machine, effects);
            }
            CameraEvent::Failed(failure) => self.camera_failed(machine, failure, effects),
        }
    }

    /// Gives a published camera the encoding of the frames the capture now delivers, if it
    /// changed. A new frame rate or size applies at once (`UpdateCameraEncoding`); a new
    /// maximum bitrate or new layers, which the room's sender cannot take while published,
    /// publish the camera anew (`UnpublishCamera`, `PublishCamera`), as the original
    /// unpublishes and republishes on a change of preset (`VoiceSettingsCommands.ts:19,75`,
    /// #997); op 4 keeps saying `self_video: true` meanwhile, and no chime plays.
    fn refresh_camera_encoding(
        &mut self,
        machine: &MachineVoice,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        let Capture::Open {
            width, height, fps, ..
        } = self.camera.link.capture
        else {
            return;
        };
        let resolution = machine.settings.video.camera_resolution;
        let Some(on) = &mut self.camera.link.on else {
            return;
        };
        let published = matches!(on.publication, Publication::Published { .. });
        let mut republish = false;
        if let Publication::Asked { codec, encode, .. }
        | Publication::Published { codec, encode, .. } = &mut on.publication
        {
            let wanted = params::encode(resolution, quality, *codec, width, height, fps);
            if *encode != wanted {
                republish = published
                    && (encode.max_bitrate != wanted.max_bitrate || encode.layers != wanted.layers);
                if !republish {
                    encode.clone_from(&wanted);
                    effects.push(Effect::Voice(VoiceCommand::UpdateCameraEncoding(wanted)));
                }
            }
        }
        if republish {
            tracing::info!("voice: the camera publishes anew for its new bitrate and layers");
            effects.push(Effect::Voice(VoiceCommand::UnpublishCamera));
            on.publication = Publication::Waiting;
            self.publish_camera_if_ready(machine, quality, effects);
            if let Some(TurnedOn {
                publication: Publication::Asked { again, .. },
                ..
            }) = &mut self.camera.link.on
            {
                *again = true;
            }
        }
    }

    /// The device was unplugged or stalled: everything that used it ends, with the sound
    /// and the toast.
    fn camera_lost(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        if !self.camera.capture_open() {
            return;
        }
        effects.push(Effect::Camera(CameraCommand::Stop));
        self.camera.link.capture = Capture::Closed;
        self.camera.link.stall = None;
        self.close_camera_preview();
        self.end_camera(machine, false, effects);
        effects.push(Effect::Audio(AudioCommand::PlayChime(Chime::CameraOff)));
        self.camera.notice = Some(CameraNotice::Disconnected);
    }

    /// The capture could not start or broke: the device is closed, the preview shows why
    /// (or closes for the permission modal), and a camera that was on ends with its notice.
    fn camera_failed(
        &mut self,
        machine: &MachineVoice,
        failure: &CameraFailure,
        effects: &mut Effects<'_>,
    ) {
        if *failure == CameraFailure::Unsupported {
            self.camera.link.unsupported = true;
        }
        if !self.camera.capture_open() {
            return;
        }
        tracing::warn!(?failure, "voice: the camera capture failed");
        effects.push(Effect::Camera(CameraCommand::Stop));
        self.camera.link.capture = Capture::Closed;
        self.camera.link.stall = None;
        let preview = self.camera.link.preview;
        let was_on = self.camera.is_on();
        if preview {
            if *failure == CameraFailure::NotAllowed {
                self.close_camera_preview();
            } else {
                self.camera.link.preview_error = Some(failure.clone());
            }
        }
        let notice = match failure {
            CameraFailure::NotAllowed => Some(CameraNotice::PermissionRequired),
            _ if preview => None,
            CameraFailure::Busy if was_on => Some(CameraNotice::InUse),
            _ if was_on => Some(CameraNotice::EnableFailed),
            _ => None,
        };
        self.end_camera(machine, was_on, effects);
        if notice.is_some() {
            self.camera.notice = notice;
        }
    }

    fn on_camera_room(
        &mut self,
        machine: &MachineVoice,
        event: &VoiceEvent,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        match event {
            VoiceEvent::LocalTrackPublished {
                sid,
                publication: LocalPublication::Camera(id),
                ..
            } => self.on_camera_published(machine, *id, sid, effects),
            VoiceEvent::LocalTrackUnpublished { sid } => {
                let reconnecting = matches!(self.connection, VoiceConnection::Reconnecting { .. });
                let Some(on) = &mut self.camera.link.on else {
                    return;
                };
                if !matches!(&on.publication, Publication::Published { sid: own, .. } if own == sid)
                {
                    return;
                }
                if reconnecting {
                    tracing::info!("voice: the room lost the camera while reconnecting");
                    on.publication = Publication::Lost;
                } else {
                    tracing::warn!("voice: the room dropped the camera");
                    self.end_camera(machine, true, effects);
                    self.camera.notice = Some(CameraNotice::EnableFailed);
                }
            }
            VoiceEvent::Reconnecting => {
                if self.camera.is_on() {
                    let timer = effects.schedule(RECONNECT_TIMEOUT);
                    if let Some(on) = &mut self.camera.link.on {
                        on.reconnect = Some(timer);
                    }
                }
            }
            VoiceEvent::Reconnected => {
                let Some(on) = &mut self.camera.link.on else {
                    return;
                };
                on.reconnect = None;
                match on.publication {
                    Publication::Lost => {
                        on.publication = Publication::Waiting;
                        self.publish_camera_if_ready(machine, quality, effects);
                    }
                    // The room kept it: the gateway hears it again all the same (row 50).
                    Publication::Published { .. } => {
                        if let Some(target) = self.connection.target()
                            && self.connection.connection_id().is_some()
                        {
                            let announced = self.announced(machine, target);
                            self.send_announced(target, announced, effects);
                        }
                    }
                    Publication::Waiting | Publication::Asked { .. } => {}
                }
            }
            _ => {}
        }
    }

    /// The room confirmed a camera publication: the running camera's goes live (op 4, then
    /// the chime on its first publication); a late one of an ended camera is not taken.
    fn on_camera_published(
        &mut self,
        machine: &MachineVoice,
        id: CameraId,
        sid: &str,
        effects: &mut Effects<'_>,
    ) {
        let Some(on) = &mut self.camera.link.on else {
            tracing::debug!(
                ?id,
                "voice: ignored the publication of a camera that is off"
            );
            return;
        };
        let asked = match &on.publication {
            Publication::Asked {
                id: asked,
                codec,
                encode,
                ..
            } if *asked == id => Some((*codec, encode.clone())),
            _ => None,
        };
        if let Some((codec, encode)) = asked {
            on.publication = Publication::Published {
                id,
                sid: sid.to_owned(),
                codec,
                encode,
            };
        } else {
            // The room published it again by itself (a reconnect): it takes the new id.
            if let Publication::Published {
                id: published,
                sid: current,
                ..
            } = &mut on.publication
                && *published == id
            {
                sid.clone_into(current);
            } else {
                tracing::debug!(?id, "voice: ignored the publication of an earlier camera");
            }
            return;
        }
        let chime = !on.chimed;
        on.chimed = true;
        tracing::info!("voice: camera published");
        self.sync_announced(machine, effects);
        if chime {
            effects.push(Effect::Audio(AudioCommand::PlayChime(Chime::CameraOn)));
        }
    }

    fn on_camera_timer(&mut self, machine: &MachineVoice, id: TimerId, effects: &mut Effects<'_>) {
        let link = &self.camera.link;
        if matches!(link.capture, Capture::Opening { restart: Some(timer), .. } if timer == id) {
            tracing::warn!("voice: the camera capture did not come back");
            self.camera_failed(
                machine,
                &CameraFailure::Other("the camera did not start again".to_owned()),
                effects,
            );
        } else if link.stall == Some(id) {
            tracing::warn!("voice: the camera capture stayed stalled");
            self.camera_lost(machine, effects);
        } else if let Some(on) = &link.on {
            if matches!(on.publication, Publication::Asked { since, .. } if since == id) {
                tracing::warn!("voice: the room did not publish the camera");
                self.end_camera(machine, true, effects);
                self.camera.notice = Some(CameraNotice::EnableFailed);
            } else if on.reconnect == Some(id)
                && matches!(self.connection, VoiceConnection::Reconnecting { .. })
            {
                tracing::info!("voice: the camera's room did not come back");
                self.end_camera(machine, false, effects);
            }
        }
    }

    /// The gateway's word on this connection's `self_video`: once it accepted the camera, a
    /// `false` means it took it away (STREAM was lost on the server).
    fn on_own_video_state(
        &mut self,
        machine: &MachineVoice,
        state: &VoiceState,
        me: Snowflake,
        effects: &mut Effects<'_>,
    ) {
        if state.user_id != me
            || self.connection.connection_id() != Some(state.connection_id.as_str())
        {
            return;
        }
        let Some(on) = &mut self.camera.link.on else {
            return;
        };
        if !matches!(on.publication, Publication::Published { .. }) {
            return;
        }
        if state.self_video {
            on.confirmed = true;
        } else if on.confirmed {
            tracing::info!("voice: the gateway ended the camera");
            self.end_camera(machine, false, effects);
        }
    }

    /// Ends the camera when the connection is no longer in its room, or STREAM is gone there.
    fn enforce_camera(
        &mut self,
        machine: &MachineVoice,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        let Some(on) = &self.camera.link.on else {
            return;
        };
        let channel = on.channel;
        let in_room = match &self.connection {
            VoiceConnection::Connected { target, .. }
            | VoiceConnection::Reconnecting { target, .. } => *target == channel,
            _ => false,
        };
        if !in_room || !camera_allowed(channel, me, guilds, channels) {
            tracing::info!(
                in_room,
                "voice: the camera ends with its room or permission"
            );
            self.end_camera(machine, false, effects);
        }
    }
}

//! The camera (Camera spec §5.3): this client's own camera, the remote cameras it receives,
//! and the ports to the capture backend.
//!
//! One state value, [`Voice::camera`](crate::voice::Voice::camera). The capture backend is
//! told through [`Effect::Camera`](crate::Effect::Camera) and answers with
//! [`CoreEvent::Camera`](crate::CoreEvent::Camera); the room through the camera's
//! `VoiceCommand`s. Camera plan Task 5 lands the ports and this skeleton; Task 7 builds the
//! own camera's machine ([`own`], spec §6.1) with its capture and encoding parameters
//! ([`params`]) and the rules for turning it on ([`limits`]); Task 8 the remote cameras
//! (spec §9, §10.2) in [`remote`]; Task 17 the rule that something on screen shows an open
//! capture, [`indication`] (spec §13.3). Camera backgrounds (their own spec and plan, #993):
//! the gallery's rules and the ports to the effect, in [`backgrounds`].

pub mod backgrounds;
pub mod limits;
pub mod own;
pub mod params;
pub mod ports;
pub mod remote;

pub use ports::{
    CameraAction, CameraCommand, CameraDeviceInfo, CameraEncode, CameraEnd, CameraEvent,
    CameraFailure, CameraId, CameraLayers, CameraTarget, ConnectionRef, LocalPublication,
    device_hash,
};
pub use remote::{
    CAMERA_FRAME_TIMEOUT, CAMERA_UNSUBSCRIBE_GRACE, CameraVideoKey, FocusDefault, RemoteCameras,
    TileCamera, focus_default, has_live_camera, non_video_filter, tile_camera,
};

pub use limits::{CameraButton, CameraButtonState, CameraDisabled, CameraSurface, camera_button};
pub use own::{CameraNotice, NoticeView, OwnCamera, OwnCapture};

use crate::App;
use crate::effect::Effects;
use crate::event::CoreEvent;
use crate::machine::MachineVoice;
use crate::voice::Voice;

/// The camera part of the voice store. The cameras the backend lists are the machine's
/// ([`MachineVoice::camera_devices`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CameraState {
    /// This client's own camera.
    pub own: OwnCamera,
    /// Which remote cameras are received and which are disabled locally.
    pub remote: RemoteCameras,
    /// What the user is told about the own camera (spec §11), until
    /// [`UserAction::DismissVoiceError`](crate::UserAction::DismissVoiceError).
    pub notice: Option<CameraNotice>,
    /// What the own camera's machine keeps besides [`Self::own`].
    pub(crate) link: own::OwnLink,
}

impl Voice {
    /// The remote cameras' reducer, after the connection and the live room took the event
    /// in; the own camera's is [`Voice::reduce_own_camera`] (in [`own`]). The camera
    /// settings go through
    /// [`UserAction::SetVoiceSetting`](crate::UserAction::SetVoiceSetting) like the others.
    pub(crate) fn reduce_camera(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        effects: &mut Effects<'_>,
    ) {
        self.reduce_remote_cameras(machine, event, effects);
    }
}

/// What shows the user that the camera's capture is open (spec §13.3). The UI's goldens
/// show each of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Indication {
    /// The "Camera preview" modal (or the settings' camera test) with the picture.
    PreviewModal,
    /// The call view: the control bar's camera button in its on look, and the own tile
    /// ("Camera hidden" still says so).
    ControlBarAndTile,
    /// Away from the call view: the voice panel's camera button in its on look.
    VoicePanel,
    /// The window is hidden: the tray's "Turn off camera" row and the tooltip's
    /// " - Camera on" ([`crate::shell::tray`]).
    Tray,
}

/// Where the open capture is shown, given whether the window is on screen and whether it
/// shows the call view; `None` exactly while the capture is closed (spec §13.3). Never
/// `None` while the capture is open.
///
/// The tray answers only for a hidden window and a tray that is there and shows the camera.
/// Without a tray a hidden window is revealed by the window rule (`D/DesktopTray.ts:594-600`,
/// [`crate::shell::window`]) and a minimised one stays in the taskbar, so the window's own
/// indication answers there. A hidden window closes the preview (spec §16 D10), so the
/// preview answers only while the window is shown.
#[must_use]
pub fn indication(app: &App, window_shown: bool, call_view_shown: bool) -> Option<Indication> {
    let camera = &app.voice.camera;
    if !camera.capture_open() {
        return None;
    }
    if !window_shown && tray_shows_camera(app) {
        return Some(Indication::Tray);
    }
    Some(if camera.preview_open() {
        Indication::PreviewModal
    } else if call_view_shown {
        Indication::ControlBarAndTile
    } else {
        Indication::VoicePanel
    })
}

/// A tray is there and its menu has "Turn off camera".
fn tray_shows_camera(app: &App) -> bool {
    use crate::shell::{TrayAction, TrayAvailability, TrayItem};
    app.machine.shell.tray == Some(TrayAvailability::Available)
        && crate::shell::tray::tray_model(&crate::client::ClientView::solo(app)).is_some_and(
            |model| {
                model.menu.iter().any(|item| {
                    matches!(
                        item,
                        TrayItem::Action {
                            action: TrayAction::TurnOffCamera,
                            ..
                        }
                    )
                })
            },
        )
}

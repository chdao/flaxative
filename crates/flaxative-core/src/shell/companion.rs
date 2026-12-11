//! Companion apps (Desktop shell spec §11): what a control op of the local status API does,
//! and what the Companion apps section of the settings shows beyond the original's switch
//! and URL (`feat/user/components/modals/tabs/DesktopStatusApiSection.tsx`).
//!
//! Control is new (spec §18 Q7): off by default, behind
//! [`ShellSettings::status_api_control`](super::ShellSettings::status_api_control), and an
//! op only ever becomes one of the actions the tray menu uses (`ToggleSelfMute`,
//! `ToggleSelfDeaf`, `LeaveVoice`). The `flaxative-status-api` crate parses the ops and the
//! runtime hands each one to [`companion_action`], then applies the action it returns.

use flaxative_i18n::{msg, tf};

use crate::app::App;
use crate::event::UserAction;
use crate::voice::VoiceConnection;

/// The label of the control switch (a new string, spec §11).
pub const CONTROL_SWITCH: &str = msg!("Let companion apps control your voice");

/// A control op a companion app sent over the status API's WebSocket (spec §11:
/// `set_mute`, `set_deaf`, `toggle_mute`, `toggle_deaf`, `disconnect`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompanionOp {
    /// `{"op":"set_mute","value":bool}`.
    SetMute(bool),
    /// `{"op":"set_deaf","value":bool}`.
    SetDeaf(bool),
    /// `{"op":"toggle_mute"}`.
    ToggleMute,
    /// `{"op":"toggle_deaf"}`.
    ToggleDeaf,
    /// `{"op":"disconnect"}`.
    Disconnect,
}

/// The action `op` stands for, or `None` when it is ignored: control is off (or the
/// settings are not loaded yet), the switch already is as asked, or there is no voice
/// connection to leave.
///
/// `SetMute(true)` while deafened does nothing (deafened is muted); `SetMute(false)` while
/// deafened undeafens too, as the mute button does.
#[must_use]
pub fn companion_action(app: &App, op: CompanionOp) -> Option<UserAction> {
    if !app.machine.settings.as_ref()?.shell.status_api_control {
        return None;
    }
    let local = app.machine.voice.local;
    match op {
        CompanionOp::ToggleMute => Some(UserAction::ToggleSelfMute),
        CompanionOp::ToggleDeaf => Some(UserAction::ToggleSelfDeaf),
        CompanionOp::SetMute(mute) => {
            (mute != local.self_mute).then_some(UserAction::ToggleSelfMute)
        }
        CompanionOp::SetDeaf(deaf) => {
            (deaf != local.self_deaf).then_some(UserAction::ToggleSelfDeaf)
        }
        CompanionOp::Disconnect => (!matches!(app.voice.connection, VoiceConnection::Idle))
            .then_some(UserAction::LeaveVoice),
    }
}

/// "The status API can't start because another program is using port {port}."
/// (`DesktopStatusApiSection.tsx`, `PORT_IN_USE_DESCRIPTOR`).
#[must_use]
pub fn port_warning(port: u16) -> String {
    tf!(
        "The status API can't start because another program is using port {port}.",
        port = port
    )
}

/// What the Companion apps section shows of the status API's state. The connection URL and
/// its token are the UI's (`flaxative-ui`'s `companion_apps` model); none of it is here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompanionSection {
    /// "Enable local status API".
    pub enabled: bool,
    /// [`CONTROL_SWITCH`].
    pub control: bool,
    /// [`port_warning`], while the API is on and another program holds its port; the
    /// original shows it only while the API is on.
    pub port_warning: Option<String>,
}

/// The Companion apps section; `None` until the local settings are loaded.
#[must_use]
pub fn companion_section(app: &App) -> Option<CompanionSection> {
    let settings = app.machine.settings.as_ref()?;
    let enabled = settings.status_api.enabled;
    Some(CompanionSection {
        enabled,
        control: settings.shell.status_api_control,
        port_warning: app
            .machine
            .shell
            .status_api_port_in_use
            .filter(|_| enabled)
            .map(port_warning),
    })
}

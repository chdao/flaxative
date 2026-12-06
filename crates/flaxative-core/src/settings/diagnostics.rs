//! "Copy voice diagnostics" (#1226; Settings spec §12, row 70): in developer mode the
//! user-area popout's row (`UserAreaPopout.tsx:619-631`) copies the text `--debug-info`
//! prints. Only the runtime can gather it (the GPUs, the capture back ends, the cameras, the
//! codecs, FFmpeg, the paths), so the press emits
//! [`SettingsCommand::CollectDiagnostics`](super::SettingsCommand::CollectDiagnostics) and
//! the runtime answers [`ApiResult::DiagnosticsCollected`]; the text then goes to the
//! clipboard as it is, with the "Copied to clipboard" toast.
//!
//! The original copies its "stats for nerds" JSON (`VoiceDiagnosticsCommands.ts`); this
//! client has no such snapshot and copies the `--debug-info` report instead (spec §12), so
//! its toast is the plain copy's, not "Copied stats JSON to clipboard".
//!
//! The text names this machine's folders (and so the user's account on it) and its
//! cameras, exactly as `--debug-info` prints them: [`DiagnosticsText`]'s `Debug` is its name
//! only, so it never reaches a log.

use std::fmt;

use crate::chat::ClipboardWrite;
use crate::effect::{Effect, Effects};
use crate::event::{ApiResult, CoreEvent, UserAction};

use super::{SettingsAction, SettingsCommand};

/// The toast after the copy (`TextCopyCommands.copy`, as "Copy build info").
pub const COPIED: &str = crate::admin::invites::COPIED_TO_CLIPBOARD;

/// The `--debug-info` text the runtime gathered. Its `Debug` is its name only.
#[derive(Clone, PartialEq, Eq)]
pub struct DiagnosticsText(String);

impl DiagnosticsText {
    /// Wraps the report.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The report, for the clipboard.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for DiagnosticsText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DiagnosticsText(..)")
    }
}

/// Whether a collection is on its way, in
/// [`UserSettingsState::diagnostics`](super::UserSettingsState::diagnostics).
#[derive(Clone, Debug, Default)]
pub struct DiagnosticsState {
    collecting: bool,
}

impl DiagnosticsState {
    /// The runtime is gathering the text: a press asks nothing more.
    #[must_use]
    pub fn collecting(&self) -> bool {
        self.collecting
    }
}

/// The row's press and the runtime's answer.
pub(crate) fn reduce(
    state: &mut DiagnosticsState,
    event: &CoreEvent,
    developer_mode: bool,
    toast: &mut Option<String>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(UserAction::Settings(SettingsAction::CopyVoiceDiagnostics)) => {
            // The row is drawn in developer mode only (`UserAreaPopout.tsx:603`).
            if developer_mode && !state.collecting {
                state.collecting = true;
                effects.push(Effect::Settings(SettingsCommand::CollectDiagnostics));
            }
        }
        CoreEvent::Api(ApiResult::DiagnosticsCollected(text)) => {
            // An answer nobody asked for is not put on the clipboard.
            if !std::mem::take(&mut state.collecting) {
                return;
            }
            if let Some(text) = text {
                effects.push(Effect::Clipboard(ClipboardWrite::Text(text.0.clone())));
                *toast = Some(COPIED.to_owned());
            }
        }
        _ => {}
    }
}

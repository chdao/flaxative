//! The updater's modals (Text chat 73, update §4.5, §5.3, §6.2), drawn as the original's
//! `ConfirmModal`s (`UpdaterModalCommands.tsx`) with the standard [`modal`] card. Which one
//! is open is the store's (`App::update`), so the shell keeps nothing of its own:
//!
//! - [`ModalKind::ConfirmRestart`]: the update button clicked on a downloaded update during
//!   a call or a stream of the user's own (`confirm_restart`). "Restart" installs and
//!   restarts, and the restart joins the call again (#784) but not a screen share, which
//!   the text says when the user shares; "Later", the X, the backdrop and Escape keep the
//!   update ready.
//! - [`ModalKind::Error`]: the update button clicked on a failure the user started
//!   (`error_open`): "Couldn't check for updates" or "Couldn't download the update", with
//!   "Try again" (the button again) and, when the release has a page, "Download manually".
//! - [`ModalKind::Downloaded`]: a manual install's download landed in Downloads
//!   (`manual_result`): "{product} {version} is downloaded", why it is not installed in
//!   place, where the file is, "Show in folder" and "What's new".
//!
//! Texts come from `UpdaterModalCommands.tsx` where it has them; the rest from update §4.5
//! and §5.3.

use flaxative_core::App;
use flaxative_core::selectors::{is_streaming, voice_status};
use flaxative_core::update::{
    InstallCapability, ManualReason, UpdateAction, UpdateError, UpdatePhase, UpdateStatus,
};
use flaxative_core::voice::stream::GoLive;
use flaxative_i18n::{msg, t, tf};
use iced::Pixels;
use iced::widget::{column, text};

use crate::Element;
use crate::app::TITLE as PRODUCT;
use crate::theme::palette;
use crate::widgets::{button, modal};

/// Which of the updater's modals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalKind {
    ConfirmRestart,
    Error,
    Downloaded,
}

/// A button of the modal's footer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModalButton {
    pub label: String,
    pub action: UpdateAction,
    /// The brand-coloured main action (the last button).
    pub primary: bool,
}

/// What an updater modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateModal {
    pub kind: ModalKind,
    pub title: String,
    /// The description, paragraphs separated by a blank line.
    pub text: String,
    /// Where the downloaded file is, shown under the text.
    pub path: Option<String>,
    /// The footer, left to right.
    pub buttons: Vec<ModalButton>,
    /// What the X, the backdrop and Escape send.
    pub close: UpdateAction,
}

/// `UPDATE_CHECK_FAILED_BODY_DESCRIPTOR`.
fn check_failed_body() -> String {
    tf!(
        msg!(
            "{productName} could not reach the update service. Check your connection and try \
             again."
        ),
        productName = PRODUCT
    )
}

/// `DESKTOP_UPDATE_DOWNLOAD_FAILED_BODY_DESCRIPTOR`, without "desktop".
const DOWNLOAD_FAILED_BODY: &str = msg!(
    "The update could not be downloaded. Try again from the update button when your \
     connection is stable."
);

/// The modal the store has open, if any; the restart confirmation first, then the manual
/// download, then the error.
#[must_use]
pub fn model(app: &App) -> Option<UpdateModal> {
    let state = &app.machine.update;
    if state.confirm_restart {
        return confirm_restart(app);
    }
    if let Some(result) = &state.manual_result {
        return downloaded(app, result.path_display.clone());
    }
    if state.error_open {
        return error(app);
    }
    None
}

/// A footer button; `label` is source text, kept translated.
fn action(label: &'static str, action: UpdateAction, primary: bool) -> ModalButton {
    ModalButton {
        label: t(label).to_owned(),
        action,
        primary,
    }
}

/// "Restart to update?" (update §4.5). Also while a newer release downloads to replace the
/// ready one (#740): that is the version installed.
fn confirm_restart(app: &App) -> Option<UpdateModal> {
    let release = match &app.machine.update.status {
        UpdateStatus::Ready { release, .. } => release,
        UpdateStatus::Downloading { release, .. } if app.machine.update.staged().is_some() => {
            release
        }
        _ => return None,
    };
    let channel = voice_status(app)
        .and_then(|status| status.channel)
        .and_then(|channel| channel.channel_name)
        .unwrap_or_else(|| t(msg!("the call")).to_owned());
    let mut text = tf!(
        msg!("{productName} restarts on {version} and puts you back in {channel}."),
        productName = PRODUCT,
        version = release.version.to_string(),
        channel = channel
    );
    // The restart joins the call again, never the share: that needs the picker and the
    // user's consent again (#784).
    if sharing(app) {
        text.push_str("\n\n");
        text.push_str(t(msg!(
            "Your screen share stops and does not come back by itself: share again after the \
             restart."
        )));
    }
    Some(UpdateModal {
        kind: ModalKind::ConfirmRestart,
        title: t(msg!("Restart to update?")).to_owned(),
        text,
        path: None,
        buttons: vec![
            action(msg!("Later"), UpdateAction::CancelRestart, false),
            action(msg!("Restart"), UpdateAction::ConfirmRestart, true),
        ],
        close: UpdateAction::CancelRestart,
    })
}

/// The user shares their screen, or is starting to.
fn sharing(app: &App) -> bool {
    matches!(
        app.voice.streams.outgoing,
        GoLive::Starting { .. } | GoLive::Live { .. }
    ) || app
        .session
        .user()
        .is_some_and(|me| is_streaming(app, me.id))
}

/// The failure of a user-started check, download or install.
fn error(app: &App) -> Option<UpdateModal> {
    let UpdateStatus::Failed {
        error,
        during,
        release,
        user_started: true,
    } = &app.machine.update.status
    else {
        return None;
    };
    let (title, body) = match during {
        UpdatePhase::Check => (msg!("Couldn't check for updates"), check_failed_body()),
        UpdatePhase::Download => (
            msg!("Couldn't download the update"),
            t(DOWNLOAD_FAILED_BODY).to_owned(),
        ),
        UpdatePhase::Apply => (
            msg!("Couldn't install the update"),
            tf!(
                msg!(
                    "{productName} could not install the update. Try again from the update \
                     button."
                ),
                productName = PRODUCT
            ),
        ),
    };
    let detail = match error {
        UpdateError::Verify => t(msg!(
            "The download did not match the release and was deleted."
        ))
        .to_owned(),
        // Never shown by the store (another copy of the app is updating); worded anyway.
        UpdateError::Busy => tf!(
            msg!("Another {productName} window is installing the update."),
            productName = PRODUCT
        ),
        UpdateError::Feed(detail) | UpdateError::Download(detail) | UpdateError::Apply(detail) => {
            detail.trim().to_owned()
        }
    };
    let text = if detail.is_empty() {
        body
    } else {
        format!("{body}\n\n{}", sentence(&detail))
    };
    let mut buttons = Vec::new();
    if release
        .as_ref()
        .is_some_and(|release| release.notes_url.is_some())
    {
        buttons.push(action(
            msg!("Download manually"),
            UpdateAction::OpenNotes,
            false,
        ));
    }
    buttons.push(action(msg!("Try again"), UpdateAction::ButtonClicked, true));
    Some(UpdateModal {
        kind: ModalKind::Error,
        title: t(title).to_owned(),
        text,
        path: None,
        buttons,
        close: UpdateAction::DismissError,
    })
}

/// `detail` with a capital and a full stop.
fn sentence(detail: &str) -> String {
    if detail.is_empty() {
        return String::new();
    }
    let mut chars = detail.chars();
    let mut out: String = chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// A manual install's download, done.
fn downloaded(app: &App, path: String) -> Option<UpdateModal> {
    let (release, install) = match &app.machine.update.status {
        UpdateStatus::Available { release, install } | UpdateStatus::Ready { release, install } => {
            (release, *install)
        }
        _ => return None,
    };
    let why = match install {
        InstallCapability::Manual(ManualReason::PackageFormatChanged) => {
            tf!(
                msg!(
                    "Run the installer once to install {productName}; after that it updates itself."
                ),
                productName = PRODUCT
            )
        }
        InstallCapability::Manual(ManualReason::BelowMinimumVersion) => tf!(
            msg!(
                "This version of {productName} is too old to update itself. Install the new \
                 version from the downloaded file."
            ),
            productName = PRODUCT
        ),
        InstallCapability::Manual(ManualReason::ReadOnlyLocation) => tf!(
            msg!(
                "{productName} can't replace itself where it is. Replace it with the downloaded \
                 file."
            ),
            productName = PRODUCT
        ),
        InstallCapability::Manual(ManualReason::NotAnAppImage) => tf!(
            msg!(
                "This copy of {productName} was not started from an AppImage, so it can't \
                 update itself. Use the downloaded AppImage instead."
            ),
            productName = PRODUCT
        ),
        InstallCapability::Manual(ManualReason::UnknownKind | ManualReason::Unsupported)
        | InstallCapability::Restart => {
            tf!(
                msg!("Install it from the downloaded file to update {productName}."),
                productName = PRODUCT
            )
        }
    };
    let mut buttons = Vec::new();
    if release.notes_url.is_some() {
        buttons.push(action(msg!("What's new"), UpdateAction::OpenNotes, false));
    }
    buttons.push(action(
        msg!("Show in folder"),
        UpdateAction::RevealDownload,
        true,
    ));
    Some(UpdateModal {
        kind: ModalKind::Downloaded,
        title: tf!(
            msg!("{productName} {version} is downloaded"),
            productName = PRODUCT,
            version = release.version.to_string()
        ),
        text: why,
        path: Some(path),
        buttons,
        close: UpdateAction::DismissError,
    })
}

/// `base` with the modal over it; what it sends goes through `wrap`.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &UpdateModal,
    wrap: impl Fn(UpdateAction) -> M + 'a,
) -> Element<'a, M> {
    let close = wrap(model.close);
    let mut content = column![modal::description(model.text.clone())].spacing(12.0);
    if let Some(path) = &model.path {
        content = content.push(
            text(path.clone())
                .size(modal::DESCRIPTION_SIZE)
                .line_height(Pixels(modal::DESCRIPTION_LINE))
                .font(crate::theme::fonts::FONT_MONO)
                .style(palette::text::secondary),
        );
    }
    let footer = model
        .buttons
        .iter()
        .map(|entry| {
            let button = if entry.primary {
                button::primary(&entry.label)
            } else {
                button::secondary(&entry.label)
            };
            button.on_press(wrap(entry.action)).into()
        })
        .collect();
    let card = modal::card(
        &model.title,
        Some(close.clone()),
        content.into(),
        footer,
        modal::SMALL,
    );
    modal::over(base, card, close)
}

#[cfg(test)]
mod tests {
    use super::sentence;

    #[test]
    fn details_read_as_sentences() {
        assert_eq!(
            sentence("the connection dropped"),
            "The connection dropped."
        );
        assert_eq!(sentence("No space left."), "No space left.");
        assert_eq!(sentence(""), "");
    }
}

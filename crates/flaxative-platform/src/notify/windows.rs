//! Windows toast notifications (WinRT), through `tauri-winrt-notification`.
//!
//! A toast is raised under the client's AppUserModelID ([`WINDOWS_APP_USER_MODEL_ID`], the
//! one `apps/flaxative` gives the process), with the author's avatar as the app logo, cropped to
//! a circle, and no sound of its own. Windows shows a toast only for an AppUserModelID that a
//! Start-menu shortcut carries; when the system refuses the client's (the portable exe has no
//! shortcut), the toast is raised again under PowerShell's, as before Daily use 27, so that it
//! is still seen.
//!
//! [`windows_toast`] describes the toast without WinRT (every OS), for tests; the notifier
//! itself is built on Windows only.

use std::path::{Path, PathBuf};

use super::Notification;
use crate::WINDOWS_APP_USER_MODEL_ID;

/// What a toast shows and whom Windows files it under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsToast {
    /// The AppUserModelID the toast is raised under.
    pub app_id: &'static str,
    /// The first line.
    pub title: String,
    /// The text under it.
    pub body: String,
    /// The app logo: the icon's file ([`IconFiles`](super::IconFiles)).
    pub icon: Option<PathBuf>,
}

/// The toast the Windows notifier raises for `notification`, with the icon file `icon`.
#[must_use]
pub fn windows_toast(notification: &Notification, icon: Option<&Path>) -> WindowsToast {
    WindowsToast {
        app_id: WINDOWS_APP_USER_MODEL_ID,
        title: notification.title.clone(),
        body: notification.body.clone(),
        icon: icon.map(Path::to_path_buf),
    }
}

#[cfg(windows)]
pub(super) use imp::WindowsNotifier;

#[cfg(windows)]
mod imp {
    use std::sync::Arc;

    use tauri_winrt_notification::{IconCrop, Toast};

    use super::{WindowsToast, windows_toast};
    use crate::notify::{
        Clicked, IconFiles, Notification, NotificationIcon, Notifier, NotifyError, OnClick, Result,
    };

    pub(in crate::notify) struct WindowsNotifier {
        on_click: OnClick,
        icons: IconFiles,
    }

    impl WindowsNotifier {
        pub(in crate::notify) fn new(on_click: OnClick) -> Self {
            Self {
                on_click,
                icons: IconFiles::in_temp_dir(),
            }
        }

        /// Raises `spec` under `app_id`; a click on it calls the handler with
        /// `notification`.
        fn show(
            &self,
            spec: &WindowsToast,
            app_id: &str,
            notification: &Notification,
        ) -> Result<()> {
            let mut toast = Toast::new(app_id)
                .title(&spec.title)
                .text1(&spec.body)
                .sound(None);
            if let Some(icon) = &spec.icon {
                toast = toast.icon(icon, IconCrop::Circular, "");
            }
            let on_click = Arc::clone(&self.on_click);
            // A toast's activation brings no token: Windows raises with `gain_focus`.
            let clicked = Clicked {
                notification: notification.clone(),
                activation_token: None,
            };
            toast
                .on_activated(move |_action| {
                    on_click(&clicked);
                    Ok(())
                })
                .show()
                .map_err(|error| NotifyError::Backend(error.to_string()))
        }
    }

    impl Notifier for WindowsNotifier {
        fn notify(&self, notification: &Notification) -> Result<()> {
            self.notify_with_icon(notification, None)
        }

        fn notify_with_icon(
            &self,
            notification: &Notification,
            icon: Option<&NotificationIcon>,
        ) -> Result<()> {
            let icon_file = icon.and_then(|icon| match self.icons.path_for(icon) {
                Ok(path) => Some(path),
                Err(error) => {
                    tracing::debug!(%error, "cannot write a notification icon; shown without it");
                    None
                }
            });
            let spec = windows_toast(notification, icon_file.as_deref());
            match self.show(&spec, spec.app_id, notification) {
                Ok(()) => Ok(()),
                Err(error) => {
                    tracing::debug!(
                        %error,
                        "the client's AppUserModelID was refused; using PowerShell's"
                    );
                    self.show(&spec, Toast::POWERSHELL_APP_ID, notification)
                }
            }
        }
    }
}

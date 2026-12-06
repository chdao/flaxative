//! Raising the client's own window with an activation token (Desktop shell Task 30, spec §10.2).
//!
//! winit 0.30 cannot focus a Wayland window (`focus_window` is empty, so iced's
//! `window::gain_focus` does nothing there), and iced passes no activation token to a window.
//! [`activate`] binds `xdg_activation_v1` on a queue of its own over the window's `wl_display`
//! (winit's queue is untouched) and calls `activate(token, surface)` on the window's
//! `wl_surface`, as the Task 4 spike proved (crate README, "Wayland activation"). The binding
//! is made and dropped within the call (a registry round trip: under 2 ms).
//!
//! The token comes from a second launch (`XDG_ACTIVATION_TOKEN`, sent as
//! `InstanceMessage::Activate`), a notification click ([`Clicked`](crate::notify::Clicked)'s
//! `activation_token`) or a tray click (`ProvideXdgActivationToken`). A window that is not a
//! Wayland window is [`ActivationError::Unsupported`]: Windows and X11 raise with iced's own
//! `gain_focus`. The compositor says nothing back: a token it refuses (superseded, unknown,
//! without the user's input) gives at most an attention request, and is not retried (KWin holds
//! one token at a time). Without a token, or when this fails, the caller falls back to
//! `window::request_user_attention` on an open window, a new window otherwise.
//!
//! The token is never logged: [`ActivationToken`]'s `Debug` prints `…`, and no
//! [`ActivationError`] carries it.

use flaxative_core::shell::ActivationToken;
use flaxative_ui::shell::WindowRef;

/// Why a window could not be activated. Never carries the token.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ActivationError {
    /// Not a Wayland window (Windows, X11), or not Linux: raise it another way.
    #[error("activation tokens only raise Wayland windows")]
    Unsupported,
    /// The token is empty: nothing to hand the compositor.
    #[error("the activation token is empty")]
    EmptyToken,
    /// The compositor does not offer `xdg_activation_v1`.
    #[error("the compositor does not offer xdg_activation_v1")]
    NotOffered,
    /// The window handle is not a live `wl_surface` of this connection.
    #[error("the window's surface is not a live wl_surface")]
    NoSurface,
    /// The Wayland connection failed (the registry round trip or the flush).
    #[error("the Wayland connection failed: {0}")]
    Connection(String),
}

/// Asks the compositor to raise and focus `window` with `token` (`xdg_activation_v1`).
///
/// `Ok` means the request was sent, not that the window was raised: the compositor decides.
///
/// # Errors
///
/// [`ActivationError::Unsupported`] for a window that is not a Wayland window (or off Linux),
/// [`ActivationError::EmptyToken`] for an empty token, and the others when the compositor or the
/// connection cannot take the request.
///
/// # Safety
///
/// The handles in `window` must stay live for the whole call: call it between
/// [`WindowHost::opened`](flaxative_ui::shell::WindowHost::opened) and
/// [`WindowHost::closed`](flaxative_ui::shell::WindowHost::closed), and keep `closed` from
/// returning while the call runs (hold the lock the host keeps the `WindowRef` under), or call
/// it inside `window::run`. A window that is not a Wayland window is answered without using its
/// handles.
pub unsafe fn activate(window: &WindowRef, token: &ActivationToken) -> Result<(), ActivationError> {
    if token.as_str().is_empty() {
        return Err(ActivationError::EmptyToken);
    }
    #[cfg(target_os = "linux")]
    {
        use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};

        match (window.display_handle(), window.window_handle()) {
            (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) => {
                // SAFETY: the caller keeps both handles live for the call (this function's
                // contract); the binding is dropped before it returns.
                unsafe {
                    wayland::activate(
                        display.display.as_ptr(),
                        surface.surface.as_ptr(),
                        token.as_str(),
                    )
                }
            }
            _ => Err(ActivationError::Unsupported),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        Err(ActivationError::Unsupported)
    }
}

/// `xdg_activation_v1` on a queue of our own over the window's `wl_display`.
#[cfg(target_os = "linux")]
mod wayland {
    use std::ffi::c_void;

    use wayland_client::backend::{Backend, ObjectId};
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_registry::WlRegistry;
    use wayland_client::protocol::wl_surface::WlSurface;
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

    use super::ActivationError;

    /// The binding's event state: `xdg_activation_v1` sends nothing.
    struct State;

    /// # Safety
    ///
    /// `display` is a live `wl_display` and `surface` a live `wl_surface` on it, for the whole
    /// call.
    pub(super) unsafe fn activate(
        display: *mut c_void,
        surface: *mut c_void,
        token: &str,
    ) -> Result<(), ActivationError> {
        // SAFETY: the caller's contract; a foreign display is never closed by its backend, and
        // the backend (with its queue) is dropped before this returns.
        let backend = unsafe { Backend::from_foreign_display(display.cast()) };
        let connection = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<State>(&connection)
            .map_err(|error| ActivationError::Connection(error.to_string()))?;
        let activation: XdgActivationV1 = globals
            .bind(&queue.handle(), 1..=1, ())
            .map_err(|_| ActivationError::NotOffered)?;
        // SAFETY: the caller's contract; `from_ptr` checks the proxy's interface, and for
        // winit's surface (a wayland-rs proxy) carries its "alive" flag.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.cast()) }
            .map_err(|_| ActivationError::NoSurface);
        let result = id
            .and_then(|id| {
                WlSurface::from_id(&connection, id).map_err(|_| ActivationError::NoSurface)
            })
            .and_then(|surface| {
                activation.activate(token.to_owned(), &surface);
                connection
                    .flush()
                    .map_err(|error| ActivationError::Connection(error.to_string()))
            });
        activation.destroy();
        let _ = connection.flush();
        result
    }

    impl Dispatch<WlRegistry, GlobalListContents> for State {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: <WlRegistry as Proxy>::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<XdgActivationV1, ()> for State {
        fn event(
            _: &mut Self,
            _: &XdgActivationV1,
            _: <XdgActivationV1 as Proxy>::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
}

//! The window rules (Desktop shell plan, Task 9; spec §7.1): what a close or a minimise
//! request does, whether the window opens at start, where it is restored, and when its
//! state is saved.
//!
//! The decisions are the original's per settings and tray availability
//! (`D/Window.ts:321-332`): only an active tray, with "Close to tray" or "Minimize to tray"
//! on, hides the window; without one a close quits, and a hidden window is shown again, so
//! the window is never left unreachable. Restoring follows `D/Window.ts:189-277`, saving
//! `D/Window.ts:285-307,795-856`.
//!
//! This module is the single owner of the window's visibility and of every show / hide
//! decision: the tray (Task 8) reads [`WindowState::shown`] for its first row and asks for a
//! change with [`request`]; it reports its availability in [`ShellState::tray`], which the
//! rules here read. A hidden window is shown again (one [`WindowCommand::Show`]) when the
//! tray goes away and when "Show tray icon" is turned off. (A second instance's activation
//! raises the window from `shell::instance`, Task 10: `WindowCommand::Raise` shows it.)

use std::time::Duration;

use fluxer_proto::Timestamp;

use crate::App;
use crate::effect::{Effect, Effects, WindowCommand};
use crate::event::{CoreEvent, UserAction};
use crate::ids::TimerId;
use crate::machine::MachineUi;
use crate::machine::settings::MachineSettings;
use crate::persist::{PersistOp, WindowSettings};

use super::{
    Rect, ShellAction, ShellEvent, ShellSettingChange, ShellSettings, ShellState, TrayAvailability,
    WindowRequest,
};

/// The window's default width (`DEFAULT_WINDOW_WIDTH`, `DC/Constants.ts:41`).
pub const DEFAULT_WINDOW_WIDTH: u32 = 1280;
/// The window's default height (`DEFAULT_WINDOW_HEIGHT`, `DC/Constants.ts:42`).
pub const DEFAULT_WINDOW_HEIGHT: u32 = 800;
/// How far inside a display's work area a restored window must reach
/// (`VISIBILITY_MARGIN`, `D/Window.ts:52`).
pub const VISIBILITY_MARGIN: i32 = 32;
/// The window state is saved this long after its last change (`D/Window.ts:796-800`).
pub const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);
/// How long a window hidden at start waits for the tray to say it is there before it opens
/// (new: the original creates its tray synchronously; the native tray host answers over the
/// session bus).
pub const START_TRAY_GRACE: Duration = Duration::from_secs(3);
/// How recently the window may have lost the focus and still count as in front at a tray
/// click (#1545, new): on Windows and some Linux panels the click on the tray takes the
/// focus from the window just before the click arrives.
pub const TRAY_FOCUS_GRACE: Duration = Duration::from_millis(500);

/// How the client was launched, as far as the window rules care (spec §5.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "three independent command-line switches"
)]
pub struct Launch {
    /// `--autostart`: launched at login.
    pub autostart: bool,
    /// `--reset-window-state`: the stored size and position are ignored.
    pub reset_window_state: bool,
    /// `--no-tray`: no tray icon for this run.
    pub no_tray: bool,
}

/// Where and how the window opens, from [`restore`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowPlacement {
    /// Width and height of the content area, logical pixels.
    pub size: (u32, u32),
    /// The top-left corner; `None` lets the window manager place the window.
    pub position: Option<(i32, i32)>,
    pub maximized: bool,
}

/// What the store knows of the window, [`ShellState::window`]: what the window reported, and
/// the timers of the debounced save and of the start's tray grace.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the window's independent states as it reports them"
)]
pub struct WindowState {
    /// Shown (`true` until the window reports otherwise) or hidden.
    pub visible: bool,
    /// Minimised: what it reports of its position and size is not its own.
    pub minimized: bool,
    /// Maximised: its size and position are the work area's, not the normal bounds.
    pub maximized: bool,
    /// Full screen: nothing of it is saved (`D/Window.ts:288`).
    pub fullscreen: bool,
    save_timer: Option<TimerId>,
    grace_timer: Option<TimerId>,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            visible: true,
            minimized: false,
            maximized: false,
            fullscreen: false,
            save_timer: None,
            grace_timer: None,
        }
    }
}

impl WindowState {
    /// Shown and not minimised: what the tray's first row and click read (Task 8). A
    /// minimised window counts as not shown, so the tray shows it rather than hiding it.
    #[must_use]
    pub const fn shown(&self) -> bool {
        self.visible && !self.minimized
    }
}

/// A change of visibility asked of this module by another part of the shell (the tray's
/// rows); [`request`] decides the command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowIntent {
    /// Show the window (un-hide, un-minimise, raise).
    Show,
    /// Hide a shown window: the tray menu's "Hide Flaxative" row.
    Hide,
    /// The tray icon's click (`D/DesktopTray.ts:345-354`, changed by #1545): hide a shown
    /// window that is in front ([`in_front`]), else show it, which raises a window behind
    /// others.
    Toggle {
        /// What [`in_front`] says at the click.
        in_front: bool,
    },
}

/// Whether the window counts as in front of the others at a tray click (#1545): it has the
/// keyboard focus, or lost it at most [`TRAY_FOCUS_GRACE`] before `now` (the click took it).
/// A loss stamped after `now` (the clock went back) counts as just now.
#[must_use]
pub fn in_front(ui: &MachineUi, now: Timestamp) -> bool {
    ui.window_focused
        || ui.focus_lost_at.is_some_and(|lost| {
            let millis = now.unix_millis().saturating_sub(lost.unix_millis());
            u128::try_from(millis).unwrap_or(0) <= TRAY_FOCUS_GRACE.as_millis()
        })
}

/// Carries out an [`WindowIntent`]: the one place besides this module's own rules that emits
/// [`WindowCommand::Show`] or [`WindowCommand::Hide`].
pub(crate) fn request(shell: &mut ShellState, intent: WindowIntent, effects: &mut Effects<'_>) {
    match intent {
        WindowIntent::Toggle { in_front: true } if shell.window.shown() => {
            effects.push(Effect::Window(WindowCommand::Hide));
        }
        WindowIntent::Hide => {
            if shell.window.visible {
                effects.push(Effect::Window(WindowCommand::Hide));
            }
        }
        WindowIntent::Show | WindowIntent::Toggle { .. } => show(&mut shell.window, effects),
    }
}

/// Shows the window; the start's tray grace has nothing left to do.
fn show(window: &mut WindowState, effects: &mut Effects<'_>) {
    window.grace_timer = None;
    effects.push(Effect::Window(WindowCommand::Show));
}

/// What a close request does (`shouldHideMainWindowOnClose`, `D/Window.ts:321-327`):
/// [`WindowCommand::Hide`] with an active tray and "Close to tray" on, else
/// [`WindowCommand::Quit`].
#[must_use]
pub fn on_close_request(app: &App) -> WindowCommand {
    close_command(shell_settings(app), app.machine.shell.tray)
}

/// What a minimise does (`shouldHideMainWindowOnMinimize`, `D/Window.ts:329-332`):
/// [`WindowCommand::Hide`] with an active tray and "Minimize to tray" on, else nothing (the
/// window stays minimised).
#[must_use]
pub fn on_minimized(app: &App) -> Option<WindowCommand> {
    minimize_command(shell_settings(app), app.machine.shell.tray)
}

/// Whether the window opens at start (`isStartMinimizedLaunch`, `D/AutostartLaunch.ts`;
/// `D/index.ts:590`): not with `--autostart`, "Start minimized" and a tray that is available
/// or has not said yet. A window started hidden while the tray has not said is reported
/// [`WindowRequest::Hidden`]; it opens after [`START_TRAY_GRACE`] unless the tray came.
#[must_use]
pub fn opens_at_start(app: &App, launch: &Launch) -> bool {
    let settings = shell_settings(app);
    let wants_hidden = launch.autostart
        && !launch.no_tray
        && settings.is_some_and(|shell| shell.show_tray_icon && shell.start_minimized);
    !wants_hidden
        || !matches!(
            app.machine.shell.tray,
            None | Some(TrayAvailability::Available)
        )
}

/// Where the window opens at start: [`restore`] of the stored state on the known displays,
/// or of the defaults with `--reset-window-state` or "Remember size & position" off
/// (`D/Window.ts:256-262`).
#[must_use]
pub fn start_placement(app: &App, launch: &Launch) -> WindowPlacement {
    let saved = app
        .machine
        .settings
        .as_ref()
        .filter(|settings| settings.shell.remember_window_state && !launch.reset_window_state)
        .map(|settings| settings.window)
        .unwrap_or_default();
    restore(saved, &app.machine.shell.displays)
}

/// The original's checks on a stored window state (`loadWindowBounds`,
/// `D/Window.ts:189-277`): kept when it reaches into a display's work area inset by
/// [`VISIBILITY_MARGIN`]; a maximised state whose bounds exceed that display's work area is
/// replaced by the default size centred on it, still maximised; on no display, the default
/// size, placed by the window manager. Without displays known (Wayland) or a stored position,
/// the size only.
#[must_use]
pub fn restore(saved: WindowSettings, displays: &[Rect]) -> WindowPlacement {
    let size_only = WindowPlacement {
        size: (saved.w, saved.h),
        position: None,
        maximized: saved.maximized,
    };
    let (Some(x), Some(y)) = (saved.x, saved.y) else {
        return size_only;
    };
    if displays.is_empty() {
        return size_only;
    }
    let bounds = Bounds::new(x, y, saved.w, saved.h);
    let Some(display) = displays
        .iter()
        .find(|display| bounds.intersects(&Bounds::from(**display).inset(VISIBILITY_MARGIN)))
    else {
        return WindowPlacement {
            size: (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT),
            position: None,
            maximized: false,
        };
    };
    let work_area = Bounds::from(*display);
    if saved.maximized && !work_area.contains(&bounds) {
        // `sanitizeLoadedWindowBounds` and `getDefaultBoundsForDisplay`.
        let width = DEFAULT_WINDOW_WIDTH.min(display.width);
        let height = DEFAULT_WINDOW_HEIGHT.min(display.height);
        return WindowPlacement {
            size: (width, height),
            position: Some((
                centred(work_area.x, work_area.width, width),
                centred(work_area.y, work_area.height, height),
            )),
            maximized: true,
        };
    }
    WindowPlacement {
        size: (saved.w, saved.h),
        position: Some((x, y)),
        maximized: saved.maximized,
    }
}

/// `start + round((extent - length) / 2)`, kept in `i32`.
fn centred(start: i64, extent: i64, length: u32) -> i32 {
    let offset = (extent - i64::from(length) + 1).div_euclid(2);
    clamp_i32(start + offset)
}

fn clamp_i32(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

/// A rectangle in `i64`, so that no sum of stored or reported values overflows.
#[derive(Clone, Copy)]
struct Bounds {
    x: i64,
    y: i64,
    width: i64,
    height: i64,
}

impl Bounds {
    fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x: i64::from(x),
            y: i64::from(y),
            width: i64::from(width),
            height: i64::from(height),
        }
    }

    fn inset(self, margin: i32) -> Self {
        let margin = i64::from(margin);
        Self {
            x: self.x + margin,
            y: self.y + margin,
            width: self.width - 2 * margin,
            height: self.height - 2 * margin,
        }
    }

    /// `boundsIntersect`: the overlap is positive both ways.
    fn intersects(&self, other: &Self) -> bool {
        let overlap_x = (self.x + self.width).min(other.x + other.width) - self.x.max(other.x);
        let overlap_y = (self.y + self.height).min(other.y + other.height) - self.y.max(other.y);
        overlap_x > 0 && overlap_y > 0
    }

    /// The opposite of `savedBoundsExceedWorkArea`.
    fn contains(&self, inner: &Self) -> bool {
        inner.x >= self.x
            && inner.y >= self.y
            && inner.x + inner.width <= self.x + self.width
            && inner.y + inner.height <= self.y + self.height
    }
}

impl From<Rect> for Bounds {
    fn from(rect: Rect) -> Self {
        Self::new(rect.x, rect.y, rect.width, rect.height)
    }
}

fn shell_settings(app: &App) -> Option<&ShellSettings> {
    app.machine
        .settings
        .as_ref()
        .map(|settings| &*settings.shell)
}

/// Whether the tray is there to bring the window back (`hasActiveDesktopTray() &&
/// settings.showTrayIcon`).
fn tray_active(settings: Option<&ShellSettings>, tray: Option<TrayAvailability>) -> bool {
    tray == Some(TrayAvailability::Available) && settings.is_some_and(|shell| shell.show_tray_icon)
}

fn close_command(
    settings: Option<&ShellSettings>,
    tray: Option<TrayAvailability>,
) -> WindowCommand {
    if tray_active(settings, tray) && settings.is_some_and(|shell| shell.close_to_tray) {
        WindowCommand::Hide
    } else {
        WindowCommand::Quit
    }
}

fn minimize_command(
    settings: Option<&ShellSettings>,
    tray: Option<TrayAvailability>,
) -> Option<WindowCommand> {
    (tray_active(settings, tray) && settings.is_some_and(|shell| shell.minimize_to_tray))
        .then_some(WindowCommand::Hide)
}

/// Reduces the window's reports, the displays, the tray's availability, the timers of this module and the settings that concern the window. Runs
/// after `tray::reduce` (which stores the tray's availability in [`ShellState::tray`]) and
/// before `persist`, which then sees the window state already taken in.
pub(crate) fn reduce(
    shell: &mut ShellState,
    settings: Option<&mut MachineSettings>,
    event: &CoreEvent,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::Shell(ShellEvent::Displays(displays)) => shell.displays.clone_from(displays),
        // `D/DesktopTray.ts:594-600`: without a tray, a hidden window is revealed.
        CoreEvent::Shell(ShellEvent::TrayAvailability(availability))
            if *availability != TrayAvailability::Available && !shell.window.visible =>
        {
            show(&mut shell.window, effects);
        }
        CoreEvent::User(UserAction::Shell(ShellAction::Window(request))) => {
            on_request(shell, settings, *request, effects);
        }
        CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(change))) => match change {
            // Off deletes the stored state (`persist` resets it); nothing pending is saved.
            ShellSettingChange::RememberWindowState(false) => shell.window.save_timer = None,
            // `D/IpcHandlers.ts:390-395`: without the tray icon, a hidden window is shown.
            ShellSettingChange::ShowTrayIcon(false) if !shell.window.visible => {
                show(&mut shell.window, effects);
            }
            _ => {}
        },
        CoreEvent::Timer(id) if shell.window.save_timer == Some(*id) => {
            shell.window.save_timer = None;
            if let Some(settings) = settings.as_deref()
                && settings.shell.remember_window_state
            {
                effects.push(Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
                    settings.clone(),
                ))));
            }
        }
        CoreEvent::Timer(id) if shell.window.grace_timer == Some(*id) => {
            shell.window.grace_timer = None;
            if !shell.window.visible && shell.tray != Some(TrayAvailability::Available) {
                show(&mut shell.window, effects);
            }
        }
        _ => {}
    }
}

fn on_request(
    shell: &mut ShellState,
    mut settings: Option<&mut MachineSettings>,
    request: WindowRequest,
    effects: &mut Effects<'_>,
) {
    let window = &mut shell.window;
    // The state is recorded only with "Remember size & position" on (`D/Window.ts:287`).
    let remember = settings
        .as_deref()
        .is_some_and(|settings| settings.shell.remember_window_state);
    match request {
        WindowRequest::Moved { x, y } => {
            if let Some(settings) = settings.as_deref_mut().filter(|_| remember)
                && !window.minimized
                && !window.maximized
                && !window.fullscreen
                && (settings.window.x, settings.window.y) != (Some(x), Some(y))
            {
                settings.window.x = Some(x);
                settings.window.y = Some(y);
                window.save_timer = Some(effects.schedule(SAVE_DEBOUNCE));
            }
        }
        WindowRequest::Resized { width, height } => {
            // A minimised window reports a size of 0 (Windows).
            if width == 0 || height == 0 {
                return;
            }
            window.minimized = false;
            if let Some(settings) = settings.as_deref_mut().filter(|_| remember)
                && !window.maximized
                && !window.fullscreen
                && (settings.window.w, settings.window.h) != (width, height)
            {
                settings.window.w = width;
                settings.window.h = height;
                window.save_timer = Some(effects.schedule(SAVE_DEBOUNCE));
            }
        }
        WindowRequest::Maximized(maximized) => {
            if window.fullscreen {
                return;
            }
            window.maximized = maximized;
            window.minimized = false;
            if let Some(settings) = settings.as_deref_mut().filter(|_| remember)
                && settings.window.maximized != maximized
            {
                settings.window.maximized = maximized;
                window.save_timer = Some(effects.schedule(SAVE_DEBOUNCE));
            }
        }
        WindowRequest::Fullscreen(fullscreen) => window.fullscreen = fullscreen,
        WindowRequest::Shown => {
            window.visible = true;
            window.minimized = false;
            window.grace_timer = None;
        }
        WindowRequest::Hidden => {
            window.visible = false;
            match shell.tray {
                Some(TrayAvailability::Available) => {}
                // The tray may still come (at start): wait for it, then show.
                None => window.grace_timer = Some(effects.schedule(START_TRAY_GRACE)),
                // No tray to bring it back.
                Some(_) => show(window, effects),
            }
        }
        WindowRequest::Minimized => {
            window.minimized = true;
            let shell_settings = settings.as_deref().map(|settings| &*settings.shell);
            if let Some(command) = minimize_command(shell_settings, shell.tray) {
                effects.push(Effect::Window(command));
            }
        }
        WindowRequest::CloseRequested => {
            // Saved at once on close (`D/Window.ts:853-856`).
            if window.save_timer.take().is_some()
                && let Some(settings) = settings.as_deref().filter(|_| remember)
            {
                effects.push(Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
                    settings.clone(),
                ))));
            }
            let shell_settings = settings.as_deref().map(|settings| &*settings.shell);
            effects.push(Effect::Window(close_command(shell_settings, shell.tray)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000_000;

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis).expect("timestamp")
    }

    /// The machine's window focus: focused, or not since `lost`.
    fn ui(focused: bool, lost: Option<i64>) -> MachineUi {
        MachineUi {
            window_focused: focused,
            focus_lost_at: lost.map(at),
            ..MachineUi::default()
        }
    }

    /// The window commands the tray icon's click leads to, the window as `window` says and
    /// the focus as `ui` says, at `now`.
    fn click(window: WindowState, ui: &MachineUi, now: i64) -> Vec<WindowCommand> {
        let mut shell = ShellState {
            window,
            ..ShellState::default()
        };
        let mut next_id = 1;
        let mut effects = Effects::new(&mut next_id);
        let in_front = in_front(ui, at(now));
        request(&mut shell, WindowIntent::Toggle { in_front }, &mut effects);
        commands(effects)
    }

    fn commands(effects: Effects<'_>) -> Vec<WindowCommand> {
        effects
            .finish()
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Window(command) => Some(command),
                _ => None,
            })
            .collect()
    }

    fn shown() -> WindowState {
        WindowState::default()
    }

    fn hidden() -> WindowState {
        WindowState {
            visible: false,
            ..WindowState::default()
        }
    }

    fn minimized() -> WindowState {
        WindowState {
            minimized: true,
            ..WindowState::default()
        }
    }

    const HIDE: WindowCommand = WindowCommand::Hide;
    const SHOW: WindowCommand = WindowCommand::Show;

    /// #1545: shown, not minimised and focused: the click hides it.
    #[test]
    fn click_on_a_front_window_hides_it() {
        assert_eq!(click(shown(), &ui(true, None), T0), vec![HIDE]);
    }

    /// #1545: shown but behind other windows: the click raises it (a `Show`, which the
    /// runtime turns into an activation with the click's token).
    #[test]
    fn click_on_a_window_behind_others_raises_it() {
        assert_eq!(click(shown(), &ui(false, Some(T0)), T0 + 2_000), vec![SHOW]);
        // Not focused and no loss seen (it never had the focus): behind, raised.
        assert_eq!(click(shown(), &ui(false, None), T0), vec![SHOW]);
    }

    /// Hidden or minimised: the click shows it, focused or not.
    #[test]
    fn click_on_a_hidden_or_minimised_window_shows_it() {
        for window in [hidden(), minimized()] {
            assert_eq!(click(window.clone(), &ui(true, None), T0), vec![SHOW]);
            assert_eq!(click(window, &ui(false, Some(T0)), T0 + 100), vec![SHOW]);
        }
    }

    /// The click took the focus just before it arrived (Windows, some Linux panels): within
    /// [`TRAY_FOCUS_GRACE`] the window still counts as in front.
    #[test]
    fn focus_lost_within_the_grace_counts_as_in_front() {
        assert_eq!(click(shown(), &ui(false, Some(T0)), T0 + 100), vec![HIDE]);
        assert_eq!(click(shown(), &ui(false, Some(T0)), T0 + 2_000), vec![SHOW]);
        assert!(in_front(&ui(false, Some(T0)), at(T0 + 500)));
        assert!(!in_front(&ui(false, Some(T0)), at(T0 + 501)));
        // A clock that went back: the loss counts as just now.
        assert!(in_front(&ui(false, Some(T0)), at(T0 - 5_000)));
    }

    /// The menu's "Hide Flaxative" hides a shown window, in front or not.
    #[test]
    fn hide_intent_hides_a_visible_window() {
        let mut shell = ShellState::default();
        let mut next_id = 1;
        let mut effects = Effects::new(&mut next_id);
        request(&mut shell, WindowIntent::Hide, &mut effects);
        shell.window.visible = false;
        request(&mut shell, WindowIntent::Hide, &mut effects);
        assert_eq!(commands(effects), vec![HIDE]);
    }

    /// The machine's focus records when it was lost, once, and forgets it on regaining it.
    #[test]
    fn machine_ui_records_the_focus_loss() {
        let mut ui = MachineUi::default();
        ui.reduce(&CoreEvent::User(UserAction::WindowFocus(false)), at(T0));
        assert_eq!(ui.focus_lost_at, Some(at(T0)));
        ui.reduce(
            &CoreEvent::User(UserAction::WindowFocus(false)),
            at(T0 + 900),
        );
        assert_eq!(
            ui.focus_lost_at,
            Some(at(T0)),
            "a repeated loss keeps the first"
        );
        ui.reduce(
            &CoreEvent::User(UserAction::WindowFocus(true)),
            at(T0 + 1_000),
        );
        assert_eq!(ui.focus_lost_at, None);
        assert!(ui.window_focused);
    }
}

//! The Windows tray (Desktop shell 22, spec §6): the notification area's icon and its context
//! menu through `tray-icon`, on a thread of its own with a message loop (the crate's hidden
//! window lives on the thread that made it, and its menu runs a modal loop there).
//!
//! - A left click is [`TrayEvent::Activate`], a double click [`TrayEvent::ShowRequested`], a
//!   right click opens the menu built from the [`TrayModel`] (`D/DesktopTray.ts:546-549`).
//! - The icon is black on a light task bar, as the original (`nativeTheme.on('updated')`,
//!   `:648-650`): the theme value is read through [`Registry`] and read again when Windows
//!   changes the `Personalize` key (`RegNotifyChangeKeyValue`; `tray-icon` owns its window's
//!   procedure, so its `WM_SETTINGCHANGE` cannot be seen).
//! - After an Explorer restart the crate adds the icon again (`TaskbarCreated`).
//! - Updates are diffed: the picture, the tooltip and the menu are each replaced only when
//!   they changed.
//!
//! The runtime's calls never wait for the thread: a model is queued and an event wakes the
//! thread, which also keeps the queue while a menu is open (thread messages would be lost to
//! the menu's modal loop). The thread ends when the [`WindowsTray`] is dropped.

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::thread;

use ::windows::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, HANDLE, WAIT_EVENT, WAIT_FAILED, WAIT_OBJECT_0,
};
use ::windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, RegCloseKey,
    RegNotifyChangeKeyValue, RegOpenKeyExW,
};
use ::windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
use ::windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetSystemMetrics, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx,
    PM_REMOVE, PeekMessageW, QS_ALLINPUT, SM_CXSMICON, TranslateMessage, WM_QUIT,
};
use ::windows::core::PCWSTR;
use flaxative_core::shell::{TrayAvailability, TrayModel};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::{
    FlatItem, FlatKind, FlatMenu, PERSONALIZE_KEY, ROOT_ID, Tray, TrayError, TrayEvent, TraySink,
    appearance_from_theme_value, flatten, icon, light_theme_value, menu_click, menu_item_id,
    native_menu_label, native_tooltip, notification_icon_size,
};
use crate::desktop_entry::registry::SystemRegistry;

/// The icon's id among `tray-icon`'s icons: its events are told apart by it.
const TRAY_ID: &str = "flaxative";

/// The Windows tray: a handle on the tray thread.
pub struct WindowsTray {
    commands: Sender<Command>,
    wake: Arc<Event>,
}

impl std::fmt::Debug for WindowsTray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowsTray").finish_non_exhaustive()
    }
}

/// What the runtime asks of the thread.
enum Command {
    Set(TrayModel),
    Remove,
}

impl WindowsTray {
    /// Starts the tray thread, which reports [`TrayAvailability::Available`] to `sink` once
    /// it runs; the icon shows with the first [`Tray::set`].
    ///
    /// # Errors
    ///
    /// The wake-up event or the thread could not be made.
    pub fn start(sink: TraySink) -> Result<Self, TrayError> {
        let wake = Arc::new(Event::new()?);
        let (commands, queue) = mpsc::channel();
        let thread_wake = Arc::clone(&wake);
        thread::Builder::new()
            .name("tray".to_owned())
            .spawn(move || run(&queue, &thread_wake, sink))
            .map_err(|error| TrayError::Failed(error.to_string()))?;
        Ok(Self { commands, wake })
    }

    fn send(&self, command: Command) -> Result<(), TrayError> {
        self.commands
            .send(command)
            .map_err(|_| TrayError::Failed("the tray thread stopped".to_owned()))?;
        self.wake.set();
        Ok(())
    }
}

impl Tray for WindowsTray {
    fn set(&mut self, model: &TrayModel) -> Result<(), TrayError> {
        self.send(Command::Set(model.clone()))
    }

    fn remove(&mut self) {
        let _ = self.send(Command::Remove);
    }
}

impl Drop for WindowsTray {
    fn drop(&mut self) {
        // The queue's sender goes with `self`: the woken thread finds it closed, takes the
        // icon away and ends.
        self.wake.set();
    }
}

/// A Win32 auto-reset event, closed when its last owner drops it.
struct Event(HANDLE);

// SAFETY: an event handle is a kernel object handle, valid on every thread of the process;
// `SetEvent` and the waits on it are synchronised by the kernel. It is closed once, on drop.
unsafe impl Send for Event {}
// SAFETY: as above; `&Event` only signals or waits.
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Self, TrayError> {
        // SAFETY: no security attributes and no name; the returned handle is owned by the
        // `Event` and closed on drop.
        let handle = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map_err(|error| TrayError::Failed(error.to_string()))?;
        Ok(Self(handle))
    }

    fn set(&self) {
        // SAFETY: `self.0` is an open event handle while `self` lives.
        let _ = unsafe { SetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by `Event::new` and is closed once, here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Where `tray-icon`'s and `muda`'s handlers (process-wide, settable once) send events: the
/// running tray's sink and menu.
static ROUTE: Mutex<Option<Route>> = Mutex::new(None);
static HANDLERS: Once = Once::new();

struct Route {
    sink: TraySink,
    menu: FlatMenu,
}

fn route() -> std::sync::MutexGuard<'static, Option<Route>> {
    ROUTE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sends `event` to the running tray's sink, outside the lock.
fn deliver(event: TrayEvent) {
    let sink = route().as_ref().map(|route| Arc::clone(&route.sink));
    if let Some(sink) = sink {
        sink(event);
    }
}

/// The event a click on the icon gives: a left button pressed is a click, as Electron's
/// `click` (`WM_LBUTTONDOWN`); the second press of a double click comes as `WM_LBUTTONDBLCLK`
/// only, so a double click is a click then a double click, as the original sees it. The right
/// button opens the menu, which `tray-icon` does itself.
fn icon_event(event: &TrayIconEvent) -> Option<TrayEvent> {
    if event.id() != TRAY_ID {
        return None;
    }
    match event {
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Down,
            ..
        } => Some(TrayEvent::Activate { token: None }),
        TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        } => Some(TrayEvent::ShowRequested),
        _ => None,
    }
}

fn install_handlers() {
    HANDLERS.call_once(|| {
        TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
            if let Some(event) = icon_event(&event) {
                deliver(event);
            }
        }));
        MenuEvent::set_event_handler(Some(|event: MenuEvent| {
            let action = route()
                .as_ref()
                .and_then(|route| menu_click(&route.menu, &event.id.0));
            if let Some(action) = action {
                deliver(TrayEvent::Item(action));
            }
        }));
    });
}

/// The tray thread: the message loop, the queue and the theme.
fn run(queue: &Receiver<Command>, wake: &Event, sink: TraySink) {
    install_handlers();
    *route() = Some(Route {
        sink: Arc::clone(&sink),
        menu: FlatMenu::default(),
    });
    let theme = ThemeWatch::open();
    let mut state = State {
        sink,
        icon: None,
        shown: None,
        theme_value: light_theme_value(&SystemRegistry),
        availability: None,
    };
    state.report(TrayAvailability::Available);
    loop {
        let mut handles = vec![wake.0];
        if let Some(theme) = &theme {
            handles.push(theme.event.0);
        }
        // SAFETY: the handles are open while `wake` and `theme` live, which outlive the call.
        let woken: WAIT_EVENT = unsafe {
            MsgWaitForMultipleObjectsEx(Some(&handles), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if woken == WAIT_FAILED {
            // Never spin: without its handles the thread cannot wait any more.
            tracing::warn!("the tray thread cannot wait for its events");
            state.report(TrayAvailability::NoHost);
            break;
        }
        if !pump_messages() {
            break;
        }
        // The theme's event is the second handle.
        if let Some(theme) = &theme
            && woken.0 == WAIT_OBJECT_0.0 + 1
        {
            theme.arm();
            state.theme_changed(light_theme_value(&SystemRegistry));
        }
        if !drain(queue, &mut state) {
            break;
        }
    }
    state.remove();
    *route() = None;
}

/// Dispatches the thread's messages (the icon's window, its menu, timers); false on
/// `WM_QUIT`.
fn pump_messages() -> bool {
    let mut message = MSG::default();
    // SAFETY: `message` is a local the call writes one message to.
    while unsafe { PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
        if message.message == WM_QUIT {
            return false;
        }
        // SAFETY: `message` was filled by `PeekMessageW` above.
        unsafe {
            let _ = TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
    }
    true
}

/// Applies the queued commands; false when the [`WindowsTray`] is gone.
fn drain(queue: &Receiver<Command>, state: &mut State) -> bool {
    loop {
        match queue.try_recv() {
            Ok(Command::Set(model)) => state.set(model),
            Ok(Command::Remove) => state.remove(),
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => return false,
        }
    }
}

/// What the thread shows.
struct State {
    sink: TraySink,
    icon: Option<TrayIcon>,
    /// The model shown, with what was made of it.
    shown: Option<Shown>,
    theme_value: Option<u32>,
    availability: Option<TrayAvailability>,
}

struct Shown {
    model: TrayModel,
    picture: (icon::Appearance, bool),
    tooltip: String,
    menu: FlatMenu,
}

impl State {
    fn report(&mut self, availability: TrayAvailability) {
        if self.availability != Some(availability) {
            self.availability = Some(availability);
            (self.sink)(TrayEvent::Availability(availability));
        }
    }

    fn set(&mut self, model: TrayModel) {
        let picture = (
            appearance_from_theme_value(model.appearance, self.theme_value),
            model.indicator,
        );
        let tooltip = native_tooltip(&model.tooltip);
        let menu = flatten(&model.menu);
        match (&self.icon, &self.shown) {
            (Some(tray), Some(shown)) => {
                if shown.picture != picture
                    && let Some(icon) = picture_icon(picture)
                    && let Err(error) = tray.set_icon(Some(icon))
                {
                    tracing::warn!(%error, "the tray icon's picture was not changed");
                }
                if shown.tooltip != tooltip
                    && let Err(error) = tray.set_tooltip(Some(&tooltip))
                {
                    tracing::warn!(%error, "the tray icon's tooltip was not changed");
                }
                if shown.menu != menu {
                    tray.set_menu(Some(Box::new(native_menu(&menu))));
                    set_route_menu(&menu);
                }
            }
            _ => {
                let mut builder = TrayIconBuilder::new()
                    .with_id(TRAY_ID)
                    .with_tooltip(&tooltip)
                    .with_menu(Box::new(native_menu(&menu)))
                    .with_menu_on_left_click(false);
                if let Some(picture) = picture_icon(picture) {
                    builder = builder.with_icon(picture);
                }
                match builder.build() {
                    Ok(tray) => {
                        self.icon = Some(tray);
                        set_route_menu(&menu);
                        self.report(TrayAvailability::Available);
                    }
                    Err(error) => {
                        tracing::warn!(%error, "the tray icon was not added");
                        self.shown = None;
                        self.report(TrayAvailability::NoHost);
                        return;
                    }
                }
            }
        }
        self.shown = Some(Shown {
            model,
            picture,
            tooltip,
            menu,
        });
    }

    fn remove(&mut self) {
        // Dropping the icon takes it out of the notification area and destroys its window.
        self.icon = None;
        self.shown = None;
        set_route_menu(&FlatMenu::default());
    }

    fn theme_changed(&mut self, value: Option<u32>) {
        if value == self.theme_value {
            return;
        }
        self.theme_value = value;
        if let Some(shown) = self.shown.take() {
            let model = shown.model.clone();
            self.shown = Some(shown);
            self.set(model);
        }
    }
}

fn set_route_menu(menu: &FlatMenu) {
    if let Some(route) = route().as_mut() {
        route.menu = menu.clone();
    }
}

/// The icon's picture at the notification area's size; `None` if Windows refuses it (the
/// icon then keeps the picture it has).
fn picture_icon((appearance, indicator): (icon::Appearance, bool)) -> Option<Icon> {
    // SAFETY: `GetSystemMetrics` reads a system value; 0 when it fails.
    let metric = unsafe { GetSystemMetrics(SM_CXSMICON) };
    let size = notification_icon_size(metric);
    let image = icon::render(appearance, indicator, size);
    match Icon::from_rgba(image.into_raw(), size, size) {
        Ok(icon) => Some(icon),
        Err(error) => {
            tracing::warn!(%error, "the tray icon's picture was refused");
            None
        }
    }
}

/// The native menu of `menu`: rows with [`menu_item_id`]s, radio rows as check marks.
fn native_menu(menu: &FlatMenu) -> Menu {
    let root = Menu::new();
    for item in menu.children(ROOT_ID) {
        if let Err(error) = append(menu, item, &|row| root.append(row)) {
            tracing::warn!(%error, "a tray menu row was not added");
        }
    }
    root
}

/// Appends `item` (and a submenu's rows) through `add`.
fn append(
    menu: &FlatMenu,
    item: &FlatItem,
    add: &dyn Fn(&dyn tray_icon::menu::IsMenuItem) -> tray_icon::menu::Result<()>,
) -> tray_icon::menu::Result<()> {
    let id = menu_item_id(item.id);
    match &item.kind {
        FlatKind::Action { label, enabled, .. } => add(&MenuItem::with_id(
            id,
            native_menu_label(label),
            *enabled,
            None,
        )),
        FlatKind::Radio { label, checked, .. } => add(&CheckMenuItem::with_id(
            id,
            native_menu_label(label),
            true,
            *checked,
            None,
        )),
        FlatKind::Separator => add(&PredefinedMenuItem::separator()),
        FlatKind::Submenu { label } => {
            let submenu = Submenu::with_id(id, native_menu_label(label), true);
            for child in menu.children(item.id) {
                if let Err(error) = append(menu, child, &|row| submenu.append(row)) {
                    tracing::warn!(%error, "a tray menu row was not added");
                }
            }
            add(&submenu)
        }
    }
}

/// A watch on the `Personalize` key: its event is signalled when a value there changes.
struct ThemeWatch {
    key: HKEY,
    event: Event,
}

impl ThemeWatch {
    /// `None` when the key cannot be opened for notifications (the icon then keeps the theme
    /// it started with).
    fn open() -> Option<Self> {
        let event = Event::new().ok()?;
        let path: Vec<u16> = PERSONALIZE_KEY
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut key = HKEY::default();
        // SAFETY: `path` is a NUL-terminated UTF-16 buffer that outlives the call; `key` is a
        // local the call writes the opened key to.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(path.as_ptr()),
                None,
                KEY_NOTIFY,
                &raw mut key,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let watch = Self { key, event };
        watch.arm();
        Some(watch)
    }

    /// Asks for the next change (a notification fires once).
    fn arm(&self) {
        // SAFETY: `self.key` is open with `KEY_NOTIFY` and `self.event` is an open event, both
        // until `self` drops; the call returns at once (asynchronous).
        let status = unsafe {
            RegNotifyChangeKeyValue(
                self.key,
                false,
                REG_NOTIFY_CHANGE_LAST_SET,
                Some(self.event.0),
                true,
            )
        };
        if status != ERROR_SUCCESS {
            tracing::warn!(code = status.0, "the theme is not watched");
        }
    }
}

impl Drop for ThemeWatch {
    fn drop(&mut self) {
        // SAFETY: the key was opened by `ThemeWatch::open` and is closed once, here.
        let _ = unsafe { RegCloseKey(self.key) };
    }
}

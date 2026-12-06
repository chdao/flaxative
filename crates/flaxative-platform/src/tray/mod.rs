//! The tray icon and its menu (Desktop shell 20, spec §5.2, §6).
//!
//! `flaxative-core` computes a [`TrayModel`] (`shell::tray::tray_model`); the runtime hands every
//! new one to a [`Tray`] and turns the [`TrayEvent`]s that come back into `CoreEvent`s.
//!
//! - [`Tray`]: `set` shows or updates the icon, `remove` takes it away.
//! - [`system_tray`]: this system's tray: on Linux and the BSDs [`linux::SniTray`] (a
//!   StatusNotifierItem, Task 21); on Windows the `tray-icon` back end ([`windows`], Task 22);
//!   elsewhere an [`UnsupportedTray`], which reports `NoHost` at once.
//! - [`FakeTray`]: records the models and emits events, for the runtime's tests.
//! - [`icon`]: the icon's pictures, as the original's `D/TrayIconImage.ts`.
//! - [`flatten`], [`action_id`], [`action_for_id`]: the menu as a flat list with stable ids,
//!   which both back ends build their menus from and map clicks back through. Both draw
//!   submenus, "Status" and "Accounts ▸" (multi-instance plan Task 28) alike; an account's
//!   row has an id of its own ([`ACCOUNT_IDS`]).
//! - What the Windows back end decides without Win32, tested on every OS:
//!   [`appearance_from_theme_value`], [`light_theme_value`], [`menu_item_id`],
//!   [`menu_click`], [`native_menu_label`], [`native_tooltip`], [`notification_icon_size`].

pub mod fake;
pub mod icon;
#[cfg(all(unix, not(target_os = "macos")))]
pub mod linux;
#[cfg(windows)]
pub mod windows;

use std::sync::Arc;

use flaxative_core::AccountKey;
use flaxative_core::shell::{
    ActivationToken, TrayAction, TrayAppearance, TrayAvailability, TrayItem, TrayModel,
};

use crate::desktop_entry::registry::Registry;

pub use fake::FakeTray;

/// What the tray reports, from the tray's own thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// The icon was clicked (SNI `Activate`, a left click on Windows): `ShellAction::Tray(
    /// TrayAction::ToggleWindow)`. `token` is the host's `ProvideXdgActivationToken`, if one
    /// came; its `Debug` prints `…`.
    Activate { token: Option<ActivationToken> },
    /// A double click (Windows): show the window.
    ShowRequested,
    /// A menu row was clicked.
    Item(TrayAction),
    /// Whether a host shows the icon; sent at start and on every change.
    Availability(TrayAvailability),
}

/// Where a tray delivers its events. Called from the tray's thread: send them on, do not
/// block.
pub type TraySink = Arc<dyn Fn(TrayEvent) + Send + Sync>;

/// A tray could not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TrayError {
    /// This system has no tray back end.
    #[error("this system has no tray")]
    Unsupported,
    /// The back end refused or went away; the text says why (no user data in it).
    #[error("the tray failed: {0}")]
    Failed(String),
}

/// A tray icon with its menu.
pub trait Tray: Send {
    /// Shows the icon as `model` says, or updates the one shown.
    ///
    /// # Errors
    ///
    /// No tray here, or the back end failed; see [`TrayError`].
    fn set(&mut self, model: &TrayModel) -> Result<(), TrayError>;

    /// Takes the icon away; nothing when none is shown.
    fn remove(&mut self);
}

/// This system's tray, delivering its events to `sink`. The first event is its
/// [`TrayEvent::Availability`], before any model is set.
#[cfg(not(windows))]
#[must_use]
pub fn system_tray(sink: TraySink) -> Box<dyn Tray> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Box::new(linux::SniTray::new(sink))
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        Box::new(UnsupportedTray::new(sink))
    }
}

/// This system's tray, delivering its events to `sink`: the notification area's icon on its
/// own thread, or an [`UnsupportedTray`] when that thread cannot be started.
#[cfg(windows)]
#[must_use]
pub fn system_tray(sink: TraySink) -> Box<dyn Tray> {
    match windows::WindowsTray::start(Arc::clone(&sink)) {
        Ok(tray) => Box::new(tray),
        Err(error) => {
            tracing::warn!(%error, "no tray icon");
            Box::new(UnsupportedTray::new(sink))
        }
    }
}

/// The tray of a system without a back end: it says `NoHost` once, when it is made, so the
/// window rules treat the window as having no tray (close quits, a hidden window is shown),
/// and refuses every model.
#[derive(Debug)]
pub struct UnsupportedTray;

impl UnsupportedTray {
    /// Reports [`TrayAvailability::NoHost`] to `sink`, from the calling thread.
    #[must_use]
    pub fn new(sink: TraySink) -> Self {
        sink(TrayEvent::Availability(TrayAvailability::NoHost));
        Self
    }
}

impl Tray for UnsupportedTray {
    fn set(&mut self, _model: &TrayModel) -> Result<(), TrayError> {
        Err(TrayError::Unsupported)
    }

    fn remove(&mut self) {}
}

/// The id of the menu's root (dbusmenu's convention); no row has it.
pub const ROOT_ID: i32 = 0;

/// The ids of rows without an action of their own (separators, submenus, an action listed
/// twice) start here, above every action's.
const STRUCTURAL_IDS: i32 = 1000;

/// The ids of the rows of "Accounts ▸" ([`TrayAction::Account`]): this plus the account's
/// key, far above every structural id, so a row keeps its id while accounts come and go and
/// a click never lands on another account (multi-instance plan Task 28).
pub const ACCOUNT_IDS: i32 = 1_000_000;

/// The stable id of `action`: its place in [`TrayAction::ALL`] (append-only) plus one, or for
/// an account's row [`ACCOUNT_IDS`] plus its key. `None` for an action not listed there (a
/// status the menu does not offer) and for a key too large for an id.
#[must_use]
pub fn action_id(action: &TrayAction) -> Option<i32> {
    if let TrayAction::Account(key) = action {
        return i32::try_from(key.get())
            .ok()
            .and_then(|key| ACCOUNT_IDS.checked_add(key));
    }
    let index = TrayAction::ALL.iter().position(|known| known == action)?;
    i32::try_from(index).ok().map(|index| index + 1)
}

/// The action whose [`action_id`] is `id`.
#[must_use]
pub fn action_for_id(id: i32) -> Option<TrayAction> {
    if id > ACCOUNT_IDS {
        let key = u32::try_from(id - ACCOUNT_IDS).ok()?;
        return AccountKey::from_stored(key).map(TrayAction::Account);
    }
    let index = usize::try_from(id.checked_sub(1)?).ok()?;
    TrayAction::ALL.get(index).cloned()
}

/// A row of a [`FlatMenu`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatItem {
    /// [`action_id`] for a row with an action (its first appearance), else an id from 1000 up,
    /// numbered in order.
    pub id: i32,
    /// The submenu's id, or [`ROOT_ID`].
    pub parent: i32,
    pub kind: FlatKind,
}

/// What a [`FlatItem`] is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlatKind {
    Action {
        label: String,
        action: TrayAction,
        enabled: bool,
    },
    Radio {
        label: String,
        action: TrayAction,
        checked: bool,
    },
    Submenu {
        label: String,
    },
    Separator,
}

/// A menu as a flat list, parents before their children, in the model's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlatMenu {
    items: Vec<FlatItem>,
}

impl FlatMenu {
    /// Every row, depth first.
    #[must_use]
    pub fn items(&self) -> &[FlatItem] {
        &self.items
    }

    /// The rows directly under `parent`, in order.
    pub fn children(&self, parent: i32) -> impl Iterator<Item = &FlatItem> {
        self.items.iter().filter(move |item| item.parent == parent)
    }

    /// The action of the row `id`: what a click on it does.
    #[must_use]
    pub fn action(&self, id: i32) -> Option<&TrayAction> {
        self.items
            .iter()
            .find(|item| item.id == id)
            .and_then(|item| match &item.kind {
                FlatKind::Action { action, .. } | FlatKind::Radio { action, .. } => Some(action),
                FlatKind::Submenu { .. } | FlatKind::Separator => None,
            })
    }
}

/// `menu` as a [`FlatMenu`]: the same model always gives the same ids.
#[must_use]
pub fn flatten(menu: &[TrayItem]) -> FlatMenu {
    let mut flat = Flattener {
        items: Vec::new(),
        next_structural: STRUCTURAL_IDS,
    };
    flat.add(menu, ROOT_ID);
    FlatMenu { items: flat.items }
}

struct Flattener {
    items: Vec<FlatItem>,
    next_structural: i32,
}

impl Flattener {
    fn add(&mut self, menu: &[TrayItem], parent: i32) {
        for item in menu {
            let (kind, children) = match item {
                TrayItem::Action {
                    label,
                    action,
                    enabled,
                } => (
                    FlatKind::Action {
                        label: label.clone(),
                        action: action.clone(),
                        enabled: *enabled,
                    },
                    None,
                ),
                TrayItem::Radio {
                    label,
                    action,
                    checked,
                } => (
                    FlatKind::Radio {
                        label: label.clone(),
                        action: action.clone(),
                        checked: *checked,
                    },
                    None,
                ),
                TrayItem::Submenu { label, items } => (
                    FlatKind::Submenu {
                        label: label.clone(),
                    },
                    Some(items),
                ),
                TrayItem::Separator => (FlatKind::Separator, None),
            };
            let id = self.id_for(&kind);
            self.items.push(FlatItem { id, parent, kind });
            if let Some(children) = children {
                self.add(children, id);
            }
        }
    }

    /// The action's own id when no earlier row took it, else the next structural one.
    fn id_for(&mut self, kind: &FlatKind) -> i32 {
        let own = match kind {
            FlatKind::Action { action, .. } | FlatKind::Radio { action, .. } => action_id(action),
            FlatKind::Submenu { .. } | FlatKind::Separator => None,
        };
        match own {
            Some(id) if self.items.iter().all(|item| item.id != id) => id,
            _ => {
                let id = self.next_structural;
                self.next_structural = self.next_structural.saturating_add(1);
                id
            }
        }
    }
}

/// Where Windows keeps the theme switches, under `HKEY_CURRENT_USER`.
pub const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
/// The task bar's switch (1: light), which Electron's
/// `nativeTheme.shouldUseDarkColorsForSystemIntegratedUI` reads for the original.
pub const SYSTEM_USES_LIGHT_THEME: &str = "SystemUsesLightTheme";
/// The apps' switch (1: light); Windows before 1903 has only this one.
pub const APPS_USE_LIGHT_THEME: &str = "AppsUseLightTheme";

/// The theme value the icon follows: [`SYSTEM_USES_LIGHT_THEME`], else
/// [`APPS_USE_LIGHT_THEME`]; `None` when neither is a readable `REG_DWORD`.
#[must_use]
pub fn light_theme_value(registry: &dyn Registry) -> Option<u32> {
    [SYSTEM_USES_LIGHT_THEME, APPS_USE_LIGHT_THEME]
        .into_iter()
        .find_map(|name| registry.get_dword(PERSONALIZE_KEY, name).ok().flatten())
}

/// The icon's appearance on Windows (`resolveTrayIconAppearance`, `D/TrayIconImage.ts:30-39`):
/// the model's choice, and for a monochrome icon black on a light task bar (`value` not 0),
/// white on a dark one or when the value is unknown (the task bar's default).
#[must_use]
pub fn appearance_from_theme_value(model: TrayAppearance, value: Option<u32>) -> icon::Appearance {
    icon::Appearance::resolve(model, value.is_some_and(|value| value != 0))
}

/// What the native menu ids start with; `muda` numbers its own items without it.
const MENU_ID_PREFIX: &str = "flaxative-tray-";

/// The id a native menu row carries for the [`FlatItem::id`] `id`.
#[must_use]
pub fn menu_item_id(id: i32) -> String {
    format!("{MENU_ID_PREFIX}{id}")
}

/// The [`FlatItem::id`] of a native menu id made by [`menu_item_id`]; `None` for any other.
#[must_use]
pub fn parse_menu_item_id(text: &str) -> Option<i32> {
    let digits = text.strip_prefix(MENU_ID_PREFIX)?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// What a click on the native row `native_id` of `menu` does.
#[must_use]
pub fn menu_click(menu: &FlatMenu, native_id: &str) -> Option<TrayAction> {
    menu.action(parse_menu_item_id(native_id)?).cloned()
}

/// `label` for a Windows menu, which takes `&` as the mnemonic's mark: every `&` doubled, so
/// a channel name shows its ampersands.
#[must_use]
pub fn native_menu_label(label: &str) -> String {
    label.replace('&', "&&")
}

/// The longest tooltip the notification area shows: `NOTIFYICONDATAW::szTip` is 128 UTF-16
/// units with the terminating NUL.
const TOOLTIP_UNITS: usize = 127;

/// `tooltip` cut to what the notification area holds, never inside a character.
#[must_use]
pub fn native_tooltip(tooltip: &str) -> String {
    let mut units = 0;
    let mut out = String::new();
    for character in tooltip.chars() {
        units += character.len_utf16();
        if units > TOOLTIP_UNITS {
            break;
        }
        out.push(character);
    }
    out
}

/// The icon size for the notification area: the smallest of [`icon::SIZES`] that covers
/// `small_icon_metric` (`GetSystemMetrics(SM_CXSMICON)`, 16 at 100 % scale), the largest
/// above them, and 32 when the metric is unknown (Windows scales the picture down).
#[must_use]
pub fn notification_icon_size(small_icon_metric: i32) -> u32 {
    let Ok(metric) = u32::try_from(small_icon_metric) else {
        return 32;
    };
    if metric == 0 {
        return 32;
    }
    icon::SIZES
        .into_iter()
        .find(|size| *size >= metric)
        .unwrap_or(icon::SIZES[icon::SIZES.len() - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structural_ids_are_above_every_action() {
        assert!(i32::try_from(TrayAction::ALL.len()).expect("small") < STRUCTURAL_IDS);
        const { assert!(STRUCTURAL_IDS < ACCOUNT_IDS) };
    }
}

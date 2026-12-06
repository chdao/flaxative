//! The tray on Linux and the BSDs (Desktop shell 21, spec §6): a StatusNotifierItem with a
//! `com.canonical.dbusmenu` menu on the session bus, through `ksni` (the choice of Desktop
//! shell 2, see the crate's README).
//!
//! - The item: id `flaxative`, category `Communications`, title `Flaxative`, the icon as
//!   pixmaps at every size of [`icon::SIZES`] (no icon theme lookup), the model's tooltip, and
//!   the menu built from [`flatten`]. `ksni` runs it on its own thread and connection, diffs
//!   every update (only the properties that changed are signalled; a new row or a row gone
//!   is a new layout) and registers it again with a watcher that restarts.
//! - `Activate` (a click on the icon) is [`TrayEvent::Activate`] with the token the host gave
//!   through `ProvideXdgActivationToken`, if one came; a menu row is [`TrayEvent::Item`].
//! - Availability: a second connection watches `org.kde.StatusNotifierWatcher` (its owner,
//!   `IsStatusNotifierHostRegistered`, `StatusNotifierHostRegistered` / `…Unregistered`) from
//!   the moment the tray is made, before any icon is shown, and reports every change as
//!   [`TrayEvent::Availability`]. The item is registered whatever it says, so a host that
//!   appears later shows it without a restart (spec §6).
//!
//! Nothing here blocks on the host: `set` waits only for the item's own thread.

use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use flaxative_core::shell::tray::APP_NAME;
use flaxative_core::shell::{ActivationToken, TrayAvailability, TrayModel};
use futures_util::StreamExt;
use futures_util::future::{Either, select};
use futures_util::task::AtomicWaker;
use image::RgbaImage;
use ksni::blocking::TrayMethods;
use zbus::connection::Builder;
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant};

use super::icon::{self, Appearance};
use super::{FlatKind, FlatMenu, ROOT_ID, Tray, TrayError, TrayEvent, TraySink, flatten};

/// The item's `Id`: the application id, the Preview's its own (#1319).
pub const ITEM_ID: &str = crate::APP_ID;

/// The watcher's bus name and interface.
pub const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// How long a call to the watcher may take before it counts as failed.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// The clear margin on each side of a monochrome glyph in a Linux pixmap, as a share of the
/// pixmap (2 / 22, rounded to whole pixels). The original draws its glyph at 16 / 22
/// (`KDE_MONOCHROME_CANVAS_RATIO`, `D/TrayIconImage.ts:20,183-190,244-249`), which made
/// Flaxative's look smaller than the icons around it (#1538).
const MONO_MARGIN_RATIO: (u32, u32) = (2, 22);

/// The tray on the session bus.
pub struct SniTray {
    sink: TraySink,
    /// The item, from the first `set` to `remove`.
    item: Option<ksni::blocking::Handle<SniItem>>,
    /// The model the item shows.
    shown: Option<TrayModel>,
    /// Stops the availability watch when the tray goes.
    watch: Arc<Stop>,
}

impl std::fmt::Debug for SniTray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SniTray")
            .field("item", &self.item.is_some())
            .finish_non_exhaustive()
    }
}

impl SniTray {
    /// The tray on the session bus (`DBUS_SESSION_BUS_ADDRESS`). Starts watching for a watcher
    /// and a host at once: the first [`TrayEvent::Availability`] comes from that thread.
    #[must_use]
    pub fn new(sink: TraySink) -> Self {
        let watch = Arc::new(Stop::default());
        let thread_sink = Arc::clone(&sink);
        let thread_stop = Arc::clone(&watch);
        let spawned = std::thread::Builder::new()
            .name("tray-availability".to_owned())
            .spawn(move || zbus::block_on(watch_availability(&thread_sink, &thread_stop)));
        if let Err(error) = spawned {
            tracing::warn!(%error, "cannot start the tray availability watch");
            sink(TrayEvent::Availability(TrayAvailability::NoWatcher));
        }
        Self {
            sink,
            item: None,
            shown: None,
            watch,
        }
    }
}

impl Tray for SniTray {
    fn set(&mut self, model: &TrayModel) -> Result<(), TrayError> {
        if let Some(item) = self.item.as_ref().filter(|item| !item.is_closed()) {
            if self.shown.as_ref() == Some(model) {
                return Ok(());
            }
            let model = model.clone();
            item.update(move |item| item.apply(model))
                .ok_or_else(|| TrayError::Failed("the tray item stopped".to_owned()))?;
        } else {
            let item = SniItem::new(model.clone(), Arc::clone(&self.sink))
                // Registered without a watcher or a host: one that appears later shows it.
                .assume_sni_available(true)
                .spawn()
                .map_err(|error| TrayError::Failed(error.to_string()))?;
            self.item = Some(item);
        }
        self.shown = Some(model.clone());
        Ok(())
    }

    fn remove(&mut self) {
        self.shown = None;
        if let Some(item) = self.item.take() {
            // Closing the item's connection gives its name up: the watcher drops it.
            item.shutdown().wait();
        }
    }
}

impl Drop for SniTray {
    fn drop(&mut self) {
        self.remove();
        self.watch.stop();
    }
}

/// What `ksni` serves: the model, its flat menu and the rendered pixmaps.
struct SniItem {
    model: TrayModel,
    menu: FlatMenu,
    pixmaps: Vec<ksni::Icon>,
    sink: TraySink,
}

impl SniItem {
    fn new(model: TrayModel, sink: TraySink) -> Self {
        Self {
            menu: flatten(&model.menu),
            pixmaps: pixmaps(appearance(&model), model.indicator),
            model,
            sink,
        }
    }

    /// Takes `model`; the pixmaps are drawn again only when the icon changed.
    fn apply(&mut self, model: TrayModel) {
        if appearance(&model) != appearance(&self.model) || model.indicator != self.model.indicator
        {
            self.pixmaps = pixmaps(appearance(&model), model.indicator);
        }
        self.menu = flatten(&model.menu);
        self.model = model;
    }

    /// The row `id` was clicked.
    fn clicked(&self, id: i32) {
        if let Some(action) = self.menu.action(id) {
            (self.sink)(TrayEvent::Item(action.clone()));
        }
    }
}

/// The icon's appearance on Linux: no light task bar is detected, so a monochrome icon is
/// white (`resolveTrayIconAppearance` with `darkSystemUI` unknown).
fn appearance(model: &TrayModel) -> Appearance {
    Appearance::resolve(model.appearance, false)
}

impl ksni::Tray for SniItem {
    fn id(&self) -> String {
        ITEM_ID.to_owned()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::Communications
    }

    fn title(&self) -> String {
        APP_NAME.to_owned()
    }

    fn status(&self) -> ksni::Status {
        ksni::Status::Active
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.pixmaps.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.model.tooltip.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let token = ksni::current_xdg_activation_token().map(ActivationToken::new);
        (self.sink)(TrayEvent::Activate { token });
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        menu_items(&self.menu, ROOT_ID)
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        // Keep the item: the watcher may come (back). The availability watch reports it.
        true
    }
}

/// The rows under `parent` as `ksni` items. A run of radio rows is one radio group.
fn menu_items(menu: &FlatMenu, parent: i32) -> Vec<ksni::MenuItem<SniItem>> {
    use ksni::menu::{RadioGroup, RadioItem, StandardItem, SubMenu};

    let rows: Vec<_> = menu.children(parent).collect();
    let mut items = Vec::with_capacity(rows.len());
    let mut index = 0;
    while let Some(row) = rows.get(index) {
        index += 1;
        let id = row.id;
        match &row.kind {
            FlatKind::Action { label, enabled, .. } => items.push(
                StandardItem {
                    label: escape_label(label),
                    enabled: *enabled,
                    activate: Box::new(move |item: &mut SniItem| item.clicked(id)),
                    ..Default::default()
                }
                .into(),
            ),
            FlatKind::Radio { .. } => {
                let mut ids = Vec::new();
                let mut options = Vec::new();
                // Nothing checked: an index past the end checks no row.
                let mut selected = usize::MAX;
                for row in std::iter::once(*row).chain(
                    rows[index..]
                        .iter()
                        .copied()
                        .take_while(|row| matches!(row.kind, FlatKind::Radio { .. })),
                ) {
                    if let FlatKind::Radio { label, checked, .. } = &row.kind {
                        if *checked && selected == usize::MAX {
                            selected = ids.len();
                        }
                        ids.push(row.id);
                        options.push(RadioItem {
                            label: escape_label(label),
                            ..Default::default()
                        });
                    }
                }
                index += ids.len() - 1;
                items.push(
                    RadioGroup {
                        selected,
                        select: Box::new(move |item: &mut SniItem, chosen| {
                            if let Some(id) = ids.get(chosen) {
                                item.clicked(*id);
                            }
                        }),
                        options,
                    }
                    .into(),
                );
            }
            FlatKind::Submenu { label } => items.push(
                SubMenu {
                    label: escape_label(label),
                    submenu: menu_items(menu, id),
                    ..Default::default()
                }
                .into(),
            ),
            FlatKind::Separator => items.push(ksni::MenuItem::Separator),
        }
    }
    items
}

/// A label as dbusmenu shows it literally: `_` marks the access key there, `__` is an
/// underscore (a channel named `my_room` must not lose its underscore).
#[must_use]
pub fn escape_label(label: &str) -> String {
    label.replace('_', "__")
}

/// The icon at every size of [`icon::SIZES`], as `IconPixmap` wants it.
fn pixmaps(appearance: Appearance, indicator: bool) -> Vec<ksni::Icon> {
    icon::SIZES
        .iter()
        .map(|&size| to_argb(&linux_icon(appearance, indicator, size)))
        .collect()
}

/// The icon at `size` for a Linux panel: a monochrome glyph drawn a little smaller and
/// centred, with its dot, as the original's `addMonochromeTrayMargins` (panels draw a pixmap
/// edge to edge, so a full-size glyph looks bigger than the icons around it); a coloured one
/// as it is (the logo is a disc, which already leaves its corners clear).
#[must_use]
pub fn linux_icon(appearance: Appearance, indicator: bool, size: u32) -> RgbaImage {
    linux_icon_with(icon::MONO_GLYPH, appearance, indicator, size)
}

/// [`linux_icon`] with the monochrome glyph `glyph`.
#[must_use]
pub fn linux_icon_with(
    glyph: icon::MonoGlyph,
    appearance: Appearance,
    indicator: bool,
    size: u32,
) -> RgbaImage {
    if appearance == Appearance::Colored {
        return icon::render(appearance, indicator, size);
    }
    let (margin, canvas) = MONO_MARGIN_RATIO;
    let inset = (size * margin + canvas / 2) / canvas;
    let inner = size.saturating_sub(2 * inset);
    let drawn = icon::render_with(glyph, appearance, indicator, inner);
    let mut image = RgbaImage::new(size, size);
    image::imageops::replace(&mut image, &drawn, i64::from(inset), i64::from(inset));
    image
}

/// `image` as an SNI pixmap: ARGB32 in network byte order, straight alpha.
#[must_use]
pub fn to_argb(image: &RgbaImage) -> ksni::Icon {
    let mut data = Vec::with_capacity(image.as_raw().len());
    for pixel in image.pixels() {
        let [r, g, b, a] = pixel.0;
        data.extend_from_slice(&[a, r, g, b]);
    }
    ksni::Icon {
        width: i32::try_from(image.width()).unwrap_or(i32::MAX),
        height: i32::try_from(image.height()).unwrap_or(i32::MAX),
        data,
    }
}

/// What the watcher's state means for the tray (spec §6).
#[must_use]
pub fn availability(watcher: bool, host_registered: Option<bool>) -> TrayAvailability {
    match (watcher, host_registered) {
        (false, _) => TrayAvailability::NoWatcher,
        (true, Some(true)) => TrayAvailability::Available,
        // A watcher that does not answer is not trusted with the window: without a host the
        // window must stay reachable (close quits).
        (true, Some(false) | None) => TrayAvailability::NoHost,
    }
}

/// Reports the availability now and on every change, until `stop` or the bus goes.
async fn watch_availability(sink: &TraySink, stop: &Stop) {
    let report = |now: TrayAvailability, last: &mut Option<TrayAvailability>| {
        if *last != Some(now) {
            *last = Some(now);
            sink(TrayEvent::Availability(now));
        }
    };
    let mut last = None;
    let (connection, mut events) = match subscribe().await {
        Ok(subscribed) => subscribed,
        Err(error) => {
            tracing::debug!(%error, "no session bus for the tray");
            report(TrayAvailability::NoWatcher, &mut last);
            return;
        }
    };
    loop {
        report(probe(&connection).await, &mut last);
        let next = pin!(events.next());
        match select(next, StopFuture(stop)).await {
            Either::Left((Some(_), _)) => {}
            // The bus went away: no tray can be shown any more.
            Either::Left((None, _)) => {
                report(TrayAvailability::NoWatcher, &mut last);
                return;
            }
            Either::Right(((), _)) => return,
        }
    }
}

/// A connection to the session bus and the watcher's signals on it: its owner changing, and
/// a host registering or going.
async fn subscribe() -> zbus::Result<(
    Connection,
    impl futures_util::Stream<Item = zbus::Result<zbus::Message>> + Unpin,
)> {
    let connection = Builder::session()
        .method_timeout(CALL_TIMEOUT)
        .build()
        .await?;
    let owner = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .add_arg(WATCHER)
        .build()?;
    let hosts = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(WATCHER)
        .path(WATCHER_PATH)
        .build()?;
    let owner = MessageStream::for_match_rule(owner, &connection, None).await?;
    let hosts = MessageStream::for_match_rule(hosts, &connection, None).await?;
    Ok((connection, futures_util::stream::select(owner, hosts)))
}

/// Asks the bus whether a watcher runs and the watcher whether a host is registered.
async fn probe(connection: &Connection) -> TrayAvailability {
    let watcher = async {
        let dbus = zbus::fdo::DBusProxy::new(connection).await.ok()?;
        let name = zbus::names::BusName::try_from(WATCHER).ok()?;
        dbus.name_has_owner(name).await.ok()
    }
    .await
    .unwrap_or(false);
    if !watcher {
        return availability(false, None);
    }
    let host = async {
        let reply = connection
            .call_method(
                Some(WATCHER),
                WATCHER_PATH,
                Some(PROPERTIES),
                "Get",
                &(WATCHER, "IsStatusNotifierHostRegistered"),
            )
            .await
            .map_err(|error| tracing::debug!(%error, "IsStatusNotifierHostRegistered not read"))
            .ok()?;
        let value: OwnedVariant = reply.body().deserialize().ok()?;
        as_bool(&value)
    }
    .await;
    availability(true, host)
}

fn as_bool(value: &Variant<'_>) -> Option<bool> {
    match value {
        Variant::Bool(flag) => Some(*flag),
        Variant::Variant(inner) => as_bool(inner),
        _ => None,
    }
}

/// Tells the availability watch to end.
#[derive(Default)]
struct Stop {
    stopped: AtomicBool,
    waker: AtomicWaker,
}

impl Stop {
    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.waker.wake();
    }
}

/// Ready once [`Stop::stop`] was called.
struct StopFuture<'a>(&'a Stop);

impl Future for StopFuture<'_> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        self.0.waker.register(cx.waker());
        if self.0.stopped.load(Ordering::Acquire) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixmaps_are_argb_in_network_order() {
        let mut image = RgbaImage::new(2, 1);
        image.put_pixel(0, 0, image::Rgba([1, 2, 3, 4]));
        image.put_pixel(1, 0, image::Rgba([5, 6, 7, 8]));
        let icon = to_argb(&image);
        assert_eq!((icon.width, icon.height), (2, 1));
        assert_eq!(icon.data, [4, 1, 2, 3, 8, 5, 6, 7]);
    }

    #[test]
    fn a_mono_glyph_keeps_a_margin_and_a_coloured_icon_fills() {
        // #1538: a 2 / 22 margin on each side (the original's 16 / 22 made the glyph look
        // smaller than the icons around it), rounded to whole pixels.
        for (size, margin) in [(16, 1), (22, 2), (24, 2), (32, 3), (48, 4), (64, 6)] {
            let mono = linux_icon(Appearance::White, false, size);
            assert_eq!(mono.dimensions(), (size, size));
            let inner = size - 2 * margin;
            for (x, y, pixel) in mono.enumerate_pixels() {
                let outside =
                    x < margin || y < margin || x >= margin + inner || y >= margin + inner;
                if outside {
                    assert_eq!(pixel.0[3], 0, "{size}: ({x}, {y}) is in the margin");
                }
            }
            // The glyph reaches the margin on its longer side.
            let rows: Vec<u32> = mono
                .enumerate_pixels()
                .filter(|(_, _, pixel)| pixel.0[3] > 0)
                .map(|(_, y, _)| y)
                .collect();
            assert_eq!(rows.iter().min(), Some(&margin), "{size}");
            assert_eq!(rows.iter().max(), Some(&(margin + inner - 1)), "{size}");
            assert_eq!(
                mono,
                {
                    let mut padded = RgbaImage::new(size, size);
                    image::imageops::replace(
                        &mut padded,
                        &icon::render(Appearance::White, false, inner),
                        i64::from(margin),
                        i64::from(margin),
                    );
                    padded
                },
                "{size}"
            );
            assert_eq!(
                linux_icon(Appearance::Colored, true, size),
                icon::render(Appearance::Colored, true, size)
            );
        }
    }

    #[test]
    fn underscores_are_kept() {
        assert_eq!(escape_label("my_room"), "my__room");
        assert_eq!(escape_label("Quit Flaxative"), "Quit Flaxative");
    }

    #[test]
    fn availability_needs_a_watcher_and_a_host() {
        assert_eq!(availability(false, None), TrayAvailability::NoWatcher);
        assert_eq!(availability(false, Some(true)), TrayAvailability::NoWatcher);
        assert_eq!(availability(true, Some(false)), TrayAvailability::NoHost);
        assert_eq!(availability(true, None), TrayAvailability::NoHost);
        assert_eq!(availability(true, Some(true)), TrayAvailability::Available);
    }

    #[test]
    fn radio_rows_become_one_group() {
        use flaxative_core::shell::{TrayAction, TrayItem};
        use fluxer_proto::UserStatus;

        let radio = |label: &str, status, checked| TrayItem::Radio {
            label: label.to_owned(),
            action: TrayAction::SetStatus(status),
            checked,
        };
        let menu = flatten(&[
            TrayItem::Submenu {
                label: "Status".to_owned(),
                items: vec![
                    radio("Online", UserStatus::Online, false),
                    radio("Idle", UserStatus::Idle, true),
                ],
            },
            TrayItem::Separator,
        ]);
        let items = menu_items(&menu, ROOT_ID);
        assert_eq!(items.len(), 2);
        let ksni::MenuItem::SubMenu(status) = &items[0] else {
            panic!("a submenu first");
        };
        let [ksni::MenuItem::RadioGroup(group)] = status.submenu.as_slice() else {
            panic!("one radio group");
        };
        assert_eq!(group.selected, 1);
        assert_eq!(group.options.len(), 2);
        assert!(matches!(items[1], ksni::MenuItem::Separator));
    }

    #[test]
    fn accounts_submenu_is_drawn() {
        use flaxative_core::AccountKey;
        use flaxative_core::shell::{TrayAction, TrayItem};

        let account = |n: u32, checked| TrayItem::Radio {
            label: format!("host_{n}"),
            action: TrayAction::Account(AccountKey::from_stored(n).expect("a key")),
            checked,
        };
        let menu = flatten(&[TrayItem::Submenu {
            label: "Accounts".to_owned(),
            items: vec![
                account(1, false),
                account(2, true),
                TrayItem::Separator,
                TrayItem::Action {
                    label: "Add an account".to_owned(),
                    action: TrayAction::AddAccount,
                    enabled: true,
                },
            ],
        }]);
        let items = menu_items(&menu, ROOT_ID);
        let [ksni::MenuItem::SubMenu(accounts)] = items.as_slice() else {
            panic!("one submenu");
        };
        assert_eq!(accounts.label, "Accounts");
        let [
            ksni::MenuItem::RadioGroup(group),
            ksni::MenuItem::Separator,
            ksni::MenuItem::Standard(add),
        ] = accounts.submenu.as_slice()
        else {
            panic!("the accounts, a separator and \"Add an account\"");
        };
        assert_eq!(group.selected, 1);
        assert_eq!(group.options[0].label, "host__1");
        assert_eq!(add.label, "Add an account");
    }
}

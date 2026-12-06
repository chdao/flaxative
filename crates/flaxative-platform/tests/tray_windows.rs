//! Desktop shell 22: what the Windows tray decides without Win32, tested on every OS: the icon's
//! appearance from the theme value in the registry, and the ids, labels and tooltip its native
//! menu and icon get. The Windows-only part checks that the back end is the system's tray; an
//! opt-in test (`FLUXER_DESKTOP_TESTS=1`, Windows) shows the icon for a person to click.

use flaxative_core::shell::{TrayAction, TrayAppearance, TrayItem, TrayModel};
use flaxative_platform::desktop_entry::registry::{MemoryRegistry, Registry};
use flaxative_platform::tray::icon::Appearance;
use flaxative_platform::tray::{
    APPS_USE_LIGHT_THEME, PERSONALIZE_KEY, SYSTEM_USES_LIGHT_THEME, action_id, flatten,
    light_theme_value, menu_click, menu_item_id, native_menu_label, native_tooltip,
    notification_icon_size, parse_menu_item_id,
};
use fluxer_proto::UserStatus;

fn model() -> TrayModel {
    TrayModel {
        tooltip: "Flaxative".to_owned(),
        indicator: false,
        appearance: TrayAppearance::Mono,
        menu: vec![
            TrayItem::Action {
                label: "Show Flaxative".to_owned(),
                action: TrayAction::ShowWindow,
                enabled: true,
            },
            TrayItem::Action {
                label: "Open settings".to_owned(),
                action: TrayAction::OpenSettings,
                enabled: true,
            },
            TrayItem::Separator,
            TrayItem::Submenu {
                label: "Status".to_owned(),
                items: vec![
                    TrayItem::Radio {
                        label: "Online".to_owned(),
                        action: TrayAction::SetStatus(UserStatus::Online),
                        checked: true,
                    },
                    TrayItem::Radio {
                        label: "Idle".to_owned(),
                        action: TrayAction::SetStatus(UserStatus::Idle),
                        checked: false,
                    },
                ],
            },
            TrayItem::Separator,
            TrayItem::Action {
                label: "Disconnect from \u{2068}Tom & Jerry\u{2069}".to_owned(),
                action: TrayAction::DisconnectVoice,
                enabled: true,
            },
            TrayItem::Separator,
            TrayItem::Action {
                label: "Quit Flaxative".to_owned(),
                action: TrayAction::Quit,
                enabled: true,
            },
        ],
        accounts: Vec::new(),
    }
}

#[test]
fn appearance_from_theme_value() {
    use flaxative_platform::tray::appearance_from_theme_value as resolve;

    // "Use colored tray icon" wins over the theme.
    for value in [None, Some(0), Some(1)] {
        assert_eq!(resolve(TrayAppearance::Colored, value), Appearance::Colored);
    }
    // A light task bar (the value is 1) gets the black glyph, a dark one the white glyph.
    assert_eq!(resolve(TrayAppearance::Mono, Some(1)), Appearance::Black);
    assert_eq!(resolve(TrayAppearance::Mono, Some(0)), Appearance::White);
    // Any non-zero DWORD means light, as Windows reads it.
    assert_eq!(resolve(TrayAppearance::Mono, Some(7)), Appearance::Black);
    // Without a value (older Windows, an unreadable key) the task bar is dark.
    assert_eq!(resolve(TrayAppearance::Mono, None), Appearance::White);

    // The value comes from the task bar's switch, `SystemUsesLightTheme` (Electron's
    // `shouldUseDarkColorsForSystemIntegratedUI`), and from the apps' one where Windows has
    // no separate task bar switch.
    let registry = MemoryRegistry::default();
    assert_eq!(light_theme_value(&registry), None);
    registry.set_dword(PERSONALIZE_KEY, APPS_USE_LIGHT_THEME, 1);
    assert_eq!(light_theme_value(&registry), Some(1));
    registry.set_dword(PERSONALIZE_KEY, SYSTEM_USES_LIGHT_THEME, 0);
    assert_eq!(light_theme_value(&registry), Some(0));
    assert_eq!(
        resolve(TrayAppearance::Mono, light_theme_value(&registry)),
        Appearance::White,
    );
    // A value of another type is no value.
    let registry = MemoryRegistry::default();
    registry
        .set_string(PERSONALIZE_KEY, SYSTEM_USES_LIGHT_THEME, "1")
        .expect("memory");
    assert_eq!(light_theme_value(&registry), None);
    assert_eq!(
        registry
            .get_dword(PERSONALIZE_KEY, SYSTEM_USES_LIGHT_THEME)
            .map_err(|error| error.kind()),
        Err(std::io::ErrorKind::InvalidData),
    );
}

#[test]
fn menu_ids_stable() {
    let flat = flatten(&model().menu);
    // The same model gives the same native ids, every time.
    let ids: Vec<String> = flat
        .items()
        .iter()
        .map(|item| menu_item_id(item.id))
        .collect();
    let again: Vec<String> = flatten(&model().menu)
        .items()
        .iter()
        .map(|item| menu_item_id(item.id))
        .collect();
    assert_eq!(ids, again);
    // An action's native id carries its place in `TrayAction::ALL` (append-only), so a row
    // keeps its id while the rows around it come and go.
    assert_eq!(
        menu_item_id(action_id(&TrayAction::Quit).expect("listed")),
        "flaxative-tray-15"
    );
    assert_eq!(menu_item_id(1), "flaxative-tray-1");
    // Every id parses back, and a click on it is the row's action.
    for item in flat.items() {
        assert_eq!(parse_menu_item_id(&menu_item_id(item.id)), Some(item.id));
        assert_eq!(
            menu_click(&flat, &menu_item_id(item.id)),
            flat.action(item.id).cloned()
        );
    }
    assert_eq!(
        menu_click(
            &flat,
            &menu_item_id(action_id(&TrayAction::Quit).expect("listed"))
        ),
        Some(TrayAction::Quit)
    );
    assert_eq!(
        menu_click(
            &flat,
            &menu_item_id(action_id(&TrayAction::SetStatus(UserStatus::Idle)).expect("listed"))
        ),
        Some(TrayAction::SetStatus(UserStatus::Idle))
    );
    // Ids of other menus (`muda` numbers its own items) and rows not in this menu do nothing.
    for foreign in [
        "",
        "1",
        "flaxative-tray-",
        "flaxative-tray-x",
        "flaxative-tray--1",
        "flaxative-tray-+1",
        "flaxative-tray-99999999999",
        "other-15",
    ] {
        assert_eq!(parse_menu_item_id(foreign), None, "{foreign:?}");
        assert_eq!(menu_click(&flat, foreign), None, "{foreign:?}");
    }
    let to_update = menu_item_id(action_id(&TrayAction::UpdateNow).expect("listed"));
    assert_eq!(menu_click(&flat, &to_update), None);
}

#[test]
fn native_labels_show_ampersands() {
    // Windows menus take `&` as a mnemonic; a channel name keeps its ampersand.
    assert_eq!(native_menu_label("Tom & Jerry"), "Tom && Jerry");
    assert_eq!(native_menu_label("&&"), "&&&&");
    assert_eq!(native_menu_label("Open settings"), "Open settings");
}

#[test]
fn native_tooltip_fits_the_notification_area() {
    // `NOTIFYICONDATAW::szTip` holds 128 UTF-16 units with the terminating NUL.
    assert_eq!(native_tooltip("Flaxative"), "Flaxative");
    let long = "a".repeat(300);
    assert_eq!(native_tooltip(&long).encode_utf16().count(), 127);
    // Never cut through a character.
    let wide = "😀".repeat(100);
    let cut = native_tooltip(&wide);
    assert_eq!(cut.encode_utf16().count(), 126);
    assert!(cut.chars().all(|c| c == '😀'));
}

#[test]
fn notification_icon_size_follows_the_small_icon_metric() {
    // The smallest rendered size that covers the metric (Windows scales it down).
    assert_eq!(notification_icon_size(16), 16);
    assert_eq!(notification_icon_size(20), 22);
    assert_eq!(notification_icon_size(24), 24);
    assert_eq!(notification_icon_size(32), 32);
    assert_eq!(notification_icon_size(40), 48);
    assert_eq!(notification_icon_size(64), 64);
    assert_eq!(notification_icon_size(128), 64);
    // A failed `GetSystemMetrics` returns 0.
    assert_eq!(notification_icon_size(0), 32);
    assert_eq!(notification_icon_size(-4), 32);
}

/// The system's tray on Windows is the `tray-icon` back end, which is a `Tray`.
#[cfg(windows)]
#[test]
fn windows_tray_is_the_system_tray() {
    fn is_tray<T: flaxative_platform::tray::Tray>() {}
    is_tray::<flaxative_platform::tray::windows::WindowsTray>();
    let _: fn(flaxative_platform::tray::TraySink) -> Box<dyn flaxative_platform::tray::Tray> =
        flaxative_platform::tray::system_tray;
}

/// Opt-in (`FLUXER_DESKTOP_TESTS=1`, Windows): shows the icon with a menu; a person clicks the
/// icon, then "Quit Flaxative" in its menu, within 60 seconds.
#[cfg(windows)]
#[test]
fn tray_click_round_trip() {
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use flaxative_platform::tray::{TrayEvent, TraySink};

    if std::env::var("FLUXER_DESKTOP_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped (FLUXER_DESKTOP_TESTS is not 1)");
        return;
    }
    let (sender, events) = mpsc::channel();
    let sink: TraySink = Arc::new(move |event| {
        let _ = sender.send(event);
    });
    let mut tray = flaxative_platform::tray::system_tray(sink);
    tray.set(&model()).expect("the tray takes the model");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let mut clicked = false;
    let mut quit = false;
    while !(clicked && quit) {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        match events.recv_timeout(left) {
            Ok(TrayEvent::Activate { .. }) => clicked = true,
            Ok(TrayEvent::Item(TrayAction::Quit)) => quit = true,
            Ok(_) => {}
            Err(_) => panic!("no click on the icon and on Quit within 60 s"),
        }
    }
    tray.remove();
}

//! The banner of a session whose local storage keeps nothing (review of #1278, F4): above
//! the screen while the runtime reports a problem, absent otherwise. No screenshot.

use fluxer_core::selectors::{ACCOUNT_FILE_NOTICE, UNREADABLE_NOTICE, UPGRADE_FAILED_NOTICE};
use fluxer_core::shell::StorageProblem;
use fluxer_core::{App, CoreConfig, CoreEvent, ShellEvent};
use fluxer_ui::screens::storage_notice;
use url::Url;

mod headless;
use headless::Harness;

const SCREEN: &str = "the screen below";

fn texts_of(app: &App) -> Vec<String> {
    let mut harness = Harness::new();
    let screen: fluxer_ui::Element<'_, ()> = iced::widget::text(SCREEN).into();
    let mut frame = harness.frame(storage_notice::over(screen, app));
    harness.texts(&mut frame)
}

#[test]
fn the_banner_shows_above_the_screen_only_while_storage_is_read_only() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("http://127.0.0.1:4567/").expect("instance URL"),
    ));
    assert_eq!(texts_of(&app), [SCREEN]);

    app.apply(CoreEvent::Shell(ShellEvent::StorageProblem(Some(
        StorageProblem::UpgradeFailed,
    ))));
    assert_eq!(texts_of(&app), [UPGRADE_FAILED_NOTICE, SCREEN]);

    app.apply(CoreEvent::Shell(ShellEvent::StorageProblem(Some(
        StorageProblem::SettingsUnreadable,
    ))));
    assert_eq!(texts_of(&app), [UNREADABLE_NOTICE, SCREEN]);

    app.apply(CoreEvent::Shell(ShellEvent::StorageProblem(Some(
        StorageProblem::AccountFileUnreadable,
    ))));
    assert_eq!(texts_of(&app), [ACCOUNT_FILE_NOTICE, SCREEN]);

    app.apply(CoreEvent::Shell(ShellEvent::StorageProblem(None)));
    assert_eq!(texts_of(&app), [SCREEN]);
}

//! Settings → Themes, "This account" (multi-instance plan, decision 11 and Task 23; spec
//! §6.5; the original's `ThisAccountSection.tsx`): the section shows only with several
//! accounts, for the account in front. For the appearance account (the first in rail order)
//! it holds "Sync theme across devices"; for any other it is "Use the desktop app theme for
//! this account", on and disabled, with "The window follows {label}.".
//!
//! The store is the fixtures' account driven through `App::apply`; the machine says what the
//! client says of the accounts (their briefs, the one in front, the appearance account), as
//! `Client` keeps it. The views run through iced's widget protocol with the software
//! renderer.

use std::sync::Arc;

use flaxative_core::machine::{AccountBrief, AccountHealth, AppearanceSource};
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::appearance::AppearanceAction;
use flaxative_core::{AccountKey, ApiResult, App, CoreConfig, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::screens::settings::themes::{self, ThisAccount};
use flaxative_ui::screens::settings::{self, Message, Outcome, State};
use fluxer_proto::{GatewayEvent, Theme as ThemeChoice};
use iced::{Point, mouse};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

mod headless;
use headless::Harness;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The second account's label, as the rail would label it.
const SECOND_LABEL: &str = "elsewhere.example";

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

/// Logged in as charlie with the local settings loaded, Settings → Themes open.
fn themes_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("made up"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let frame: Value = serde_json::from_str(READY).expect("fixture frame");
    let ready = GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("typed dispatch");
    app.apply(CoreEvent::Gateway(ready));
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Themes,
    ))));
    app
}

fn brief(n: u32, label: &str) -> AccountBrief {
    AccountBrief {
        key: key(n),
        label: label.to_owned(),
        tooltip: None,
        health: AccountHealth::Online,
        collapsed: false,
    }
}

/// [`themes_app`] as the account `front` of two (`a1` on `fluxer.example`, the appearance
/// account; `a2` on [`SECOND_LABEL`]): what the client keeps in the machine.
fn of_two(front: u32) -> App {
    let mut app = themes_app();
    let values = settings_pages::own_appearance(&app);
    let machine = Arc::make_mut(&mut app.machine);
    machine.accounts = vec![brief(1, "fluxer.example"), brief(2, SECOND_LABEL)];
    machine.front = Some(key(front));
    machine.appearance = AppearanceSource {
        account: Some(key(1)),
        values,
    };
    app
}

fn texts(app: &App) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view_with(app, &State::default()));
    harness.texts(&mut frame)
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

/// Every page message (the sidebar's are left out) that a click anywhere on the row of the
/// text `label` publishes: the row, from its label down to the text `until` that follows it,
/// is swept across the page.
fn row_clicks(app: &App, label: &str, until: &str) -> Vec<Message> {
    let mut harness = Harness::new();
    let width = harness.size().width;
    let (left, top, bottom) = {
        let mut frame = harness.frame(settings::view_with(app, &State::default()));
        let placed = harness.placed(&mut frame);
        let find = |wanted: &str| {
            placed
                .iter()
                .find(|(text, _)| text == wanted)
                .map(|(_, bounds)| *bounds)
                .unwrap_or_else(|| panic!("{wanted} is drawn: {placed:?}"))
        };
        let (row, next) = (find(label), find(until));
        (row.x, row.y, next.y)
    };
    let mut published = Vec::new();
    let mut y = top;
    while y < bottom {
        let mut x = left;
        while x < width {
            let mut frame = harness.frame(settings::view_with(app, &State::default()));
            published.extend(
                harness
                    .click(&mut frame, Point::new(x, y), mouse::Button::Left)
                    .into_iter()
                    .filter(|message| matches!(message, Message::Themes(_))),
            );
            x += 8.0;
        }
        y += 6.0;
    }
    published
}

#[test]
fn this_account_section_only_with_several() {
    // One account: nothing changes (multi-instance spec §1).
    let one = themes_app();
    assert_eq!(themes::this_account(&one), None);
    let seen = texts(&one);
    assert!(!has(&seen, themes::THIS_ACCOUNT), "{seen:?}");
    assert!(!has(&seen, themes::USE_DESKTOP_APP_THEME), "{seen:?}");
    assert!(has(&seen, themes::SYNC_THEME), "{seen:?}");

    // Several, the appearance account in front: "This account" holds the sync row, before
    // "Base theme", as the original orders the two sections.
    let first = of_two(1);
    assert_eq!(themes::this_account(&first), Some(ThisAccount::Sync));
    let seen = texts(&first);
    let at = |wanted: &str| {
        seen.iter()
            .position(|text| text == wanted)
            .unwrap_or_else(|| panic!("{wanted}: {seen:?}"))
    };
    assert!(at(themes::THIS_ACCOUNT) < at(themes::SYNC_THEME));
    assert!(at(themes::SYNC_THEME) < at(themes::BASE_THEME));
    assert_eq!(
        seen.iter()
            .filter(|text| *text == themes::SYNC_THEME)
            .count(),
        1,
        "the sync row moved, it is not drawn twice"
    );
    assert!(!has(&seen, themes::USE_DESKTOP_APP_THEME));
    // Its switch still answers.
    assert!(
        row_clicks(&first, themes::SYNC_THEME, themes::BASE_THEME)
            .contains(&Message::Themes(themes::Message::Sync(false))),
        "the sync switch flips"
    );

    // A one-account machine that names its one account is still one account.
    let mut alone = themes_app();
    Arc::make_mut(&mut alone.machine).accounts = vec![brief(1, "fluxer.example")];
    assert_eq!(themes::this_account(&alone), None);
}

#[test]
fn other_account_row_is_on_and_disabled_with_the_hint() {
    let other = of_two(2);
    assert_eq!(
        themes::this_account(&other),
        Some(ThisAccount::FollowsWindow {
            label: "fluxer.example".to_owned()
        })
    );
    assert_eq!(
        themes::follows_hint("fluxer.example"),
        "The window follows fluxer.example."
    );
    let seen = texts(&other);
    let at = |wanted: &str| {
        seen.iter()
            .position(|text| text == wanted)
            .unwrap_or_else(|| panic!("{wanted}: {seen:?}"))
    };
    assert!(at(themes::THIS_ACCOUNT) < at(themes::USE_DESKTOP_APP_THEME));
    assert!(at(themes::USE_DESKTOP_APP_THEME) < at("The window follows fluxer.example."));
    assert!(at("The window follows fluxer.example.") < at(themes::BASE_THEME));
    // The sync switch is the appearance account's: not here.
    assert!(!has(&seen, themes::SYNC_THEME), "{seen:?}");

    // Disabled: no click on its row does anything.
    let clicks = row_clicks(&other, themes::USE_DESKTOP_APP_THEME, themes::BASE_THEME);
    assert!(clicks.is_empty(), "{clicks:?}");

    // A swatch still picks, for the appearance account (the client routes it, plan decision
    // 11): the page sends the same pick as with one account.
    let mut state = State::default();
    let message = Message::Themes(themes::Message::Pick(ThemeChoice::Coal));
    settings::apply_local(&mut state, &message);
    match settings::update_with(&mut state, message, &other) {
        Outcome::Action(action) => assert!(
            matches!(
                action,
                UserAction::Settings(SettingsAction::Appearance(AppearanceAction::SetTheme(
                    ThemeChoice::Coal
                )))
            ),
            "{action:?}"
        ),
        other => panic!("expected the pick, got {other:?}"),
    }
}

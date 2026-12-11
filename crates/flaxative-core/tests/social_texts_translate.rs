//! The core's social, menu, presence, profile and settings texts follow the interface
//! language (i18n plan, Task 25): settings tab and section names, the friend confirms and
//! errors, the friends page, the context menus and their mute row, statuses, the composer's
//! barriers, the profile and its editor, the update lines, with their plurals. English is
//! pinned by the existing tests; these run under a test catalogue, each on its own thread's
//! language (`with_catalogue`).

use std::sync::LazyLock;
use std::time::Duration;

use flaxative_core::chat::Confirm;
use flaxative_core::event::{ApiResult, CoreEvent, MuteTarget, SettingsTab, UserAction};
use flaxative_core::menus::{self, MenuItemKind, MenuModel};
use flaxative_core::selectors::composer::{Barrier, BarrierAction};
use flaxative_core::selectors::{messages, profile, profile_edit};
use flaxative_core::session::Auth;
use flaxative_core::settings_tabs::SettingsGroup;
use flaxative_core::{App, CoreConfig, CoreError, presence, profile_edit as edit, social};
use flaxative_i18n::{Catalogue, with_catalogue};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, UserStatus, WellKnown};
use secrecy::SecretString;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// "general", a text channel of the `READY` fixture's guild.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The DM with Ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

/// French for the texts under test; the blocked-user barrier's translation moves the name,
/// to show that an argument may move in the sentence and is never translated.
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_po(concat!(
        "msgid \"\"\nmsgstr \"\"\n\n",
        "msgid \"Language\"\nmsgstr \"Langue\"\n\n",
        "msgid \"App settings\"\nmsgstr \"Paramètres de l'application\"\n\n",
        "msgid \"Time format\"\nmsgstr \"Format de l'heure\"\n\n",
        "msgid \"Couldn't send the friend request. Try again.\"\n",
        "msgstr \"Impossible d'envoyer la demande d'ami. Réessayez.\"\n\n",
        "msgid \"Leave group\"\nmsgstr \"Quitter le groupe\"\n\n",
        "msgid \"Cancel\"\nmsgstr \"Annuler\"\n\n",
        "msgid \"Leave silently\"\nmsgstr \"Partir discrètement\"\n\n",
        "msgid \"My friends\"\nmsgstr \"Mes amis\"\n\n",
        "msgid \"Pending\"\nmsgstr \"En attente\"\n\n",
        "msgid \"Do not disturb\"\nmsgstr \"Ne pas déranger\"\n\n",
        "msgid \"Until I change it\"\nmsgstr \"Jusqu'à ce que je le change\"\n\n",
        "msgid \"Mute channel\"\nmsgstr \"Rendre le salon muet\"\n\n",
        "msgid \"Mute {label}\"\nmsgstr \"Rendre {label} muet\"\n\n",
        "msgid \"For {fifteenMinutes} minutes\"\nmsgstr \"Pendant {fifteenMinutes} minutes\"\n\n",
        "msgid \"Until I turn it back on\"\nmsgstr \"Jusqu'à ce que je le réactive\"\n\n",
        "msgid \"Copy channel ID\"\nmsgstr \"Copier l'identifiant du salon\"\n\n",
        "msgid \"You have blocked {username}. Unblock them to send messages.\"\n",
        "msgstr \"Débloquez {username} pour lui envoyer des messages.\"\n\n",
        "msgid \"Unblock\"\nmsgstr \"Débloquer\"\n\n",
        "msgid \"Remove role {roleName}\"\nmsgstr \"Retirer le rôle {roleName}\"\n\n",
        "msgid \"Couldn't upload avatar\"\nmsgstr \"Impossible de téléverser l'avatar\"\n\n",
        "msgid \"Update failed\"\nmsgstr \"La mise à jour a échoué\"\n\n",
        "msgid \"{count, plural, one {# blocked message} other {# blocked messages}}\"\n",
        "msgstr \"{count, plural, one {# message bloqué} other {# messages bloqués}}\"\n\n",
        "msgid \"{remaining, plural, one {# character left} other {# characters left}}\"\n",
        "msgstr \"{remaining, plural, one {# caractère restant} other {# caractères restants}}\"\n\n",
        "msgid \"You're being rate limited. Wait {duration} before trying again.\"\n",
        "msgstr \"Trop de requêtes. Attendez {duration} avant de réessayer.\"\n\n",
        "msgid \"{minutes, plural, one {# minute} other {# minutes}} and {seconds, plural, one {# second} other {# seconds}}\"\n",
        "msgstr \"{minutes, plural, one {# minute} other {# minutes}} et {seconds, plural, one {# seconde} other {# secondes}}\"\n\n",
        "msgid \"{seconds, plural, one {# second} other {# seconds}}\"\n",
        "msgstr \"{seconds, plural, one {# seconde} other {# secondes}}\"\n\n",
    ))
    .expect("the test catalogue parses")
});

fn french<R>(f: impl FnOnce() -> R) -> R {
    with_catalogue("fr", &FRENCH, f)
}

/// A logged-in store that received the `READY` fixture.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn labels(menu: &MenuModel) -> Vec<String> {
    menu.groups
        .iter()
        .flatten()
        .map(|item| item.label.clone())
        .collect()
}

#[test]
fn settings_texts_translate() {
    french(|| {
        assert_eq!(SettingsTab::Language.label(), "Langue");
        assert_eq!(SettingsTab::Language.source_label(), "Language");
        assert_eq!(
            SettingsGroup::AppSettings.label(),
            "Paramètres de l'application"
        );
        let time_format = SettingsTab::Language
            .sections()
            .iter()
            .find(|section| section.id == "time-format")
            .expect("the time format section");
        assert_eq!(
            time_format.label, "Time format",
            "the source stays in the table"
        );
        assert_eq!(time_format.title(), "Format de l'heure");
        // A text French lacks stays English.
        assert_eq!(SettingsTab::Themes.label(), "Themes");
    });
}

#[test]
fn social_texts_translate() {
    let app = app();
    french(|| {
        assert_eq!(
            social::add_friend_error(None, None, true),
            "Impossible d'envoyer la demande d'ami. Réessayez."
        );
        let leave = social::confirm_text(&app, &Confirm::LeaveGroup { channel_id: DM })
            .expect("the leave confirm");
        assert_eq!(leave.title, "Quitter le groupe");
        assert_eq!(leave.confirm, "Quitter le groupe");
        assert_eq!(leave.cancel, "Annuler");
        assert_eq!(
            leave.switch.expect("the silent switch").label,
            "Partir discrètement"
        );
        let page = social::friends_page(&app);
        assert_eq!(page.title, "Mes amis");
        assert!(page.tabs.iter().any(|tab| tab.label == "En attente"));
    });
}

#[test]
fn menus_texts_translate() {
    let app = app();
    french(|| {
        let item = menus::mute::item(
            &app,
            MuteTarget::Channel(GENERAL),
            menus::mute::MUTE_CHANNEL,
        );
        assert_eq!(item.label, "Rendre le salon muet");
        let MenuItemKind::Submenu { items, .. } = &item.kind else {
            panic!("a submenu: {item:?}");
        };
        assert_eq!(items[0].label, "Pendant 15 minutes");
        assert_eq!(items[8].label, "Jusqu'à ce que je le réactive");
        // A name is an argument, never translated.
        let named = menus::mute::item_named(&app, MuteTarget::Dm(DM), "@ada");
        assert_eq!(named.label, "Rendre @ada muet");
        assert!(
            labels(&menus::channel::channel(&app, GENERAL))
                .contains(&"Copier l'identifiant du salon".to_owned())
        );
    });
}

#[test]
fn presence_texts_translate() {
    let app = app();
    french(|| {
        assert_eq!(presence::status_label(&UserStatus::Dnd), "Ne pas déranger");
        let popout = presence::status_popout(&app);
        let dnd = popout
            .rows
            .iter()
            .find(|row| row.status == UserStatus::Dnd)
            .expect("the Do not disturb row");
        assert_eq!(dnd.label, "Ne pas déranger");
        assert_eq!(dnd.expiry[0].label, "Jusqu'à ce que je le change");
    });
}

#[test]
fn profile_texts_translate() {
    french(|| {
        let barrier = Barrier::BlockedUser {
            user_id: Snowflake(1),
            username: "Ada".to_owned(),
        };
        assert_eq!(
            barrier.message(),
            "Débloquez Ada pour lui envoyer des messages."
        );
        assert_eq!(
            BarrierAction::Unblock {
                user_id: Snowflake(1)
            }
            .label(),
            "Débloquer"
        );
        assert_eq!(profile::remove_role_label("Mods"), "Retirer le rôle Mods");
        assert_eq!(
            edit::ImageNotice::InvalidImage {
                slot: edit::ImageSlot::Avatar
            }
            .title(),
            "Impossible de téléverser l'avatar"
        );
    });
}

#[test]
fn social_plurals() {
    french(|| {
        assert_eq!(messages::blocked_group_label(1), "1 message bloqué");
        assert_eq!(messages::blocked_group_label(3), "3 messages bloqués");
        assert_eq!(profile_edit::characters_left(1), "1 caractère restant");
        assert_eq!(profile_edit::characters_left(12), "12 caractères restants");
        let wait = |secs| {
            edit::refusal_text(&CoreError::RateLimited {
                retry_after: Duration::from_secs(secs),
            })
        };
        assert_eq!(
            wait(1),
            "Trop de requêtes. Attendez 1 seconde avant de réessayer."
        );
        assert_eq!(
            wait(61),
            "Trop de requêtes. Attendez 1 minute et 1 seconde avant de réessayer."
        );
    });
    // English, for the plural branches the existing tests do not reach.
    assert_eq!(messages::blocked_group_label(1), "1 blocked message");
    assert_eq!(profile_edit::characters_left(2), "2 characters left");
}

//! The modals, threads, forum, announcements, expression picker and media viewer in another
//! language (i18n plan Task 19): their texts are drawn in the interface language, with a
//! French test catalogue (translations from the original's `fr` catalogue, the client's own
//! strings translated here), while what comes from the community (a thread's name, a
//! channel's, a host) is shown as it is; the sentences built with `format!` are ICU messages
//! that write today's English, and the hand-written plurals are plural messages.

use std::sync::LazyLock;

use flaxative_core::chat::UploadRefusal;
use flaxative_core::chat::forums::{ListState, UnreadLabel};
use flaxative_core::chat::port::GifView;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::screens::main::expressions::{self, Tab, gifs, memes};
use flaxative_ui::screens::main::forum::{composer_tags, post_card, post_list};
use flaxative_ui::screens::main::media_viewer::Tool;
use flaxative_ui::screens::main::modals::{
    duplicate_channel, external_link, timeout, upload_errors,
};
use flaxative_ui::screens::main::threads::{browser, settings, welcome};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;

mod headless;

use headless::Harness;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);

/// French, as the original's `fr` catalogue has these messages (the client's own strings
/// translated for the test).
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    let plain = [
        // The thread browser.
        ("Threads", "Fils"),
        ("Active", "Actif"),
        ("Closed", "Fermé"),
        ("Search threads", "Rechercher dans les conversations"),
        ("Create thread", "Créer un fil"),
        (
            "{count, plural, one {# message} other {# messages}}",
            "{count, plural, one {# message} other {# messages}}",
        ),
        (
            "{minutes, plural, one {# minute ago} other {# minutes ago}}",
            "{minutes, plural, one {Il y a # minute} other {Il y a # minutes}}",
        ),
        (
            "{count, plural, one {# day ago} other {# days ago}}",
            "{count, plural, one {Il y a # jour} other {Il y a # jours}}",
        ),
        (
            "{count, plural, one {# second ago} other {# seconds ago}}",
            "{count, plural, one {Il y a # seconde} other {Il y a # secondes}}",
        ),
        ("Started by {name}", "Commencé par {name}"),
        // The thread settings' slowmode.
        ("Off", "Désactivé"),
        (
            "{hours, plural, one {# hour} other {# hours}}",
            "{hours, plural, one {# heure} other {# heures}}",
        ),
        (
            "{minutes, plural, one {# minute} other {# minutes}}",
            "{minutes, plural, one {# minute} many {# minutes} other {# minutes}}",
        ),
        // The forum.
        ("There are no posts yet", "Il n’y a encore aucun message"),
        (
            "Be the first to start a conversation here.",
            "Soyez le premier à lancer une conversation ici.",
        ),
        (
            "Couldn't load posts. Try again later.",
            "Impossible de charger les messages. Réessayez plus tard.",
        ),
        ("Retry", "Réessayer"),
        (
            "{count, plural, one {# new message} other {# new messages}}",
            "{count, plural, one {# nouveau message} other {# nouveaux messages}}",
        ),
        ("Sort & view", "Trier et afficher"),
        ("Archived", "Archivés"),
        ("All", "Tout"),
        (
            "You can pick up to {count} tags.",
            "Vous pouvez choisir jusqu'à {count} tags.",
        ),
        // The expression picker.
        ("Emojis", "Émojis"),
        ("GIFs", "GIF"),
        ("Images", "Images"),
        ("Search {gifProviderName}", "Rechercher des GIF sur {gifProviderName}"),
        (
            "Unlock {lockedEmojiCount, plural, one {# custom emoji} other {# custom emojis}} from {communityCount, plural, one {# community} other {# communities}} with {PREMIUM_PRODUCT_NAME}.",
            "Débloquez {lockedEmojiCount, plural, one {# emoji personnalisé} other {# emojis personnalisés}} de {communityCount, plural, one {# communauté} other {# communautés}} avec {PREMIUM_PRODUCT_NAME}.",
        ),
        // The modals.
        ("Whoa, this is heavy", "Ouh là, c'est lourd"),
        (
            "{count, plural, one {You can only upload # file at a time. Try again with fewer files.} other {You can only upload # files at a time. Try again with fewer files.}}",
            "{count, plural, =1 {Vous ne pouvez envoyer qu’un seul fichier à la fois. Réessayez avec moins de fichiers.} other {Vous ne pouvez envoyer que # fichiers à la fois. Réessayez avec moins de fichiers.}}",
        ),
        (
            "You are about to leave {productName}",
            "Vous êtes sur le point de quitter {productName}",
        ),
        (
            "This reason will be displayed in the activity log in {activityLogSettingsPath}.",
            "Ce motif sera affiché dans le journal d'activité, sous {activityLogSettingsPath}.",
        ),
        ("Community settings", "Paramètres de la communauté"),
        (
            "The new channel will reuse the permissions from <0>{channelLabel}</0>.",
            "Le nouveau salon réutilisera les permissions de <0>{channelLabel}</0>.",
        ),
        ("this channel", "ce salon"),
        // The media viewer.
        ("Zoom in", "Zoom avant"),
        ("Close media viewer", "Fermer la visionneuse de médias"),
    ]
    .map(|(source, translation)| Entry {
        context: None,
        source: source.to_owned(),
        translation: translation.to_owned(),
    });
    // The Activity log tab's label, which the original tells apart by a context.
    let activity_log = Entry {
        context: Some("community-settings-tab".to_owned()),
        source: "Activity log".to_owned(),
        translation: "Journal d’activité".to_owned(),
    };
    Catalogue::from_entries(plain.into_iter().chain([activity_log]))
});

fn french<T>(f: impl FnOnce() -> T) -> T {
    flaxative_i18n::with_catalogue("fr", &FRENCH, f)
}

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

/// Logged in, #general of the text-chat community open, its thread browser open.
fn browsing() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let ready: Value = serde_json::from_str(READY).expect("the READY fixture");
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("READY", ready["d"].clone()).expect("typed dispatch"),
    ));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app.apply(CoreEvent::User(UserAction::OpenThreadBrowser(GENERAL)));
    app
}

/// The texts of the open thread browser, in the current language.
fn browser_texts(app: &App) -> Vec<String> {
    let model = browser::model(app).expect("the browser is open");
    let mut harness = Harness::sized(iced::Size::new(browser::WIDTH, browser::HEIGHT));
    let mut frame = harness.frame(browser::view(
        &model,
        0,
        (browser::WIDTH, browser::HEIGHT),
        None,
    ));
    harness.texts(&mut frame)
}

#[test]
fn thread_browser_is_translated() {
    let app = browsing();
    let english = browser_texts(&app);
    assert!(
        has(&english, "Threads") && has(&english, "Active"),
        "{english:?}"
    );
    let shown = french(|| browser_texts(&app));
    for label in ["Fils", "Actif", "Créer un fil"] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "Threads"), "{shown:?}");
    // The thread's name is as it is; its meta line is in French.
    assert!(has(&english, "Release checklist"), "{english:?}");
    assert!(has(&shown, "Release checklist"), "{shown:?}");
    assert!(
        shown
            .iter()
            .any(|text| text.starts_with("3 messages · ") && !text.ends_with(" ago")),
        "{shown:?}"
    );
}

#[test]
fn threads_plurals() {
    // English as before.
    assert_eq!(browser::message_count(1), "1 message");
    assert_eq!(browser::message_count(3), "3 messages");
    assert_eq!(browser::relative(0, 60), "1 minute ago");
    assert_eq!(browser::relative(0, 2 * 86_400), "2 days ago");
    assert_eq!(browser::relative(0, 5), "5 seconds ago");
    assert_eq!(browser::relative(0, 1), "1 second ago");
    assert_eq!(settings::slowmode_label(0), "Off");
    assert_eq!(settings::slowmode_label(3600), "1 hour");
    assert_eq!(settings::slowmode_label(3660), "1 hour and 1 minute");
    assert_eq!(welcome::started_by("Ada"), "Started by Ada");

    french(|| {
        assert_eq!(browser::message_count(3), "3 messages");
        assert_eq!(browser::relative(0, 120), "Il y a 2 minutes");
        assert_eq!(browser::relative(0, 86_400), "Il y a 1 jour");
        assert_eq!(settings::slowmode_label(0), "Désactivé");
        assert_eq!(settings::slowmode_label(7200), "2 heures");
        // Joined as a list of the interface language.
        let both = settings::slowmode_label(3660);
        assert!(
            both.starts_with("1 heure") && both.ends_with("1 minute") && both.contains(" et "),
            "{both}"
        );
        // The member's name is the argument, as it is.
        assert_eq!(welcome::started_by("Ada"), "Commencé par Ada");
        assert_eq!(
            browser::tab_label(flaxative_core::chat::BrowserTab::Archived),
            "Fermé"
        );
    });
}

#[test]
fn forum_is_translated() {
    assert_eq!(
        post_list::state_strings(ListState::Empty),
        vec![
            "There are no posts yet",
            "Be the first to start a conversation here."
        ]
    );
    french(|| {
        assert_eq!(
            post_list::state_strings(ListState::Empty),
            vec![
                "Il n’y a encore aucun message",
                "Soyez le premier à lancer une conversation ici."
            ]
        );
        assert_eq!(
            post_list::state_strings(ListState::Failed),
            vec![
                "Impossible de charger les messages. Réessayez plus tard.",
                "Réessayer"
            ]
        );
        assert_eq!(
            composer_tags::limit_hint(5),
            "Vous pouvez choisir jusqu'à 5 tags."
        );
    });
}

#[test]
fn forum_plurals() {
    assert_eq!(post_card::count_label(1), "1 message");
    assert_eq!(post_card::count_label(12), "12 messages");
    assert_eq!(
        post_card::unread_text(UnreadLabel::Count(1)),
        "1 new message"
    );
    assert_eq!(
        post_card::unread_text(UnreadLabel::Count(4)),
        "4 new messages"
    );
    french(|| {
        assert_eq!(
            post_card::unread_text(UnreadLabel::Count(1)),
            "1 nouveau message"
        );
        assert_eq!(
            post_card::unread_text(UnreadLabel::Count(4)),
            "4 nouveaux messages"
        );
    });
}

#[test]
fn expressions_are_translated() {
    assert_eq!(Tab::Emojis.label(), "Emojis");
    assert_eq!(memes::Filter::Gif.label(), "GIFs");
    french(|| {
        assert_eq!(Tab::Emojis.label(), "Émojis");
        assert_eq!(Tab::Gifs.label(), "GIF");
        assert_eq!(memes::Filter::Image.label(), "Images");
        assert_eq!(gifs::title(&GifView::Category(String::new())), Some("GIF"));
    });
}

#[test]
fn expressions_plurals() {
    assert_eq!(
        expressions::banner_text(2, 1, "emoji"),
        "Unlock 2 custom emojis from 1 community with Plutonium."
    );
    assert_eq!(
        expressions::banner_text(1, 2, "sticker"),
        "Unlock 1 sticker from 2 communities with Plutonium."
    );
    french(|| {
        assert_eq!(
            expressions::banner_text(1, 3, "emoji"),
            "Débloquez 1 emoji personnalisé de 3 communautés avec Plutonium."
        );
    });
}

#[test]
fn modals_are_translated() {
    assert_eq!(external_link::leaving(), "You are about to leave Fluxer");
    assert_eq!(
        timeout::reason_hint(),
        "This reason will be displayed in the activity log in Community settings > Activity log."
    );
    french(|| {
        assert_eq!(
            external_link::leaving(),
            "Vous êtes sur le point de quitter Fluxer"
        );
        assert_eq!(
            timeout::reason_hint(),
            "Ce motif sera affiché dans le journal d'activité, sous Paramètres de la \
             communauté > Journal d’activité."
        );
        // The store's helper in French, split around the channel's name as in English.
        assert_eq!(
            duplicate_channel::helper_parts(
                "Le nouveau salon réutilisera les permissions de #général."
            ),
            (
                "Le nouveau salon réutilisera les permissions de ",
                "#général",
                "."
            )
        );
        assert_eq!(
            duplicate_channel::helper_parts(
                "Le nouveau salon réutilisera les permissions de ce salon."
            ),
            (
                "Le nouveau salon réutilisera les permissions de ",
                "ce salon",
                "."
            )
        );
        assert_eq!(Tool::ZoomIn.label(), "Zoom avant");
        assert_eq!(Tool::Close.label(), "Fermer la visionneuse de médias");
    });
}

#[test]
fn modals_plurals() {
    let one = upload_errors::for_refusal(UploadRefusal::TooMany { max: 1 });
    assert_eq!(one.title, "Whoa, this is heavy");
    assert_eq!(
        one.description,
        "You can only upload 1 file at a time. Try again with fewer files."
    );
    assert_eq!(
        upload_errors::for_refusal(UploadRefusal::TooMany { max: 10 }).description,
        "You can only upload 10 files at a time. Try again with fewer files."
    );
    french(|| {
        let one = upload_errors::for_refusal(UploadRefusal::TooMany { max: 1 });
        assert_eq!(one.title, "Ouh là, c'est lourd");
        assert_eq!(
            one.description,
            "Vous ne pouvez envoyer qu’un seul fichier à la fois. Réessayez avec moins de fichiers."
        );
        assert_eq!(
            upload_errors::for_refusal(UploadRefusal::TooMany { max: 10 }).description,
            "Vous ne pouvez envoyer que 10 fichiers à la fois. Réessayez avec moins de fichiers."
        );
    });
}

//! The messages, the composer, the message actions, search, pins and the inbox in another
//! language (i18n plan Task 18): their texts are drawn in the interface language, with a
//! French test catalogue (translations from the original's `fr` catalogue, the client's own
//! strings translated here), while what comes from the server (a channel's name, a person's)
//! is shown as it is; the sentences built with `format!` are ICU messages that write today's
//! English, the composer's pieces are tagged messages, and the hand-written plurals are plural
//! messages.

use std::sync::LazyLock;

use flaxative_core::chat::InboxTab;
use flaxative_core::format::FormatLocale;
use flaxative_core::time::format::TimeSettings;
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::screens::main::composer::{edit, highlighter, plus_menu, reply_bar, status_rail};
use flaxative_ui::screens::main::message_actions::{self, State, confirm, menu};
use flaxative_ui::screens::main::search::{results, suggestions};
use flaxative_ui::screens::main::{inbox, pins};
use flaxative_ui::widgets::composer::KeyContext;
use flaxative_ui::widgets::context_menu::Item;
use flaxative_ui::widgets::day_separator;
use fluxer_proto::{GatewayEvent, Message as ProtoMessage, Snowflake};
use iced::widget::text_editor::Content;
use iced::{Rectangle, Size};
use secrecy::SecretString;
use serde_json::{Value, json};
use time::macros::date;
use url::Url;

mod headless;

use headless::Harness;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ME: &str = "1554240000000000001";
const ADA: &str = "1554240000000000002";
/// Ada's message in #general.
const ADAS: Snowflake = Snowflake(1_554_249_000_000_000_300);
/// The user's own message in #general.
const MINE: Snowflake = Snowflake(1_554_249_000_000_000_301);

/// French, as the original's `fr` catalogue has these messages (the client's own strings
/// translated for the test).
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    let plain = [
        // The message actions.
        ("Reply", "Répondre"),
        ("Forward", "Transférer"),
        ("Delete message", "Supprimer le message"),
        (
            "Delete this message? Can't be undone.",
            "Supprimer ce message ? Cette action est irréversible.",
        ),
        ("Delete", "Supprimer"),
        ("Pro tip:", "Astuce pro :"),
        (
            "Hold {keyboardShortcut} while choosing this action to skip this confirmation.",
            "Maintenez la touche {keyboardShortcut} enfoncée en choisissant cette action pour ignorer cette confirmation.",
        ),
        ("Shift", "Maj"),
        ("Cancel", "Annuler"),
        ("Forward message", "Transférer le message"),
        (
            "Send ({selectedCount}/{selectionLimit})",
            "Envoyer ({selectedCount}/{selectionLimit})",
        ),
        // The composer.
        (
            "Replying to <0>{authorNickname}</0>",
            "En réponse à <0>{authorNickname}</0>",
        ),
        ("{a} is typing...", "{a} est en train d'écrire..."),
        ("{a} and {b} are typing...", "{a} et {b} sont en train d'écrire..."),
        (
            "Several people are typing...",
            "Plusieurs personnes sont en train d'écrire...",
        ),
        ("Upload file", "Importer un fichier"),
        ("Customize", "Personnaliser"),
        ("Show GIFs button", "Afficher le bouton GIF"),
        ("Escape to <0><1>cancel</1></0>", "Échap pour <0><1>annuler</1></0>"),
        (
            "Enter to <0><1>save</1></0>",
            "appuyez sur Entrée pour <0><1>enregistrer</1></0>",
        ),
        ("Slowmode is enabled", "Mode lent activé"),
        (
            "Slowmode is set to {durationLabel} for this channel.",
            "Le mode lent est réglé sur {durationLabel} pour ce salon.",
        ),
        ("{seconds} sec", "{seconds} s"),
        // Search.
        ("Newest", "Les plus récents"),
        ("Current community", "Communauté actuelle"),
        ("Search filters", "Filtres de recherche"),
        ("Recent searches", "Recherches récentes"),
        // Pins and the inbox.
        ("Pinned messages", "Messages épinglés"),
        ("Bookmarks", "Messages enregistrés"),
        ("Mentions", "Mentions"),
        // Plurals.
        (
            "{total, plural, one {# result} other {# results}}",
            "{total, plural, one {# résultat} other {# résultats}}",
        ),
        (
            "{days, plural, one {# day} other {# days}}",
            "{days, plural, one {# jour} other {# jours}}",
        ),
    ]
    .map(|(source, translation)| Entry {
        context: None,
        source: source.to_owned(),
        translation: translation.to_owned(),
    });
    Catalogue::from_entries(plain)
});

fn french<T>(f: impl FnOnce() -> T) -> T {
    flaxative_i18n::with_catalogue("fr", &FRENCH, f)
}

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn message(id: Snowflake, author: (&str, &str), content: &str) -> ProtoMessage {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {
            "id": author.0, "username": author.1, "discriminator": "0000", "avatar": null
        },
        "type": 0,
        "content": content,
        "timestamp": "2026-11-11T13:50:00Z",
    }))
    .expect("a message")
}

/// Logged in with the textchat READY (the user is a moderator of Forked), #general open with
/// Ada's message and the user's own.
fn app() -> App {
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
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![
            message(MINE, (ME, "charlie"), "I can take it."),
            message(ADAS, (ADA, "ada"), "Who is writing the changelog?"),
        ],
    }));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app
}

/// The labels of the message menu of `message_id`.
fn menu_labels(app: &App, message_id: Snowflake) -> Vec<&'static str> {
    menu::model(app, GENERAL, message_id)
        .groups
        .iter()
        .flatten()
        .map(|row| row.label)
        .collect()
}

#[test]
fn message_actions_are_translated() {
    let mut app = app();
    let english = menu_labels(&app, ADAS);
    assert!(english.contains(&"Reply") && english.contains(&"Forward"));
    let shown = french(|| menu_labels(&app, ADAS));
    assert!(
        shown.contains(&"Répondre") && shown.contains(&"Transférer"),
        "{shown:?}"
    );
    assert!(!shown.contains(&"Reply"), "{shown:?}");
    assert_eq!(
        french(|| message_actions::label(flaxative_core::chat::MessageAction::Delete)),
        "Supprimer le message"
    );

    // The delete confirm, with its Shift tip.
    app.apply(CoreEvent::User(UserAction::DeleteMessage {
        channel_id: GENERAL,
        message_id: ADAS,
        confirmed: false,
    }));
    let state = State::default();
    let english = confirm::model(&app, &state).expect("the confirm shows");
    assert_eq!(english.title, "Delete message");
    assert_eq!(confirm::shift_tip(), confirm::SHIFT_TIP);
    let shown = french(|| confirm::model(&app, &state)).expect("the confirm shows");
    assert_eq!(
        (
            shown.title.as_str(),
            shown.body.as_str(),
            shown.primary.as_str()
        ),
        (
            "Supprimer le message",
            "Supprimer ce message ? Cette action est irréversible.",
            "Supprimer"
        )
    );
    assert_eq!(
        french(confirm::shift_tip),
        "Maintenez la touche Maj enfoncée en choisissant cette action pour ignorer cette confirmation."
    );
    // The card draws the translated texts.
    let texts = french(|| {
        let mut harness = Harness::sized(Size::new(900.0, 900.0));
        let mut frame = harness.frame(confirm::view(&shown, None));
        harness.texts(&mut frame)
    });
    for label in ["Supprimer le message", "Annuler"] {
        assert!(texts.iter().any(|text| text == label), "{label}: {texts:?}");
    }

    // The forward modal's button.
    assert_eq!(message_actions::forward::send_label(2, 5), "Send (2/5)");
    assert_eq!(
        french(|| message_actions::forward::send_label(2, 5)),
        "Envoyer (2/5)"
    );
}

#[test]
fn composer_is_translated() {
    // The reply bar: the name is the tag's text, as it is.
    let reply = reply_bar::ReplyView {
        message_id: ADAS,
        author_name: "ada".to_owned(),
        mention: true,
        can_mention: true,
    };
    assert_eq!(reply_bar::label(&reply), "Replying to ada");
    assert_eq!(french(|| reply_bar::label(&reply)), "En réponse à ada");
    let bar = french(|| {
        let mut harness = Harness::sized(Size::new(600.0, 100.0));
        let mut frame = harness.frame(reply_bar::view(&reply, |_| ()));
        harness.texts(&mut frame)
    });
    for piece in ["En réponse à ", "ada"] {
        assert!(bar.iter().any(|text| text == piece), "{piece}: {bar:?}");
    }

    // Who is typing: the names are the arguments, as they are.
    let names = ["Ada".to_owned(), "Bob".to_owned()];
    assert_eq!(
        status_rail::typing_summary(&names[..1]).as_deref(),
        Some("Ada is typing...")
    );
    french(|| {
        assert_eq!(
            status_rail::typing_summary(&names[..1]).as_deref(),
            Some("Ada est en train d'écrire...")
        );
        assert_eq!(
            status_rail::typing_summary(&names).as_deref(),
            Some("Ada et Bob sont en train d'écrire...")
        );
    });

    // The plus menu and its "Customize" submenu.
    let rows = plus_menu::items(true, true, false, false);
    let menu = french(|| {
        plus_menu::menu(
            &rows,
            (true, true),
            &flaxative_core::chat::ChatSettings::default(),
            Rectangle::new(iced::Point::new(0.0, 400.0), Size::new(32.0, 32.0)),
            true,
            |_| (),
        )
    });
    let labels: Vec<String> = menu
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Action { label, .. } | Item::Submenu { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect();
    assert!(
        labels.contains(&"Importer un fichier".to_owned())
            && labels.contains(&"Personnaliser".to_owned()),
        "{labels:?}"
    );

    // The inline edit box's footer: the words, then the link.
    let content = Content::with_text("first draft");
    let footer = |content: &Content| {
        let mut harness = Harness::sized(Size::new(600.0, 200.0));
        let mut frame = harness.frame(edit::view(
            content,
            KeyContext::default(),
            highlighter::Settings::default(),
            None,
        ));
        harness.texts(&mut frame)
    };
    let english = footer(&content);
    for piece in ["Escape to ", "cancel", "Enter to ", "save"] {
        assert!(
            english.iter().any(|text| text == piece),
            "{piece}: {english:?}"
        );
    }
    let shown = french(|| footer(&content));
    for piece in [
        "Échap pour ",
        "annuler",
        "appuyez sur Entrée pour ",
        "enregistrer",
    ] {
        assert!(shown.iter().any(|text| text == piece), "{piece}: {shown:?}");
    }

    // The slowmode indicator.
    let slowmode = flaxative_core::selectors::composer::Slowmode {
        active: false,
        remaining_s: 0,
    };
    let view = french(|| status_rail::slowmode(slowmode, 5, false));
    assert_eq!(view.label, "Mode lent activé");
    assert_eq!(
        view.tooltip,
        "Le mode lent est réglé sur 5 s pour ce salon."
    );
}

#[test]
fn search_is_translated() {
    let app = app();
    let english = results::model(&app);
    assert_eq!(english.scope_label, "Current community");
    assert_eq!(english.sort_label, "Newest");
    let shown = french(|| results::model(&app));
    assert_eq!(shown.scope_label, "Communauté actuelle");
    assert_eq!(shown.sort_label, "Les plus récents");
    assert_eq!(
        french(|| suggestions::title(flaxative_core::chat::search::SuggestionKind::Filters)),
        "Filtres de recherche"
    );
    assert_eq!(
        french(|| results::scope_options(&app))
            .first()
            .map(|(_, label)| *label),
        Some("Communauté actuelle")
    );
}

#[test]
fn pins_and_inbox_are_translated() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::OpenPins(GENERAL)));
    assert_eq!(
        pins::model(&app).expect("pins open").title,
        "Pinned messages"
    );
    assert_eq!(
        french(|| pins::model(&app)).expect("pins open").title,
        "Messages épinglés"
    );

    app.apply(CoreEvent::User(UserAction::OpenInbox(InboxTab::Bookmarks)));
    let tabs: Vec<&str> = french(|| inbox::model(&app))
        .expect("inbox open")
        .tabs
        .iter()
        .map(|tab| tab.label)
        .collect();
    assert_eq!(tabs, ["Messages enregistrés", "Mentions"]);
}

#[test]
fn messages_plurals() {
    // Slowmode's duration in days.
    assert_eq!(status_rail::format_duration(86_400), "1 day");
    assert_eq!(status_rail::format_duration(172_800), "2 days");
    assert_eq!(status_rail::format_duration(5), "5 sec");
    assert_eq!(status_rail::format_duration(150), "2 min 30 sec");
    assert_eq!(status_rail::format_duration(3900), "1 hr 5 min");
    french(|| {
        assert_eq!(status_rail::format_duration(86_400), "1 jour");
        assert_eq!(status_rail::format_duration(172_800), "2 jours");
    });

    // The search panel's count, through the store's results.
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::Search(
        flaxative_core::chat::SearchAction::Edit("changelog".to_owned()),
    )));
    app.apply(CoreEvent::User(UserAction::Search(
        flaxative_core::chat::SearchAction::Submit,
    )));
    let id = app.chat.search.loading.expect("a search on its way");
    let response: fluxer_proto::models::SearchResults = serde_json::from_value(json!({
        "messages": [],
        "channels": [],
        "total": 0,
        "hits_per_page": 25,
        "page": 1,
    }))
    .expect("search results");
    app.apply(CoreEvent::Api(ApiResult::SearchResults {
        id,
        response: Box::new(fluxer_proto::models::SearchResponse::Results(response)),
    }));
    assert_eq!(results::model(&app).title, "0 results");
    // French takes `one` for 0.
    assert_eq!(french(|| results::model(&app)).title, "0 résultat");
}

#[test]
fn day_separator_follows_the_locale() {
    let day = date!(2026 - 11 - 24);
    let english = TimeSettings::of(None);
    assert_eq!(
        day_separator::label_in(day, english),
        day_separator::label(day)
    );
    let french =
        TimeSettings::of(None).with_locale(FormatLocale::parse("fr").expect("a known locale"));
    let label = day_separator::label_in(day, french);
    assert!(
        label.contains("novembre") && label.contains("2026"),
        "{label}"
    );
}

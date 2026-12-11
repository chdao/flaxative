//! The core's chat texts follow the interface language (i18n plan, Task 23): system messages
//! as one message each with the people as tags and the names as parts, their call durations
//! as plurals joined as a list of the language, and the chat's toasts, notices and dialogs.
//! English is pinned by the existing tests; these run under a test catalogue, each on its own
//! thread's language (`with_catalogue`).

use std::sync::LazyLock;

use flaxative_core::chat::actions::Confirm;
use flaxative_core::chat::system_text::{self as system, Link, Part};
use flaxative_core::chat::{attachment_actions, dms, forums, thread_admin};
use flaxative_core::read_aloud::format as narration;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_i18n::{Catalogue, with_catalogue};
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");
const HISTORY: &str = include_str!("../../../fixtures/textchat/history.json");
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const PIN: Snowflake = Snowflake(1_554_256_039_795_228_672);

/// French for the texts under test; the name change's translation puts the name first, to
/// show that a part may move in the sentence.
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_po(concat!(
        "msgid \"\"\nmsgstr \"\"\n\n",
        "msgid \"<0/> pinned <1>a message</1> to this channel. See <2>all pinned messages</2>.\"\n",
        "msgstr \"<0/> a épinglé <1>un message</1> dans ce salon. Voir <2>tous les messages épinglés</2>.\"\n\n",
        "msgid \"<0/> changed the channel name to {nameComponent}.\"\n",
        "msgstr \"{nameComponent} : nouveau nom du salon, choisi par <0/>.\"\n\n",
        "msgid \"<0/> has left the group.\"\nmsgstr \"<0/> a quitté le groupe.\"\n\n",
        "msgid \"Welcome, {username}!\"\nmsgstr \"Bienvenue, {username} !\"\n\n",
        "msgid \"Glad you're here, {username}!\"\nmsgstr \"Ravi de vous voir, {username} !\"\n\n",
        "msgid \"<0/> started a call that lasted {durationText}.\"\n",
        "msgstr \"<0/> a démarré un appel qui a duré {durationText}.\"\n\n",
        "msgid \"1 week\"\nmsgstr \"1 semaine\"\n\n",
        "msgid \"1 day\"\nmsgstr \"1 jour\"\n\n",
        "msgid \"1 hour\"\nmsgstr \"1 heure\"\n\n",
        "msgid \"a few seconds\"\nmsgstr \"quelques secondes\"\n\n",
        "msgid \"{count, plural, one {{countLabel} hour} other {{countLabel} hours}}\"\n",
        "msgstr \"{count, plural, one {{countLabel} heure} other {{countLabel} heures}}\"\n\n",
        "msgid \"{count, plural, one {{countLabel} minute} other {{countLabel} minutes}}\"\n",
        "msgstr \"{count, plural, one {{countLabel} minute} other {{countLabel} minutes}}\"\n\n",
        "msgid \"Purged {deletedCount, plural, one {# message} other {# messages}} from personal notes\"\n",
        "msgstr \"{deletedCount, plural, one {# message supprimé} other {# messages supprimés}} des notes personnelles\"\n\n",
        "msgid \"You can start another thread in {seconds, plural, one {# second} other {# seconds}}.\"\n",
        "msgstr \"Vous pourrez créer un autre fil dans {seconds, plural, one {# seconde} other {# secondes}}.\"\n\n",
        "msgid \"This thread is locked. Only moderators can send messages.\"\n",
        "msgstr \"Ce fil est verrouillé. Seuls les modérateurs peuvent envoyer des messages.\"\n\n",
        "msgid \"Icon file is too large\"\nmsgstr \"Le fichier d'icône est trop volumineux\"\n\n",
        "msgid \"Delete attachment\"\nmsgstr \"Supprimer la pièce jointe\"\n\n",
        "msgid \"Cancel\"\nmsgstr \"Annuler\"\n\n",
        "msgid \"Give the post a title before you send.\"\n",
        "msgstr \"Donnez un titre à la publication avant de l'envoyer.\"\n",
    ))
    .expect("the test catalogue parses")
});

fn french<R>(f: impl FnOnce() -> R) -> R {
    with_catalogue("fr", &FRENCH, f)
}

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn user(app: &mut App, action: UserAction) {
    app.apply(CoreEvent::User(action));
}

/// Logged in as charlie in #general of "Forked", its showcase messages and `extra` loaded.
fn general(extra: Vec<Message>) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let history: Value = serde_json::from_str(HISTORY).expect("the history fixture");
    let history: Vec<Message> =
        serde_json::from_value(history["messages"].clone()).expect("messages");
    let mut items: Vec<Message> = history
        .into_iter()
        .filter(|message| message.channel_id == GENERAL)
        .chain(extra)
        .collect();
    items.sort_by_key(|message| message.id);
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: items.into_iter().rev().collect(),
    }));
    app
}

/// A message of grace ("Grace H.") in #general, from JSON fields over a plain message.
fn message(id: u64, fields: Value) -> Message {
    let mut value = json!({
        "id": id.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {"id": GRACE.to_string(), "username": "grace", "discriminator": "0000", "global_name": "Grace H."},
        "type": 0,
        "content": "hello",
        "timestamp": "2026-09-28T23:10:00Z",
    });
    if let (Some(base), Some(extra)) = (value.as_object_mut(), fields.as_object()) {
        for (key, field) in extra {
            base.insert(key.clone(), field.clone());
        }
    }
    serde_json::from_value(value).expect("a message")
}

fn model(app: &App, message: &Message) -> system::SystemModel {
    system::model(app, message, Some(GUILD)).expect("a system message")
}

fn stored(app: &App, id: Snowflake) -> Message {
    app.messages
        .by_channel
        .get(&GENERAL)
        .and_then(|messages| messages.items.get(&id))
        .map(|record| record.message.clone())
        .expect("the message")
}

#[test]
fn chat_texts_translate() {
    let app = general(Vec::new());
    let pin = stored(&app, PIN);
    let english = model(&app, &pin);
    let translated = french(|| model(&app, &pin));
    assert_eq!(
        translated.text(),
        "Charlie a épinglé un message dans ce salon. Voir tous les messages épinglés."
    );
    // The same pieces: the person and both links keep their place and what they do.
    assert_eq!(translated.parts.len(), english.parts.len());
    for (french, english) in translated.parts.iter().zip(&english.parts) {
        match (french, english) {
            (Part::User { name: a, .. }, Part::User { name: b, .. }) => assert_eq!(a, b),
            (Part::Link { link: a, .. }, Part::Link { link: b, .. }) => assert_eq!(a, b),
            (Part::Text(_), Part::Text(_)) => {}
            other => panic!("the parts differ: {other:?}"),
        }
    }
    assert!(translated.parts.contains(&Part::Link {
        label: "tous les messages épinglés".to_owned(),
        link: Link::OpenPins(GENERAL),
    }));

    // A name argument stays a name, wherever the translation puts it.
    let renamed = message(
        1_554_262_100_000_000_000,
        json!({"type": 4, "content": "release-talk"}),
    );
    let left = message(
        1_554_262_100_000_000_001,
        json!({"type": 2, "mentions": [{"id": GRACE.to_string(), "username": "grace", "discriminator": "0000"}]}),
    );
    let app = general(vec![renamed.clone(), left.clone()]);
    let parts = french(|| model(&app, &renamed)).parts;
    // A guild channel's new name is a channel part (it may hold custom emoji, settings'
    // channel-name emoji), still a name argument.
    assert_eq!(
        parts[0],
        Part::Channel {
            name: "release-talk".to_owned(),
            link: None,
        }
    );
    assert!(matches!(&parts[2], Part::User { name, .. } if name == "Grace H."));
    assert_eq!(
        french(|| model(&app, &renamed)).text(),
        "release-talk : nouveau nom du salon, choisi par Grace H.."
    );
    assert_eq!(
        french(|| model(&app, &left)).text(),
        "Grace H. a quitté le groupe."
    );

    // Toasts, notices and dialogs of the chat.
    french(|| {
        assert_eq!(
            thread_admin::ThreadNotice::Locked.text(),
            "Ce fil est verrouillé. Seuls les modérateurs peuvent envoyer des messages."
        );
        assert_eq!(
            dms::IconRefusal::TooLarge { max: 1024 }.title(),
            "Le fichier d'icône est trop volumineux"
        );
        assert_eq!(
            forums::ForumComposerError::TitleRequired.text(),
            "Donnez un titre à la publication avant de l'envoyer."
        );
        let confirm = attachment_actions::confirm_text(&Confirm::DeleteAttachment {
            channel_id: GENERAL,
            message_id: PIN,
            attachment_id: Snowflake(1),
        })
        .expect("the delete attachment dialog");
        assert_eq!(confirm.title, "Supprimer la pièce jointe");
        assert_eq!(confirm.confirm, "Supprimer la pièce jointe");
        assert_eq!(confirm.cancel, "Annuler");
    });
    // A text the catalogue lacks stays English.
    french(|| {
        assert_eq!(
            thread_admin::ThreadNotice::Join.text(),
            "Join this thread to follow it in your channel list and get notifications."
        );
    });
}

#[test]
fn chat_plurals() {
    french(|| {
        assert_eq!(system::call_duration(30), "quelques secondes");
        // `Intl.ListFormat('fr')`: no comma before "et".
        assert_eq!(
            system::call_duration(8 * 86_400 + 2 * 3_600 + 5 * 60),
            "1 semaine, 1 jour, 2 heures et 5 minutes"
        );
        assert_eq!(system::call_duration(86_400 + 60), "1 jour et a minute");
        assert_eq!(
            thread_admin::purge_toast(1),
            "1 message supprimé des notes personnelles"
        );
        assert_eq!(
            thread_admin::purge_toast(3),
            "3 messages supprimés des notes personnelles"
        );
        assert_eq!(
            forums::ForumComposerError::Cooldown(1).text(),
            "Vous pourrez créer un autre fil dans 1 seconde."
        );
        assert_eq!(
            forums::ForumComposerError::Cooldown(12).text(),
            "Vous pourrez créer un autre fil dans 12 secondes."
        );
    });
    // English, from the same messages: what the hand-written forms said.
    assert_eq!(
        thread_admin::purge_toast(1),
        "Purged 1 message from personal notes"
    );
    assert_eq!(
        thread_admin::purge_toast(1_500),
        "Purged 1500 messages from personal notes"
    );
    assert_eq!(
        forums::ForumComposerError::Cooldown(1).text(),
        "You can start another thread in 1 second."
    );
    assert_eq!(
        forums::ForumComposerError::Cooldown(30).text(),
        "You can start another thread in 30 seconds."
    );
    assert_eq!(system::call_duration(1_000 * 525_600 * 60), "1000 years");

    // A call message carries the translated duration.
    let call = message(
        1_554_262_100_000_000_002,
        json!({"type": 3, "call": {
            "participants": [GRACE.to_string(), CHARLIE.to_string()],
            "ended_timestamp": "2026-09-29T00:10:00Z",
        }}),
    );
    let app = general(vec![call.clone()]);
    let text = french(|| model(&app, &call)).text();
    assert_eq!(text, "Grace H. a démarré un appel qui a duré 1 heure.");
}

#[test]
fn every_welcome_reads_as_before_in_english() {
    // One join per millisecond: the index is the timestamp modulo 17, so 17 of them cover
    // every welcome.
    let joins: Vec<Message> = (0..17u64)
        .map(|n| {
            let id = (370_000_000_000 + n) << 22;
            message(id, json!({"type": 7}))
        })
        .collect();
    let app = general(joins.clone());
    let mut seen = std::collections::BTreeSet::new();
    for join in &joins {
        let index = system::join_message_index(join.id);
        seen.insert(index);
        let expected = system::JOIN_MESSAGES[index].replace("{username}", "Grace H.");
        let model = model(&app, join);
        assert_eq!(model.text(), expected);
        assert!(
            model
                .parts
                .iter()
                .any(|part| matches!(part, Part::User { name, .. } if name == "Grace H.")),
            "the name is a person: {:?}",
            model.parts
        );
    }
    assert_eq!(seen.len(), 17);
    let translated: Vec<String> =
        french(|| joins.iter().map(|join| model(&app, join).text()).collect());
    assert!(translated.contains(&"Bienvenue, Grace H. !".to_owned()));
    assert!(translated.contains(&"Ravi de vous voir, Grace H. !".to_owned()));
}

/// Narration speaks the interface language, as the original's (i18n Task 28; until then it
/// kept its English).
#[test]
fn narration_speaks_the_interface_language() {
    let app = general(Vec::new());
    let pin = stored(&app, PIN);
    let english = narration::utterance(&app, &pin, Some(GUILD));
    assert_eq!(
        english.as_deref(),
        Some("Charlie pinned a message to this channel. See all pinned messages.")
    );
    assert_eq!(
        french(|| narration::utterance(&app, &pin, Some(GUILD))).as_deref(),
        Some("Charlie a épinglé un message dans ce salon. Voir tous les messages épinglés.")
    );
}

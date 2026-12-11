//! The community and channel settings in another language (i18n plan Task 17): the
//! community's Overview and Moderation tabs, the role editor, the channel's Overview and its
//! Permissions tab draw their texts in the interface language, with a French test catalogue
//! (translations from the original's `fr` catalogue, the client's own strings translated
//! here), while what comes from the community (its name, a role's, a category's) is shown as
//! it is; the sentences built with `format!` are ICU messages that write today's English,
//! and the hand-written plurals are plural messages.

use std::sync::LazyLock;

use flaxative_core::admin::AdminAction;
use flaxative_core::admin::channel::ChannelTab;
use flaxative_core::admin::guild::GuildTab;
use flaxative_core::admin::roles::RoleAction;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::screens::entity_settings::channel::{self, overview, permissions, voice};
use flaxative_ui::screens::entity_settings::guild::{self, banners, role_editor, soundboard};
use flaxative_ui::screens::main::media;
use fluxer_proto::Snowflake;
use secrecy::SecretString;
use url::Url;

mod common;
mod headless;

use common::{GUILD, LOGIN_OK, WELL_KNOWN, dispatch};
use headless::Harness;

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
/// #general of "Forked", in the category "Lobby", synced with it.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// #announcements, which denies @everyone a few things: not synced with "Lobby".
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
/// The voice channel "Hangout".
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);
/// The Helpers role of "Forked".
const HELPERS: Snowflake = Snowflake(1_554_245_932_155_928_580);

/// French, as the original's `fr` catalogue has these messages (the client's own strings
/// translated for the test).
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    let plain = [
        // Community settings → Overview.
        ("Branding", "Image de marque"),
        ("Idle settings", "Paramètres d'inactivité"),
        ("AFK timeout", "Délai d'inactivité"),
        (
            "Default notification settings",
            "Paramètres de notification par défaut",
        ),
        // → Moderation.
        ("Member verification", "Vérification des membres"),
        ("Content filtering", "Filtrage du contenu"),
        ("Low", "Faible"),
        (
            "Requires a verified email address.",
            "Nécessite une adresse e-mail vérifiée.",
        ),
        // → Roles.
        (
            "Configure role settings and permissions",
            "Configurer les paramètres et les permissions du rôle",
        ),
        ("Role name", "Nom du rôle"),
        ("Edit \"{0}\"", "Modifier « {0} »"),
        (
            "Members with the \"{mentionEveryonePermissionLabel}\" permission can always mention roles, regardless of this setting.",
            "Les membres disposant de la permission « {mentionEveryonePermissionLabel} » peuvent toujours mentionner des rôles, quel que soit ce paramètre.",
        ),
        ("Back to settings", "Retour aux paramètres"),
        // Channel settings → Overview.
        ("Slowmode", "Mode lent"),
        ("Announcement channel", "Canal d'annonces"),
        // → Permissions.
        (
            "This channel is synced with the parent category <0>{0}</0>.",
            "Ce salon est synchronisé avec la catégorie parente <0>{0}</0>.",
        ),
        (
            "This channel is not synced with the parent category <0>{0}</0>.",
            "Ce salon n'est pas synchronisé avec la catégorie parente <0>{0}</0>.",
        ),
        // The voice settings.
        ("Voice quality", "Qualité vocale"),
        ("Participant limit", "Limite de participants"),
        // Plurals.
        (
            "{count, plural, =0 {∞ No limit} one {# participant} other {# participants}}",
            "{count, plural, =0 {∞ Aucune limite} one {# participant} other {# participants}}",
        ),
        (
            "{count, plural, one {# connection} other {# connections}}",
            "{count, plural, one {# connexion} other {# connexions}}",
        ),
        (
            "{hours, plural, one {# hour} other {# hours}}",
            "{hours, plural, one {# heure} other {# heures}}",
        ),
        (
            "{minutes, plural, one {# minute} other {# minutes}}",
            "{minutes, plural, one {# minute} many {# minutes} other {# minutes}}",
        ),
        (
            "{seconds, plural, one {# second} other {# seconds}}",
            "{seconds, plural, one {# seconde} many {# secondes} other {# secondes}}",
        ),
        ("Off", "Désactivé"),
        // Sentences with an argument.
        ("Edit {name}", "Modifier {name}"),
        ("Uploaded by {name}", "Ajouté par {name}"),
        ("{duration} · {volume} volume", "{duration} · volume {volume}"),
        // The client's own.
        ("Worn by {count}", "Porté par {count}"),
    ]
    .map(|(source, translation)| Entry {
        context: None,
        source: source.to_owned(),
        translation: translation.to_owned(),
    });
    // The topic field's label, which the original tells apart by a context.
    let topic = Entry {
        context: Some("channel-topic-field".to_owned()),
        source: "Topic".to_owned(),
        translation: "Sujet".to_owned(),
    };
    Catalogue::from_entries(plain.into_iter().chain([topic]))
});

fn french<T>(f: impl FnOnce() -> T) -> T {
    flaxative_i18n::with_catalogue("fr", &FRENCH, f)
}

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

/// Logged in as the owner of "Forked", the community open.
fn logged_in() -> App {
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
    app
}

/// The owner's community settings on `tab`.
fn guild_on(tab: GuildTab) -> App {
    let mut app = logged_in();
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(tab),
        },
    )));
    app
}

/// The owner's settings of `channel_id` on `tab`.
fn channel_on(channel_id: Snowflake, tab: ChannelTab) -> App {
    let mut app = logged_in();
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenChannelSettings {
            channel_id,
            tab: Some(tab),
        },
    )));
    app
}

/// The texts of the community settings screen, in the current language.
fn guild_texts(app: &App) -> Vec<String> {
    let model = guild::model(app).expect("community settings are open");
    let state = guild::State::default();
    let media = media::State::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(app, &model, &state, &media));
    harness.texts(&mut frame)
}

/// The texts of the channel settings screen, in the current language.
fn channel_texts(app: &App) -> Vec<String> {
    let model = channel::model(app).expect("channel settings are open");
    let state = channel::State::default();
    let media = media::State::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(channel::view_with(app, &model, &state, &media));
    harness.texts(&mut frame)
}

#[test]
fn guild_overview_is_translated() {
    let app = guild_on(GuildTab::Overview);
    let english = guild_texts(&app);
    assert!(has(&english, "Branding"), "{english:?}");
    let shown = french(|| guild_texts(&app));
    for label in [
        "Image de marque",
        "Paramètres d'inactivité",
        "Délai d'inactivité",
        "Paramètres de notification par défaut",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "Branding"), "{shown:?}");
    // The community's name, in the sidebar's title, is as it is.
    assert!(has(&shown, "Forked"), "{shown:?}");
}

#[test]
fn guild_moderation_is_translated() {
    let app = guild_on(GuildTab::Moderation);
    let shown = french(|| guild_texts(&app));
    for label in [
        "Vérification des membres",
        "Filtrage du contenu",
        "Faible",
        "Nécessite une adresse e-mail vérifiée.",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "Member verification"), "{shown:?}");
}

#[test]
fn role_editor_is_translated() {
    let mut app = guild_on(GuildTab::Roles);
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Role(
        RoleAction::Select(HELPERS),
    ))));
    let english = guild_texts(&app);
    assert!(has(&english, "Edit \"Helpers\""), "{english:?}");
    let shown = french(|| guild_texts(&app));
    for label in [
        // The role's name is the argument, as it is.
        "Modifier « Helpers »",
        "Configurer les paramètres et les permissions du rôle",
        "Nom du rôle",
        "Retour aux paramètres",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "Configure role settings and permissions"));
}

#[test]
fn channel_overview_is_translated() {
    let app = channel_on(GENERAL, ChannelTab::Overview);
    let english = channel_texts(&app);
    assert!(
        has(&english, "Topic") && has(&english, "Slowmode"),
        "{english:?}"
    );
    let shown = french(|| channel_texts(&app));
    // "Topic" takes the original's context.
    for label in ["Sujet", "Mode lent", "Canal d'annonces"] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "Slowmode"), "{shown:?}");

    let app = channel_on(HANGOUT, ChannelTab::Overview);
    let shown = french(|| channel_texts(&app));
    for label in ["Qualité vocale", "Limite de participants"] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
}

#[test]
fn channel_permissions_banner_is_translated() {
    // English: the words before the category's name, its name, the full stop, as before.
    let app = channel_on(GENERAL, ChannelTab::Permissions);
    let english = channel_texts(&app);
    for piece in [permissions::SYNCED, "Lobby", "."] {
        assert!(has(&english, piece), "{piece}: {english:?}");
    }
    let shown = french(|| channel_texts(&app));
    for piece in [
        "Ce salon est synchronisé avec la catégorie parente",
        "Lobby",
    ] {
        assert!(has(&shown, piece), "{piece}: {shown:?}");
    }
    assert!(!has(&shown, permissions::SYNCED), "{shown:?}");

    let app = channel_on(ANNOUNCEMENTS, ChannelTab::Permissions);
    let english = channel_texts(&app);
    assert!(has(&english, permissions::NOT_SYNCED), "{english:?}");
    let shown = french(|| channel_texts(&app));
    assert!(
        has(
            &shown,
            "Ce salon n'est pas synchronisé avec la catégorie parente"
        ),
        "{shown:?}"
    );
}

#[test]
fn entity_settings_plurals() {
    // English as before.
    assert_eq!(overview::slowmode_text(0), "Off");
    assert_eq!(overview::slowmode_text(1), "1 second");
    assert_eq!(overview::slowmode_text(3661), "1 hour, 1 minute, 1 second");
    assert_eq!(overview::slowmode_text(7320), "2 hours, 2 minutes");
    assert_eq!(voice::participant_limit_text(0), "∞ No limit");
    assert_eq!(voice::participant_limit_text(1), "1 participant");
    assert_eq!(voice::participant_limit_text(25), "25 participants");
    assert_eq!(voice::connection_limit_text(1), "1 connection");
    assert_eq!(voice::connection_limit_text(5), "5 connections");
    assert_eq!(voice::kbps_text(64), "64 kbps");

    french(|| {
        assert_eq!(overview::slowmode_text(0), "Désactivé");
        assert_eq!(overview::slowmode_text(7200), "2 heures");
        assert_eq!(overview::slowmode_text(1), "1 seconde");
        // Joined as a unit list of the interface language.
        let both = overview::slowmode_text(90);
        assert!(
            both.starts_with("1 minute")
                && both.ends_with("30 secondes")
                && both != "1 minute, 30 secondes",
            "{both}"
        );
        assert_eq!(voice::participant_limit_text(0), "∞ Aucune limite");
        assert_eq!(voice::participant_limit_text(2), "2 participants");
        assert_eq!(voice::connection_limit_text(5), "5 connexions");
    });
}

#[test]
fn entity_settings_sentences() {
    // English as before.
    assert_eq!(role_editor::title("Helpers"), "Edit \"Helpers\"");
    assert_eq!(
        soundboard::details(3000, 1.0, Some("Ada")),
        "3s · 100% volume · Uploaded by Ada"
    );
    assert_eq!(soundboard::edit_label("wave"), "Edit wave");
    assert_eq!(banners::worn_by_text(3), "Worn by 3");
    assert_eq!(banners::creator_text("Ada"), "Uploaded by Ada");
    let mention = role_editor::allow_mentions_description();
    assert!(
        mention.starts_with("Members with the \"")
            && mention
                .ends_with("\" permission can always mention roles, regardless of this setting."),
        "{mention}"
    );

    // French; the names are the arguments, as they are.
    french(|| {
        assert_eq!(role_editor::title("Helpers"), "Modifier « Helpers »");
        assert_eq!(
            soundboard::details(3000, 1.0, Some("Ada")),
            "3s · volume 100% · Ajouté par Ada"
        );
        assert_eq!(soundboard::edit_label("wave"), "Modifier wave");
        assert_eq!(banners::worn_by_text(3), "Porté par 3");
        assert!(
            role_editor::allow_mentions_description().starts_with("Les membres disposant"),
            "{}",
            role_editor::allow_mentions_description()
        );
    });
}

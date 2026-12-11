//! The DMs, the sidebar, the friends and members pages and the profiles in another language
//! (i18n plan Task 21): their texts are drawn in the interface language, with a French test
//! catalogue (translations from the original's `fr` catalogue, the client's own strings
//! translated here), while what comes from the people and communities (a name, a group's
//! name, a game) is shown as it is; the sentences built with `format!` are ICU messages that
//! write today's English, and the hand-written plurals are plural messages.

use std::sync::LazyLock;

use flaxative_core::format::FormatLocale;
use flaxative_core::selectors::dm_welcome;
use flaxative_core::switcher::switcher;
use flaxative_core::time::TimeSettings;
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, ProfileTab, SwitcherAction, UserAction,
};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::Local;
use flaxative_ui::screens::main::dms::{
    self, animated_crop, friend_picker, group_settings, welcome,
};
use flaxative_ui::screens::main::members_page as table;
use flaxative_ui::screens::main::{
    self, Message, banner_upload, cosmetics_picker, flag_picker, header, member_list,
    personal_banner, profile_popout, quick_switcher, status_popout,
};
use fluxer_proto::{Snowflake, Timestamp, UserProfileResponse};
use time::UtcOffset;

mod common;
mod headless;

use common::{DM_ADA, GENERAL, GRACE, GROUP_DM as GROUP, GUILD, textchat_app, user};
use headless::Harness;

/// French, as the original's `fr` catalogue has these messages (the client's own strings
/// translated for the test).
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    let plain = [
        // The DMs.
        (
            "Say hi to <0>{displayName}</0>. Your DM starts here.",
            "Dites bonjour à <0>{displayName}</0>. Votre conversation privée commence ici.",
        ),
        (
            "Welcome to <0>{displayName}</0>. Add friends to get the group going.",
            "Bienvenue sur <0>{displayName}</0>. Ajoutez des amis pour lancer le groupe.",
        ),
        ("Select friends", "Sélectionner des amis"),
        ("Choose friends to message.", "Choisissez des amis à qui écrire."),
        ("Create group DM", "Créer une conversation de groupe"),
        ("Cancel", "Annuler"),
        ("Edit group", "Modifier le groupe"),
        ("Group icon", "Icône du groupe"),
        ("Group name", "Nom du groupe"),
        ("Upload icon", "Importer une icône"),
        ("Save", "Enregistrer"),
        ("Preparing", "Préparation"),
        ("Cropping {percent}%", "Recadrage de {percent}%"),
        // The header.
        ("Hide chat", "Masquer le chat"),
        (
            "Show chat with {count, plural, one {# unread message} other {# unread messages}}",
            "Afficher le chat avec {count, plural, one {# message non lu} other {# messages non lus}}",
        ),
        // The member list.
        ("Show less", "Afficher moins"),
        (
            "{remaining, plural, one {+# more} other {+# more}}",
            "{remaining, plural, one {+# de plus} other {+# de plus}}",
        ),
        ("Show all ({count})", "Tout afficher ({count})"),
        // The quick switcher.
        (
            "Start searches with <0>{peoplePrefix}</0> <1>{textChannelPrefix}</1> <2>{voiceChannelPrefix}</2> <3>{communityPrefix}</3> to narrow down results.",
            "Commencez vos recherches avec <0>{peoplePrefix}</0> <1>{textChannelPrefix}</1> <2>{voiceChannelPrefix}</2> <3>{communityPrefix}</3> pour affiner les résultats.",
        ),
        // The profiles and the cosmetics.
        ("Playing {name}", "Joue à {name}"),
        (
            "{count, plural, one {Applied in # community.} other {Applied in # communities.}}",
            "{count, plural, one {Appliqué dans # communauté.} other {Appliqué dans # communautés.}}",
        ),
        (
            "{count, plural, one {# community blocks this banner and was skipped.} other {# communities block this banner and were skipped.}}",
            "{count, plural, one {# communauté bloque cette bannière et a été ignorée.} other {# communautés bloquent cette bannière et ont été ignorées.}}",
        ),
        (
            "{count, plural, one {Not applied: # community blocks this banner.} other {Not applied: # communities block this banner.}}",
            "{count, plural, one {Non appliqué : # communauté bloque cette bannière.} other {Non appliqué : # communautés bloquent cette bannière.}}",
        ),
        (
            "{count, plural, one {# doesn't show members' own banners; your banner below shows there.} other {# don't show members' own banners; your banner below shows there.}}",
            "{count, plural, one {# n’affiche pas les bannières des membres ; la vôtre ci-dessous s’y affiche.} other {# n’affichent pas les bannières des membres ; la vôtre ci-dessous s’y affiche.}}",
        ),
        (
            "{community} doesn't show flag banners. Members here see the banner below instead.",
            "{community} n’affiche pas les bannières de drapeau. Les membres y voient la bannière ci-dessous.",
        ),
        (
            "{community} doesn't show members' own banners. Members here see the banner below instead.",
            "{community} n’affiche pas les bannières des membres. Les membres y voient la bannière ci-dessous.",
        ),
        ("{sent} of {total}", "{sent} sur {total}"),
        (
            "Preview of your banner, cut to 5:1 from the middle",
            "Aperçu de votre bannière, coupée en 5:1 au milieu",
        ),
        (
            "{count, plural, one {# doesn't show banners from other communities.} other {# don't show banners from other communities.}}",
            "{count, plural, one {# n’affiche pas les bannières d’autres communautés.} other {# n’affichent pas les bannières d’autres communautés.}}",
        ),
        // The profile popout and the full profile.
        (
            "{additionalCount, plural, one {And # other call} other {And # other calls}}",
            "{additionalCount, plural, one {Et # autre appel} many {Et # autres appels} other {Et # autres appels}}",
        ),
        ("In voice", "En vocal"),
        ("Local time", "Heure locale"),
        ("Member since", "Membre depuis"),
        ("Connections", "Connexions"),
        ("Note", "Note"),
        ("Click to add a note", "Cliquer pour ajouter une note"),
        // The status popout.
        ("Set a custom status", "Définir un statut personnalisé"),
        ("Switch accounts", "Changer de compte"),
        ("Copy user ID", "Copier l'identifiant de l'utilisateur"),
        ("Edit profile", "Modifier le profil"),
        // The members page.
        ("Members", "Membres"),
        ("Recent members", "Membres récents"),
        ("Sort", "Trier"),
        ("Name", "Nom"),
        ("Rows per page", "Lignes par page"),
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

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

#[test]
fn dm_welcome_is_translated() {
    let app = textchat_app(None);
    let dm = dm_welcome(&app, DM_ADA).expect("the DM's welcome");
    let group = dm_welcome(&app, GROUP).expect("the group's welcome");
    french(|| {
        // The name is the tag's text, in bold, as it is.
        assert_eq!(
            welcome::sentence(&dm),
            [
                ("Dites bonjour à ".to_owned(), false),
                ("Ada L.".to_owned(), true),
                (
                    ". Votre conversation privée commence ici.".to_owned(),
                    false
                ),
            ]
        );
        assert_eq!(
            welcome::sentence(&group),
            [
                ("Bienvenue sur ".to_owned(), false),
                ("Weekend plans".to_owned(), true),
                (
                    ". Ajoutez des amis pour lancer le groupe.".to_owned(),
                    false
                ),
            ]
        );
    });
}

/// The texts of the open "Select friends" modal, in the current language.
fn picker_texts(app: &App, local: &Local) -> Vec<String> {
    let model = friend_picker::model(app, "").expect("the modal");
    let mut harness = Harness::new();
    let mut frame = harness.frame(friend_picker::view(&model, &local.media));
    harness.texts(&mut frame)
}

#[test]
fn friend_picker_is_translated() {
    let mut app = textchat_app(None);
    let mut local = Local::default();
    for action in main::update(&mut local, Message::Dms(dms::Message::CreateDm), &app) {
        app.apply(CoreEvent::User(action));
    }
    let english = picker_texts(&app, &local);
    assert!(
        has(&english, friend_picker::TITLE) && has(&english, "Ada L."),
        "{english:?}"
    );
    let shown = french(|| picker_texts(&app, &local));
    for label in [
        "Sélectionner des amis",
        "Choisissez des amis à qui écrire.",
        "Annuler",
        "Créer une conversation de groupe",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, friend_picker::TITLE), "{shown:?}");
    // The friends' names are as they are.
    assert!(has(&shown, "Ada L."), "{shown:?}");
}

#[test]
fn group_settings_are_translated() {
    let app = textchat_app(None);
    let form = group_settings::Form::open(&app, GROUP).expect("the group's settings");
    let local = Local::default();
    let texts = || {
        let model = group_settings::model(&app, &form);
        let mut harness = Harness::new();
        let mut frame = harness.frame(group_settings::view(&model, &local.media, None));
        harness.texts(&mut frame)
    };
    let english = texts();
    assert!(has(&english, group_settings::TITLE), "{english:?}");
    let shown = french(texts);
    for label in [
        "Modifier le groupe",
        "Icône du groupe",
        "Nom du groupe",
        "Importer une icône",
        "Annuler",
        "Enregistrer",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, group_settings::TITLE), "{shown:?}");
}

#[test]
fn animated_crop_is_translated() {
    use animated_crop::Progress;
    assert_eq!(
        animated_crop::progress_label(&Progress::Cropping(42)),
        "Cropping 42%"
    );
    let max = 10 * 1024 * 1024;
    assert_eq!(
        animated_crop::CropError::TooLarge(max).message(""),
        format!(
            "Cropped image is too large. Choose a smaller area or a smaller file (max {}).",
            flaxative_ui::widgets::message_content::file_card::format_size(max)
        )
    );
    french(|| {
        assert_eq!(
            animated_crop::progress_label(&Progress::Preparing),
            "Préparation"
        );
        assert_eq!(
            animated_crop::progress_label(&Progress::Cropping(42)),
            "Recadrage de 42%"
        );
    });
}

#[test]
fn header_plurals() {
    assert_eq!(
        header::chat_label(false, 1),
        "Show chat with 1 unread message"
    );
    assert_eq!(
        header::chat_label(false, 3),
        "Show chat with 3 unread messages"
    );
    french(|| {
        assert_eq!(header::chat_label(true, 2), "Masquer le chat");
        assert_eq!(
            header::chat_label(false, 1),
            "Afficher le chat avec 1 message non lu"
        );
        assert_eq!(
            header::chat_label(false, 3),
            "Afficher le chat avec 3 messages non lus"
        );
    });
}

#[test]
fn member_list_plurals() {
    let cap = member_list::GROUP_ROW_CAP;
    assert_eq!(member_list::more_label(cap + 1, false), "+1 more");
    assert_eq!(member_list::more_label(cap + 4, false), "+4 more");
    assert_eq!(member_list::show_all_label(5, false), "Show all (5)");
    assert_eq!(member_list::show_all_label(5, true), "Show less");
    french(|| {
        assert_eq!(member_list::more_label(cap + 4, false), "+4 de plus");
        assert_eq!(member_list::more_label(cap + 4, true), "Afficher moins");
        assert_eq!(member_list::show_all_label(5, false), "Tout afficher (5)");
    });
}

#[test]
fn quick_switcher_footer_is_translated() {
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    user(&mut app, UserAction::Switcher(SwitcherAction::Open));
    let local = Local::default();
    let texts = || {
        let model = switcher(&app);
        let mut harness = Harness::new();
        let mut frame = harness.frame(quick_switcher::view(&model, &app, &local.media));
        harness.texts(&mut frame)
    };
    let english = texts();
    assert!(
        has(&english, quick_switcher::FOOTER_START) && has(&english, quick_switcher::FOOTER_END),
        "{english:?}"
    );
    let shown = french(texts);
    for word in [
        "Commencez vos recherches avec",
        "@",
        "#",
        "!",
        "*",
        "pour affiner les résultats.",
    ] {
        assert!(has(&shown, word), "{word}: {shown:?}");
    }
    assert!(!has(&shown, quick_switcher::FOOTER_START), "{shown:?}");
}

#[test]
fn cosmetics_plurals() {
    assert_eq!(
        cosmetics_picker::everywhere_text(1, 0),
        "Applied in 1 community."
    );
    assert_eq!(
        cosmetics_picker::everywhere_text(3, 1),
        "Applied in 3 communities. 1 community blocks this banner and was skipped."
    );
    assert_eq!(
        cosmetics_picker::everywhere_text(0, 2),
        "Not applied: 2 communities block this banner."
    );
    assert_eq!(
        cosmetics_picker::everywhere_text_with_hidden(12, 0, 2),
        "Applied in 12 communities. 2 don't show members' own banners; your banner below shows there."
    );
    assert_eq!(
        cosmetics_picker::everywhere_text_hidden_by(
            5,
            0,
            1,
            cosmetics_picker::HiddenKind::OtherCommunity
        ),
        "Applied in 5 communities. 1 doesn't show banners from other communities."
    );
    french(|| {
        assert_eq!(
            cosmetics_picker::everywhere_text(3, 2),
            "Appliqué dans 3 communautés. 2 communautés bloquent cette bannière et ont été ignorées."
        );
        assert_eq!(
            cosmetics_picker::everywhere_text(0, 1),
            "Non appliqué : 1 communauté bloque cette bannière."
        );
        assert_eq!(
            cosmetics_picker::everywhere_text_with_hidden(1, 0, 1),
            "Appliqué dans 1 communauté. 1 n’affiche pas les bannières des membres ; la vôtre ci-dessous s’y affiche."
        );
        assert_eq!(
            cosmetics_picker::everywhere_text_hidden_by(
                5,
                0,
                2,
                cosmetics_picker::HiddenKind::OtherCommunity
            ),
            "Appliqué dans 5 communautés. 2 n’affichent pas les bannières d’autres communautés."
        );
    });
}

#[test]
fn profiles_and_banners_are_translated() {
    assert_eq!(
        status_popout::playing("Example Quest"),
        "Playing Example Quest"
    );
    assert_eq!(
        flag_picker::hidden_line("Forked"),
        "Forked doesn't show flag banners. Members here see the banner below instead."
    );
    french(|| {
        // The game's and the community's names are as they are.
        assert_eq!(
            status_popout::playing("Example Quest"),
            "Joue à Example Quest"
        );
        assert_eq!(
            flag_picker::hidden_line("Forked"),
            "Forked n’affiche pas les bannières de drapeau. Les membres y voient la bannière ci-dessous."
        );
        assert_eq!(
            personal_banner::hidden_text("Forked"),
            "Forked n’affiche pas les bannières des membres. Les membres y voient la bannière ci-dessous."
        );
        assert!(
            personal_banner::progress_text(10, 20).contains(" sur "),
            "{}",
            personal_banner::progress_text(10, 20)
        );
        assert_eq!(
            banner_upload::Host::Personal.preview_text(),
            "Aperçu de votre bannière, coupée en 5:1 au milieu"
        );
    });
}

#[test]
fn members_dates_follow_the_regional_format() {
    // 14 November 2026, 18:15 UTC.
    let at = Timestamp::from_unix_millis(1_794_680_100_000).expect("a timestamp");
    let english = table::absolute(at, UtcOffset::UTC);
    assert_eq!(
        table::absolute_in(at, UtcOffset::UTC, TimeSettings::default()),
        english
    );
    let fr = FormatLocale::parse("fr").expect("a known locale");
    let shown = table::absolute_in(at, UtcOffset::UTC, TimeSettings::default().with_locale(fr));
    assert!(
        shown.contains("novembre") && shown.contains("2026"),
        "{shown}"
    );
}

const GRACE_PROFILE: &str = include_str!("../../../fixtures/dailyuse/profile_grace.json");

/// The texts of the main screen and of what floats over it, in the current language.
fn screen(app: &App, local: &Local) -> Vec<String> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    let mut texts = harness.texts(&mut frame);
    texts.extend(
        harness
            .overlay(&mut frame)
            .unwrap_or_default()
            .into_iter()
            .map(|(text, _)| text),
    );
    texts
}

/// Grace's profile, answered in Forked.
fn answer_grace(app: &mut App) {
    let profile: UserProfileResponse = serde_json::from_str(GRACE_PROFILE).expect("profile");
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(GRACE),
        guild_id: Some(GUILD),
        profile: Box::new(profile),
    }));
}

fn updated(app: &mut App, local: &mut Local, message: Message) {
    for action in main::update(local, message, app) {
        app.apply(CoreEvent::User(action));
    }
}

#[test]
fn profile_popout_is_translated() {
    let mut app = common::dailyuse_app();
    let mut local = Local::default();
    updated(
        &mut app,
        &mut local,
        Message::OpenProfile {
            user_id: Snowflake(GRACE),
            guild_id: Some(GUILD),
            bounds: iced::Rectangle::default(),
        },
    );
    answer_grace(&mut app);
    let english = screen(&app, &local);
    for label in ["IN VOICE", "Local time", "Member since"] {
        assert!(has(&english, label), "{label}: {english:?}");
    }
    let shown = french(|| screen(&app, &local));
    for label in ["EN VOCAL", "Heure locale", "Membre depuis"] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "IN VOICE"), "{shown:?}");
    // The name, the community and the channel are as they are.
    for name in ["Grace H.", "Forked", "Small room"] {
        assert!(has(&shown, name), "{name}: {shown:?}");
    }
}

#[test]
fn profile_popout_plurals() {
    assert_eq!(profile_popout::other_calls(1), "And 1 other call");
    assert_eq!(profile_popout::other_calls(3), "And 3 other calls");
    french(|| {
        assert_eq!(profile_popout::other_calls(1), "Et 1 autre appel");
        assert_eq!(profile_popout::other_calls(3), "Et 3 autres appels");
    });
}

#[test]
fn the_bot_tag_is_translated() {
    assert_eq!(profile_popout::bot_label(), "BOT");
    // The original's "Bot" is "Bot" in French too: the pseudo-locale shows it goes through
    // the catalogue.
    let pseudo = flaxative_i18n::with_language("x-pseudo", profile_popout::bot_label);
    assert_ne!(pseudo, "BOT");
    assert_eq!(pseudo, pseudo.to_uppercase());
}

#[test]
fn profile_modal_is_translated() {
    let mut app = common::dailyuse_app();
    let local = Local::default();
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(GRACE),
            guild_id: Some(GUILD),
            tab: ProfileTab::default(),
        },
    );
    answer_grace(&mut app);
    let english = screen(&app, &local);
    for label in ["Connections", "Click to add a note", "IN VOICE"] {
        assert!(has(&english, label), "{label}: {english:?}");
    }
    let shown = french(|| screen(&app, &local));
    for label in [
        "Connexions",
        "Cliquer pour ajouter une note",
        "EN VOCAL",
        "Heure locale",
        "Membre depuis",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    // The connections are as they are.
    assert!(has(&shown, "grace.dev"), "{shown:?}");
}

#[test]
fn status_popout_is_translated() {
    let mut app = common::dailyuse_app();
    let mut local = Local::default();
    updated(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Open(iced::Rectangle::default())),
    );
    let english = screen(&app, &local);
    assert!(has(&english, "Set a custom status"), "{english:?}");
    let shown = french(|| screen(&app, &local));
    for label in [
        "Définir un statut personnalisé",
        "Changer de compte",
        "Copier l'identifiant de l'utilisateur",
        "Modifier le profil",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "Set a custom status"), "{shown:?}");
}

/// The devserver `serveradmin` scenario, logged in, in Forked's #general.
fn serveradmin_app() -> App {
    const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
    let mut app = App::new(CoreConfig::new(
        url::Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(common::WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(common::LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(common::dispatch(READY)));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app
}

#[test]
fn members_page_is_translated() {
    let mut app = serveradmin_app();
    common::members::open_page(&mut app, common::members::search_page(25, 0));
    let local = Local::default();
    let english = screen(&app, &local);
    for label in ["Members", "Recent members", "Sort", "NAME", "Rows per page"] {
        assert!(has(&english, label), "{label}: {english:?}");
    }
    let shown = french(|| screen(&app, &local));
    for label in [
        "Membres",
        "Membres récents",
        "Trier",
        "NOM",
        "Lignes par page",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    for label in ["Recent members", "NAME", "Rows per page"] {
        assert!(!has(&shown, label), "{label}: {shown:?}");
    }
}

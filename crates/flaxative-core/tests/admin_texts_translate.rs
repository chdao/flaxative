//! The core's admin, invite and template texts follow the interface language (i18n plan,
//! Task 24): tab names, permission names and descriptions, confirms, refusals, the invite
//! errors and the template preview, with their plurals. English is pinned by the existing
//! tests; these run under a test catalogue, each on its own thread's language
//! (`with_catalogue`).

use std::sync::LazyLock;

use flaxative_core::CoreError;
use flaxative_core::admin::channel::{self, ChannelTab};
use flaxative_core::admin::guild::GuildTab;
use flaxative_core::admin::members::{self, ModerationRequest};
use flaxative_core::admin::overwrites::{self, SyncState};
use flaxative_core::admin::perm_spec::{self, DisabledReason, PermissionScope};
use flaxative_core::admin::{invites as invite_list, roles};
use flaxative_core::invites::InviteError;
use flaxative_core::template_import::{self, LeftOut, PlanCounts};
use flaxative_i18n::{Catalogue, with_catalogue};
use fluxer_proto::models::{JoinSourceType, TemplateFetchError};
use fluxer_proto::{Permissions, Timestamp};

/// French for the texts under test; the role confirm's translation moves the name, to show
/// that an argument may move in the sentence and is never translated.
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_po(concat!(
        "msgid \"\"\nmsgstr \"\"\n\n",
        "msgid \"Roles\"\nmsgstr \"Rôles\"\n\n",
        "msgid \"People\"\nmsgstr \"Personnes\"\n\n",
        "msgid \"Overview\"\nmsgstr \"Vue d'ensemble\"\n\n",
        "msgid \"Kick members\"\nmsgstr \"Expulser des membres\"\n\n",
        "msgid \"Remove members from the community. They can rejoin with a new invite.\"\n",
        "msgstr \"Retirer des membres de la communauté. Ils peuvent revenir avec une nouvelle invitation.\"\n\n",
        "msgid \"Manage permissions\"\nmsgstr \"Gérer les permissions\"\n\n",
        "msgid \"You need the \\\"Manage roles\\\" permission to edit these permissions.\"\n",
        "msgstr \"Il vous faut la permission « Gérer les rôles » pour modifier ces permissions.\"\n\n",
        "msgid \"Are you sure you want to delete the <0>{0}</0> role? Any members with this role will no longer have it.\"\n",
        "msgstr \"Le rôle <0>{0}</0> sera retiré à tous ses membres. Le supprimer ?\"\n\n",
        "msgid \"Failed to kick member. Try again.\"\n",
        "msgstr \"Impossible d'expulser le membre. Réessayez.\"\n\n",
        "msgid \"Invite ({sourceInviteCode})\"\nmsgstr \"Invitation ({sourceInviteCode})\"\n\n",
        "msgid \"Vanity URL\"\nmsgstr \"URL personnalisée\"\n\n",
        "msgid \"This channel is synced with the parent category <0>{0}</0>.\"\n",
        "msgstr \"Ce salon est synchronisé avec la catégorie parente <0>{0}</0>.\"\n\n",
        "msgid \"You're banned\"\nmsgstr \"Vous êtes banni\"\n\n",
        "msgid \"This {theOtherPlatform} template is too large to import.\"\n",
        "msgstr \"Ce modèle {theOtherPlatform} est trop volumineux pour être importé.\"\n\n",
        "msgid \"{count, plural, one {# channel follows} other {# channels follow}} this channel. Converting it to a text channel removes those follows.\"\n",
        "msgstr \"{count, plural, one {# salon suit} other {# salons suivent}} ce salon. Le convertir en salon textuel supprime ces abonnements.\"\n\n",
        "msgid \"{minutes, plural, one {# minute ago} other {# minutes ago}}\"\n",
        "msgstr \"{minutes, plural, one {il y a # minute} other {il y a # minutes}}\"\n\n",
        "msgctxt \"short-relative-time\"\n",
        "msgid \"{count, plural, one {#d} other {#d}}\"\nmsgstr \"{count, plural, one {# j} other {# j}}\"\n\n",
        "msgid \"{count, plural, one {# stage channel} other {# stage channels}} will be created as voice channels\"\n",
        "msgstr \"{count, plural, one {# salon de conférence sera créé} other {# salons de conférence seront créés}} comme salons vocaux\"\n\n",
        "msgid \"You've reached the maximum number of communities you can join ({maxCount, plural, one {{max} community} other {{max} communities}}). Leave a community before joining another one.\"\n",
        "msgstr \"Vous avez atteint le nombre maximum de communautés ({maxCount, plural, one {{max} communauté} other {{max} communautés}}). Quittez-en une avant d'en rejoindre une autre.\"\n\n",
    ))
    .expect("the test catalogue parses")
});

fn french<R>(f: impl FnOnce() -> R) -> R {
    with_catalogue("fr", &FRENCH, f)
}

/// `millis` after a fixed instant.
fn at(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(1_762_000_000_000 + millis).expect("a time")
}

#[test]
fn admin_texts_translate() {
    french(|| {
        assert_eq!(GuildTab::Roles.label(), "Rôles");
        assert_eq!(GuildTab::Bans.group(), Some("Personnes"));
        assert_eq!(ChannelTab::Overview.label(), "Vue d'ensemble");
        assert_eq!(
            perm_spec::title(Permissions::KICK_MEMBERS, PermissionScope::Guild),
            Some("Expulser des membres")
        );
        assert_eq!(
            perm_spec::description(Permissions::KICK_MEMBERS, PermissionScope::Guild),
            Some(
                "Retirer des membres de la communauté. Ils peuvent revenir avec une nouvelle invitation."
            )
        );
        // The channel scope's own title.
        assert_eq!(
            perm_spec::title(Permissions::MANAGE_ROLES, PermissionScope::Channel),
            Some("Gérer les permissions")
        );
        assert_eq!(
            DisabledReason::NeedManageRoles.text(PermissionScope::Channel),
            "Il vous faut la permission « Gérer les rôles » pour modifier ces permissions."
        );
        // A name stays as it is, wherever the translation puts it.
        assert_eq!(
            roles::delete_confirm_text("Moderators"),
            "Le rôle Moderators sera retiré à tous ses membres. Le supprimer ?"
        );
        assert_eq!(
            members::failure_text(ModerationRequest::Kick, &CoreError::Other("x".to_owned())),
            "Impossible d'expulser le membre. Réessayez."
        );
        assert_eq!(
            members::join_method_text(Some(JoinSourceType::InstantInvite), Some("a1b2c3")),
            "Invitation (a1b2c3)"
        );
        assert_eq!(
            members::join_method_text(Some(JoinSourceType::VanityUrl), None),
            "URL personnalisée"
        );
        assert_eq!(
            overwrites::sync_text(SyncState::Synced, "Text channels"),
            "Ce salon est synchronisé avec la catégorie parente Text channels."
        );
        // A text the catalogue lacks stays English.
        assert_eq!(GuildTab::Moderation.label(), "Moderation");
        assert_eq!(
            members::failure_text(ModerationRequest::Ban, &CoreError::Other("x".to_owned())),
            "Failed to ban member. Try again."
        );
    });
    // English, from the same messages.
    assert_eq!(
        roles::delete_confirm_text("Moderators"),
        "Are you sure you want to delete the Moderators role? Any members with this role will no longer have it."
    );
    assert_eq!(
        overwrites::sync_text(SyncState::NotSynced, "Text channels"),
        "This channel is not synced with the parent category Text channels."
    );
}

#[test]
fn invites_texts_translate() {
    french(|| {
        assert_eq!(InviteError::Banned.title(), "Vous êtes banni");
        assert_eq!(
            template_import::fetch_error_text(TemplateFetchError::TooLarge),
            (
                "Ce modèle Discord est trop volumineux pour être importé.".to_owned(),
                false
            )
        );
        // Untranslated: English.
        assert_eq!(
            InviteError::Banned.message(),
            "You are banned from this community and cannot join."
        );
    });
    assert_eq!(
        template_import::fetch_error_text(TemplateFetchError::TooLarge).0,
        "This Discord template is too large to import."
    );
    assert_eq!(
        template_import::invalid_link_text(),
        "Enter a valid Discord template URL or code."
    );
}

#[test]
fn admin_plurals() {
    french(|| {
        assert_eq!(
            channel::announcement_off_text(1),
            "1 salon suit ce salon. Le convertir en salon textuel supprime ces abonnements."
        );
        assert_eq!(
            channel::announcement_off_text(4),
            "4 salons suivent ce salon. Le convertir en salon textuel supprime ces abonnements."
        );
        assert_eq!(
            members::recent_or_relative(at(0), at(5 * 60_000)),
            "il y a 5 minutes"
        );
        assert_eq!(
            invite_list::short_relative_time(at(0), at(3 * 86_400_000)),
            "3 j"
        );
    });
    // English, from the same messages: what the hand-written forms said.
    assert_eq!(
        channel::announcement_off_text(0),
        "Converting this channel to a text channel removes every channel that follows it."
    );
    assert_eq!(
        channel::announcement_off_text(1),
        "1 channel follows this channel. Converting it to a text channel removes those follows."
    );
    assert_eq!(
        channel::announcement_off_text(2),
        "2 channels follow this channel. Converting it to a text channel removes those follows."
    );
    let minute = 60_000;
    let day = 1_440 * minute;
    for (ago, text) in [
        (0, "1 minute ago"),
        (59 * minute, "59 minutes ago"),
        (60 * minute, "1 hour ago"),
        (5 * 60 * minute, "5 hours ago"),
        (day, "1 day ago"),
        (8 * day, "1 week ago"),
        (65 * day, "2 months ago"),
        (800 * day, "2 years ago"),
    ] {
        assert_eq!(members::recent_or_relative(at(0), at(ago)), text);
    }
    assert_eq!(invite_list::short_relative_time(at(0), at(0)), "now");
    assert_eq!(invite_list::short_relative_time(at(0), at(45 * day)), "1mo");
}

#[test]
fn invites_plurals() {
    french(|| {
        assert_eq!(
            LeftOut::StageAsVoice(1).text(),
            "1 salon de conférence sera créé comme salons vocaux"
        );
        assert_eq!(
            LeftOut::StageAsVoice(3).text(),
            "3 salons de conférence seront créés comme salons vocaux"
        );
        assert_eq!(
            InviteError::TooManyCommunities { max: 3 }.message(),
            "Vous avez atteint le nombre maximum de communautés (3 communautés). Quittez-en une avant d'en rejoindre une autre."
        );
    });
    assert_eq!(
        LeftOut::StageAsVoice(1).text(),
        "1 stage channel will be created as voice channels"
    );
    assert_eq!(
        LeftOut::Unreadable(2).text(),
        "2 entries that couldn't be read"
    );
    assert_eq!(
        LeftOut::UnsupportedChannels {
            names: vec!["stage".to_owned(), "store".to_owned()],
            count: 4,
        }
        .text(),
        "4 channels of a type Fluxer doesn't have: #stage, #store and 2 more"
    );
    assert_eq!(
        LeftOut::Permissions {
            names: vec!["Create polls"],
            unnamed: 1,
        }
        .text(),
        "Permissions Fluxer doesn't have: Create polls, 1 unknown permission"
    );
    assert_eq!(
        PlanCounts {
            text: 1,
            forum: 0,
            voice: 2,
            categories: 1,
            roles: 0,
        }
        .text(),
        "1 text channel, 2 voice channels, 1 category, 0 roles"
    );
    assert_eq!(
        InviteError::TooManyCommunities { max: 1 }.message(),
        "You've reached the maximum number of communities you can join (1 community). Leave a community before joining another one."
    );
    assert_eq!(
        InviteError::TooManyCommunities { max: 1_500 }.message(),
        "You've reached the maximum number of communities you can join (1,500 communities). Leave a community before joining another one."
    );
}

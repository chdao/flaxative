//! The widgets and the message content in another language (i18n plan Task 22): their texts
//! are drawn in the interface language, with a French test catalogue (translations from the
//! original's `fr` catalogue, the client's own strings translated here), while what comes from
//! people (a name, an emoji, a provider) is shown as it is; the sentences built with
//! `format!` are ICU messages that write today's English, and the hand-written plurals are
//! plural messages.

use std::sync::LazyLock;

use flaxative_core::chat::EmojiRef;
use flaxative_core::chat::reactions::ReactionModel;
use flaxative_core::time::TimeSettings;
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::screens::main::background_gallery;
use flaxative_ui::widgets::message_content::attachments::HoverTool;
use flaxative_ui::widgets::message_content::reply_preview::ReplyPreview;
use flaxative_ui::widgets::message_content::{reactions, text_preview};
use flaxative_ui::widgets::message_list::dividers;
use flaxative_ui::widgets::voice_state_icons::VoiceStateIcons;
use flaxative_ui::widgets::{color_field, date_time_picker, live_badge, tri_state};
use time::macros::{date, datetime};
use time::{OffsetDateTime, UtcOffset};

mod headless;

use headless::Harness;

/// French, as the original's `fr` catalogue has these messages (the client's own strings
/// translated for the test).
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    let plain = [
        // Message content.
        ("Original message was deleted", "Le message original a été supprimé"),
        ("Delete", "Supprimer"),
        ("Download", "Télécharger"),
        ("Unable to load preview.", "Impossible de charger l'aperçu."),
        (
            "File is too large for inline preview (limit {previewLimitKb} KB).",
            "Fichier trop volumineux pour l'aperçu intégré (limite {previewLimitKb} Ko).",
        ),
        (
            "{count, plural, one {Expand (# line)} other {Expand (# lines)}}",
            "{count, plural, one {Développer (# ligne)} other {Développer (# lignes)}}",
        ),
        (
            "{count, plural, one {Collapse (# row)} other {Collapse (# rows)}}",
            "{count, plural, one {Réduire (# ligne)} other {Réduire (# lignes)}}",
        ),
        (
            "{count, plural, one {... (# line left)} other {... (# lines left)}}",
            "{count, plural, one {... (# ligne restante)} other {... (# lignes restantes)}}",
        ),
        (
            "{count, plural, one {# other} other {# others}}",
            "{count, plural, one {# autre} other {# autres}}",
        ),
        (
            "{reactorCount, plural, one {{emojiName} reacted by {reactors}} other {{emojiName} reacted by {reactors}}}",
            "{reactorCount, plural, one {{reactors} a réagi avec {emojiName}} other {{reactors} ont réagi avec {emojiName}}}",
        ),
        (
            "{unreadCount, plural, one {# new message} other {# new messages}} since {compactTime}",
            "{unreadCount, plural, one {# nouveau message} other {# nouveaux messages}} depuis {compactTime}",
        ),
        // Widgets.
        ("Live", "En direct"),
        ("Deny", "Refuser"),
        ("Allow", "Autoriser"),
        ("You are deafened", "Le son est désactivé pour vous"),
        ("Time", "Heure"),
        ("Select a date and time", "Sélectionner une date et une heure"),
        (
            "Type a color (hex, rgb(), hsl(), or name) or use the picker.",
            "Saisissez une couleur (hex, rgb(), hsl() ou nom) ou utilisez le sélecteur.",
        ),
        ("Reset", "Réinitialiser"),
        // The background gallery.
        (
            "{backgroundCount} / {maxBackgroundImages} {backgroundCount, plural, one {custom background} other {custom backgrounds}}",
            "{backgroundCount} / {maxBackgroundImages} {backgroundCount, plural, one {arrière-plan personnalisé} many {arrière-plans personnalisés} other {arrière-plans personnalisés}}",
        ),
        (
            "or pick a GIF from {gifProviderName}",
            "ou choisir un GIF sur {gifProviderName}",
        ),
        ("Get {premiumProductName}", "Obtenir {premiumProductName}"),
        (
            "Max size: {BACKGROUND_MEDIA_MAX_SIZE_LABEL}.",
            "Taille maximale : {BACKGROUND_MEDIA_MAX_SIZE_LABEL}.",
        ),
        ("Backgrounds", "Arrière-plans"),
        // Mentions of what is not known.
        ("unknown-channel", "salon-inconnu"),
        ("unknown-role", "rôle-inconnu"),
        // Relative timestamps (`<t:…:R>`).
        (
            "{hours, plural, one {# hour ago} other {# hours ago}}",
            "Il y a {hours, plural, one {# heure} other {# heures}}",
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
            "{count, plural, one {in # day} other {in # days}}",
            "{count, plural, one {dans # jour} other {dans # jours}}",
        ),
        (
            "{seconds, plural, one {in # second} other {in # seconds}}",
            "{seconds, plural, one {dans # seconde} other {dans # secondes}}",
        ),
    ]
    .map(|(source, translation)| Entry {
        context: None,
        source: source.to_owned(),
        translation: translation.to_owned(),
    });
    let with_context = [
        ("microphone-state", "Muted", "Micro coupé"),
        ("calendar-weekday-short", "Su", "di"),
        ("calendar-month-short", "Oct", "oct."),
        ("calendar-month", "October", "octobre"),
    ]
    .map(|(context, source, translation)| Entry {
        context: Some(context.to_owned()),
        source: source.to_owned(),
        translation: translation.to_owned(),
    });
    Catalogue::from_entries(plain.into_iter().chain(with_context))
});

fn french<T>(f: impl FnOnce() -> T) -> T {
    flaxative_i18n::with_catalogue("fr", &FRENCH, f)
}

fn reaction(names: &[&str], count: u32) -> ReactionModel {
    ReactionModel {
        emoji: EmojiRef::Unicode("🎉".to_owned()),
        count,
        me: false,
        tooltip_names: names.iter().map(|name| (*name).to_owned()).collect(),
        tooltip_loading: false,
    }
}

fn since() -> OffsetDateTime {
    datetime!(2026-11-24 14:30 UTC)
}

#[test]
fn message_content_is_translated() {
    french(|| {
        assert_eq!(
            ReplyPreview::Deleted.text(),
            "Le message original a été supprimé"
        );
        assert_eq!(HoverTool::Delete.label(), "Supprimer");
        assert_eq!(HoverTool::Download.label(), "Télécharger");
        assert_eq!(
            text_preview::expand_label(24, false),
            "Développer (24 lignes)"
        );
        assert_eq!(
            text_preview::expand_rows_label(1, true),
            "Réduire (1 ligne)"
        );
        // The emoji's name and the people's are arguments, as they are.
        assert_eq!(
            reactions::tooltip_text(&reaction(&["ada"], 1)),
            "ada a réagi avec :tada:"
        );
        // Before anyone is known, the emoji's name alone.
        assert_eq!(reactions::tooltip_text(&reaction(&[], 2)), ":tada:");
    });
}

#[test]
fn message_content_plurals() {
    // English as before.
    assert_eq!(
        reactions::tooltip_text(&reaction(&["ada", "grace", "linus"], 4)),
        ":tada: reacted by ada, grace, linus, and 1 other"
    );
    assert_eq!(
        reactions::tooltip_text(&reaction(&["ada"], 6)),
        ":tada: reacted by ada and 5 others"
    );
    assert_eq!(text_preview::expand_label(1, true), "Collapse (1 line)");
    assert_eq!(text_preview::expand_rows_label(3, false), "Expand (3 rows)");
    let text = (1..=102)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text_preview::shown_text(&text, true).ends_with("\n... (2 lines left)"),
        "{}",
        text_preview::shown_text(&text, true)
    );
    let rows: Vec<Vec<String>> = (0..101).map(|n| vec![n.to_string()]).collect();
    assert_eq!(
        text_preview::shown_rows(&rows, true).last(),
        Some(&vec!["... (1 row left)".to_owned()])
    );
    let settings = TimeSettings::of(None);
    let one = dividers::new_messages_text(1, since(), UtcOffset::UTC, settings);
    assert!(one.starts_with("1 new message since "), "{one}");
    let many = dividers::new_messages_text(12, since(), UtcOffset::UTC, settings);
    assert!(many.starts_with("12 new messages since "), "{many}");

    french(|| {
        let others = reactions::tooltip_text(&reaction(&["ada"], 6));
        assert!(
            others.starts_with("ada")
                && others.contains("5 autres")
                && others.ends_with(" ont réagi avec :tada:"),
            "{others}"
        );
        let one_other = reactions::tooltip_text(&reaction(&["ada", "grace", "linus"], 4));
        assert!(one_other.contains("1 autre ont réagi"), "{one_other}");
        assert!(
            text_preview::shown_text(&text, true).ends_with("\n... (2 lignes restantes)"),
            "{}",
            text_preview::shown_text(&text, true)
        );
        let one = dividers::new_messages_text(1, since(), UtcOffset::UTC, settings);
        assert!(one.starts_with("1 nouveau message depuis "), "{one}");
        let many = dividers::new_messages_text(12, since(), UtcOffset::UTC, settings);
        assert!(many.starts_with("12 nouveaux messages depuis "), "{many}");
    });
}

#[test]
fn widgets_are_translated() {
    assert_eq!(live_badge::label(), live_badge::LABEL);
    let deafened = VoiceStateIcons {
        self_mute: true,
        self_deaf: true,
        ..VoiceStateIcons::default()
    };
    french(|| {
        // "Live" with `text-transform: uppercase`.
        assert_eq!(live_badge::label(), "EN DIRECT");
        assert_eq!(tri_state::TriState::Deny.label(), "Refuser");
        assert_eq!(tri_state::TriState::Allow.label(), "Autoriser");
        // The voice state icons' "Muted" is the original's microphone state.
        assert_eq!(deafened.mute_label(false), "Micro coupé");
        assert_eq!(
            deafened.deafen_label(true),
            "Le son est désactivé pour vous"
        );
        // The date field: the placeholder, then the open calendar's weekdays, month and
        // "Time"; the value's month.
        let mut harness = Harness::new();
        let today = date!(2026 - 10 - 01);
        let mut frame = harness.frame(date_time_picker::view(
            "After date",
            None,
            &date_time_picker::Picker::default(),
            None,
            None,
            today,
            None,
        ));
        let texts = harness.texts(&mut frame);
        assert!(
            texts
                .iter()
                .any(|text| text == "Sélectionner une date et une heure"),
            "{texts:?}"
        );
        let open = date_time_picker::Picker {
            open: true,
            month: Some(today),
            time: String::new(),
        };
        let mut frame = harness.frame(date_time_picker::view(
            "After date",
            None,
            &open,
            None,
            None,
            today,
            None,
        ));
        let floating: Vec<String> = harness
            .overlay(&mut frame)
            .unwrap_or_default()
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        for text in ["di", "Heure", "octobre 2026"] {
            assert!(
                floating.iter().any(|shown| shown == text),
                "{text} in {floating:?}"
            );
        }
        assert!(
            date_time_picker::display(datetime!(2026-10-01 0:00)).starts_with("oct. 1, 2026"),
            "{}",
            date_time_picker::display(datetime!(2026-10-01 0:00))
        );
        // The colour field: its description and "Reset".
        let mut frame = harness.frame(color_field::view(0x00ff_0000, |_| ()));
        let texts = harness.texts(&mut frame);
        assert!(
            texts.iter().any(|text| text
                == "Saisissez une couleur (hex, rgb(), hsl() ou nom) ou utilisez le sélecteur."),
            "{texts:?}"
        );
    });
}

#[test]
fn background_gallery_is_translated() {
    assert_eq!(background_gallery::max_size(), "Max size: 10 MB.");
    assert_eq!(
        background_gallery::or_pick_a_gif("Klipy"),
        "or pick a GIF from Klipy"
    );
    assert_eq!(
        background_gallery::get_premium("Plutonium"),
        "Get Plutonium"
    );
    french(|| {
        assert_eq!(background_gallery::max_size(), "Taille maximale : 10 MB.");
        // The provider and the product are names, as they are.
        assert_eq!(
            background_gallery::or_pick_a_gif("Klipy"),
            "ou choisir un GIF sur Klipy"
        );
        assert_eq!(
            background_gallery::get_premium("Plutonium"),
            "Obtenir Plutonium"
        );
    });
}

#[test]
fn background_gallery_plurals() {
    assert_eq!(
        background_gallery::counter(1, 15),
        "1 / 15 custom background"
    );
    assert_eq!(
        background_gallery::counter(3, 15),
        "3 / 15 custom backgrounds"
    );
    french(|| {
        assert_eq!(
            background_gallery::counter(1, 15),
            "1 / 15 arrière-plan personnalisé"
        );
        assert_eq!(
            background_gallery::counter(3, 15),
            "3 / 15 arrière-plans personnalisés"
        );
    });
}

#[test]
fn relative_timestamps_are_plural_messages() {
    use flaxative_ui::widgets::rich_text::format_relative;
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    // English as before, both ways, one and many of every unit.
    for (diff, shown) in [
        (0, "in 0 seconds"),
        (1, "in 1 second"),
        (-1, "1 second ago"),
        (-45, "45 seconds ago"),
        (MINUTE, "in 1 minute"),
        (-5 * MINUTE, "5 minutes ago"),
        (-HOUR, "1 hour ago"),
        (2 * HOUR, "in 2 hours"),
        (DAY, "in 1 day"),
        (-3 * DAY, "3 days ago"),
        (-7 * DAY, "1 week ago"),
        (21 * DAY, "in 3 weeks"),
        (30 * DAY, "in 1 month"),
        (-90 * DAY, "3 months ago"),
        (-365 * DAY, "1 year ago"),
        (730 * DAY, "in 2 years"),
    ] {
        assert_eq!(format_relative(diff), shown, "{diff}");
    }
    french(|| {
        assert_eq!(format_relative(-HOUR), "Il y a 1 heure");
        assert_eq!(format_relative(-5 * MINUTE), "Il y a 5 minutes");
        assert_eq!(format_relative(-3 * DAY), "Il y a 3 jours");
        assert_eq!(format_relative(DAY), "dans 1 jour");
        assert_eq!(format_relative(30), "dans 30 secondes");
    });
}

#[test]
fn unknown_mentions_are_translated() {
    use flaxative_ui::widgets::message_row::{UNKNOWN_CHANNEL, UNKNOWN_ROLE};
    assert_eq!(flaxative_i18n::t(UNKNOWN_CHANNEL), "unknown-channel");
    assert_eq!(flaxative_i18n::t(UNKNOWN_ROLE), "unknown-role");
    french(|| {
        assert_eq!(flaxative_i18n::t(UNKNOWN_CHANNEL), "salon-inconnu");
        assert_eq!(flaxative_i18n::t(UNKNOWN_ROLE), "rôle-inconnu");
    });
}

#[test]
fn file_dialog_filters_are_translated() {
    let filter = background_gallery::FILE_FILTER;
    assert_eq!(filter.translated(), filter);
    let shown = french(|| filter.translated());
    assert_eq!(shown.name, "Arrière-plans");
    assert_eq!(shown.extensions, filter.extensions);
}

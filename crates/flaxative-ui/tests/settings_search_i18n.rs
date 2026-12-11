//! The settings search in another language (i18n plan Task 16, spec §5.6 and D14): the index
//! holds the rows as the pages draw them, in the interface language, so the results show them
//! and opening one finds its row; a row is found by its translated label and keywords and by
//! its English ones; "Found …" and the match counts are plural messages; English is as
//! before. A French test catalogue (translations from the original's `fr` catalogue), and the
//! pseudo-locale for the guard that every row of the index is drawn as it is indexed.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use flaxative_core::settings::developer_mode_change;
use flaxative_core::settings_search::{self, SearchItem, TabMatches};
use flaxative_core::settings_tabs::TABS;
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::screens::settings::{self, Message, nav, search, security};

mod common;
mod headless;

use headless::Harness;

/// French, as the original's `fr` catalogue has these messages.
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    let plain = [
        // A row, its description and two of its keywords (`AccountSecurityIndex.ts`).
        ("Passkeys", "Clés d'accès"),
        (
            "Use passkeys to sign in without a password",
            "Utiliser des clés d'accès pour se connecter sans mot de passe",
        ),
        ("Fingerprint", "Empreinte digitale"),
        ("Biometric", "Biométrie"),
        ("Security", "Sécurité"),
        // A row of Chat, and its heading.
        ("Reactions", "Réactions"),
        (
            "Show emoji reactions on messages",
            "Afficher les réactions emoji sur les messages",
        ),
        // The search's own texts.
        ("Search results", "Résultats de recherche"),
        ("No settings found", "Aucun paramètre trouvé"),
        (
            "Try searching for something like \"theme\", \"notifications\", or \"privacy\"",
            "Essayez de rechercher « thème », « notifications » ou « confidentialité »",
        ),
        (
            "Found {resultCount, plural, one {# result} other {# results}} in {categoryCount, plural, one {# category} other {# categories}}",
            "{resultCount, plural, one {# résultat trouvé} many {# résultats trouvés} other {# résultats trouvés}} dans {categoryCount, plural, one {# catégorie} many {# catégories} other {# catégories}}",
        ),
        (
            "{matchCount, plural, one {# match} other {# matches}}",
            "{matchCount, plural, one {# correspondance} other {# correspondances}}",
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

fn pseudo<T>(f: impl FnOnce() -> T) -> T {
    flaxative_i18n::with_language("x-pseudo", f)
}

/// Logged in, the machine's settings loaded.
fn app() -> App {
    common::app_with_history_in_zone(0, Vec::new())
}

/// The labels `query` finds, by tab.
fn found(results: &[TabMatches]) -> Vec<(SettingsTab, String)> {
    results
        .iter()
        .flat_map(|tab| {
            tab.found
                .iter()
                .map(move |found| (tab.tab, found.item.label.clone()))
        })
        .collect()
}

fn passkeys(items: &[SearchItem]) -> &SearchItem {
    items
        .iter()
        .find(|item| item.tab == SettingsTab::AccountSecurity && item.label == "Clés d'accès")
        .expect("the passkeys row, in French")
}

#[test]
fn search_finds_translated_and_english_labels() {
    let app = app();
    french(|| {
        let items = search::index(&app);
        let row = passkeys(&items);
        // As the page draws it.
        assert_eq!(row.section.as_deref(), Some("Sécurité"));
        assert_eq!(
            row.description.as_deref(),
            Some("Utiliser des clés d'accès pour se connecter sans mot de passe")
        );
        // The original's keywords, translated, then the English label and keywords (D14).
        for keyword in ["Empreinte digitale", "Biométrie", "Passkeys", "Fingerprint"] {
            assert!(
                row.keywords.iter().any(|held| held == keyword),
                "{keyword}: {:?}",
                row.keywords
            );
        }
        let english_label = row
            .keywords
            .iter()
            .position(|held| held == "Passkeys")
            .expect("the English label");
        let translated = row
            .keywords
            .iter()
            .position(|held| held == "Empreinte digitale")
            .expect("a translated keyword");
        assert!(translated < english_label, "the translated keywords first");
        // A keyword the catalogue lacks is held once, in English.
        assert_eq!(
            row.keywords
                .iter()
                .filter(|held| *held == "Hardware key")
                .count(),
            1
        );
        // Found by the translated label, the English one, a translated keyword and an English
        // one; a query in French ranks the French label first.
        for query in [
            "clés d'accès",
            "cles d'acces",
            "passkeys",
            "empreinte",
            "fingerprint",
        ] {
            let results = settings_search::search(items.clone(), query);
            assert!(
                found(&results)
                    .contains(&(SettingsTab::AccountSecurity, "Clés d'accès".to_owned())),
                "{query}: {:?}",
                found(&results)
            );
        }
        let results = settings_search::search(items.clone(), "clés d'accès");
        assert_eq!(results[0].found[0].item.label, "Clés d'accès");
        // A row without a translation keeps its English label, held once.
        let english = items
            .iter()
            .find(|item| item.label == security::TWO_FACTOR_AUTHENTICATION)
            .expect("an untranslated row");
        assert!(
            !english
                .keywords
                .iter()
                .any(|held| held == security::TWO_FACTOR_AUTHENTICATION)
        );
    });
}

#[test]
fn english_rows_hold_no_second_copy() {
    // In English the index is as before: a row's keywords are its choices' and the
    // original's, never its own label again.
    let items = search::index(&app());
    let row = items
        .iter()
        .find(|item| item.label == security::PASSKEYS)
        .expect("the passkeys row");
    assert_eq!(
        row.keywords,
        settings::search_keywords::for_label(security::PASSKEYS)
            .iter()
            .map(|keyword| (*keyword).to_owned())
            .collect::<Vec<_>>()
    );
}

#[test]
fn settings_search_plurals() {
    assert_eq!(search::found_line(1, 1), "Found 1 result in 1 category");
    assert_eq!(search::found_line(0, 0), "Found 0 results in 0 categories");
    assert_eq!(
        search::found_line(12, 3),
        "Found 12 results in 3 categories"
    );
    assert_eq!(search::match_count(1), "1 match");
    assert_eq!(search::match_count(0), "0 matches");
    assert_eq!(search::match_count(4), "4 matches");
    french(|| {
        assert_eq!(
            search::found_line(1, 1),
            "1 résultat trouvé dans 1 catégorie"
        );
        assert_eq!(
            search::found_line(5, 2),
            "5 résultats trouvés dans 2 catégories"
        );
        assert_eq!(search::match_count(1), "1 correspondance");
        assert_eq!(search::match_count(3), "3 correspondances");
    });
}

#[test]
fn settings_search_is_translated() {
    let mut app = app();
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    french(|| {
        let mut state = settings::State::default();
        // Found by the English words of a French row; the page draws it in French.
        let message = Message::Search(search::Message::Query("show emoji reactions".to_owned()));
        settings::apply_local(&mut state, &message);
        settings::update_with(&mut state, message, &app);
        let first = &state.search.results[0];
        assert_eq!(first.tab, SettingsTab::ChatSettings);
        let target = search::Target::of(&first.found[0].item);
        assert_eq!(
            target.label,
            "Afficher les réactions emoji sur les messages"
        );
        assert_eq!(target.section.as_deref(), Some("Réactions"));
        let mut harness = Harness::new();
        let mut frame = harness.frame(settings::view_with(&app, &state));
        let texts = harness.texts(&mut frame);
        for text in [
            "Résultats de recherche",
            "Afficher les réactions emoji sur les messages",
            search::match_count(first.found.len()).as_str(),
        ] {
            assert!(texts.iter().any(|shown| shown == text), "{text}: {texts:?}");
        }
        let total: usize = state.search.results.iter().map(|tab| tab.found.len()).sum();
        let line = search::found_line(total, state.search.results.len());
        assert!(line.contains("trouvé"), "{line}");
        assert!(texts.contains(&line));

        // Opened, its tab draws it and the operation finds it under its French heading.
        let mut opened = app.clone();
        common::user(
            &mut opened,
            UserAction::OpenSettings(Some(SettingsTab::ChatSettings)),
        );
        let mut frame = harness.frame(settings::view(&opened));
        let located = harness
            .run(&mut frame, search::locate(target.clone()))
            .expect("the French row is found on its page");
        assert_eq!(located.tab, SettingsTab::ChatSettings);

        // Nothing found.
        let message = Message::Search(search::Message::Query("zzzz nothing".to_owned()));
        settings::apply_local(&mut state, &message);
        settings::update_with(&mut state, message, &app);
        let mut frame = harness.frame(settings::view_with(&app, &state));
        let texts = harness.texts(&mut frame);
        assert_eq!(
            texts
                .iter()
                .filter(|text| *text == "Aucun paramètre trouvé")
                .count(),
            2,
            "in the navigation and on the page: {texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|text| text.starts_with("Essayez de rechercher"))
        );
    });
}

/// The guard: in the pseudo-locale, where every translated text is marked, each row of the
/// index (but the tabs' own) is drawn on its page as the index holds it: where the English
/// page draws a row's English label, description or heading, the pseudo-locale's page draws
/// the index's, so the results show the page's words and opening one finds its row. And each
/// row holds its English label.
#[test]
fn every_indexed_row_is_drawn_as_indexed_in_the_pseudo_locale() {
    let mut app = app();
    common::user(&mut app, UserAction::Settings(developer_mode_change(true)));
    app.session.premium_features = true;
    let mut harness = Harness::new();
    let mut page = |tab: SettingsTab| -> BTreeSet<String> {
        let mut opened = app.clone();
        common::user(&mut opened, UserAction::OpenSettings(Some(tab)));
        let mut frame = harness.frame(settings::view(&opened));
        harness
            .placed(&mut frame)
            .into_iter()
            .filter(|(_, bounds)| bounds.x >= nav::WIDTH)
            .map(|(text, _)| text)
            .collect()
    };
    let english = search::index(&app);
    let items = pseudo(|| search::index(&app));
    assert_eq!(
        items.len(),
        english.len(),
        "the same rows in every language"
    );
    let mut problems = Vec::new();
    let mut checked = 0;
    for tab in TABS
        .into_iter()
        .filter(|tab| tab.listed(&app) && !settings::streamer::gated(&app, *tab))
    {
        let english_page = page(tab);
        let pseudo_page = pseudo(|| page(tab));
        for (item, source) in items
            .iter()
            .zip(&english)
            .filter(|(item, _)| item.tab == tab)
        {
            assert_eq!(item.tab, source.tab);
            if item.label != source.label && !item.keywords.contains(&source.label) {
                problems.push(format!("{tab:?}: no English label {:?}", source.label));
            }
            if item.section.is_none() {
                continue;
            }
            let pairs = [
                (Some(&item.label), Some(&source.label)),
                (item.description.as_ref(), source.description.as_ref()),
                (item.section.as_ref(), source.section.as_ref()),
            ];
            for (shown, written) in pairs {
                let Some(written) = written.filter(|written| english_page.contains(*written))
                else {
                    continue;
                };
                checked += 1;
                if !shown.is_some_and(|shown| pseudo_page.contains(shown)) {
                    problems.push(format!(
                        "{tab:?}: {written:?} is drawn as none of the index's {shown:?}"
                    ));
                }
            }
        }
    }
    assert!(checked > 300, "{checked} texts checked");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

//! The settings search (#1252): what a query finds among the rows of the settings pages, as
//! the original's matcher scores it (`fork:fluxer_app/src/features/user/components/
//! settings_utils/SettingsSearchIndex.ts:149-273`).
//!
//! The rows come from whoever draws the pages (`flaxative-ui`'s `screens::settings::search`
//! builds them from the panels the pages are drawn from); this module only matches. A
//! query is lowered, its spaces collapsed and split into words (`normalizeSearchQuery`,
//! `getQueryWords`). Every word must match a row somewhere, else the row is out
//! (`calculateMatchScore`): in its label (100 when the label is the word, 50 when it starts
//! with it, 25 when it holds it), in a keyword (80, 40, 20 each) or in its description
//! (10). Rows are grouped by tab, a tab ranking by its best row (`searchSettings`).
//!
//! Two differences from the original: case and Latin diacritics are both ignored (the quick
//! switcher's folding, [`crate::switcher`]), where the original only lowers; and the rows of a
//! tab are ranked too, best first (the original keeps its index order), so that a label
//! match comes before a description match within a tab as well as across tabs.

use crate::event::SettingsTab;
use crate::switcher::strip_marks;

/// One row the search can find: a setting, a section heading or a tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchItem {
    /// The tab the row is on.
    pub tab: SettingsTab,
    /// The heading of the section the row is in, as the page shows it; `None` for the tab
    /// itself.
    pub section: Option<String>,
    /// The row's label, as the page shows it.
    pub label: String,
    /// The text under the label, when there is one.
    pub description: Option<String>,
    /// More words the row is found by: the names of its choices.
    pub keywords: Vec<String>,
}

impl SearchItem {
    /// A row of `section` on `tab`.
    #[must_use]
    pub fn new(tab: SettingsTab, section: Option<&str>, label: &str) -> Self {
        Self {
            tab,
            section: section.map(str::to_owned),
            label: label.to_owned(),
            description: None,
            keywords: Vec::new(),
        }
    }

    /// The same with `description` under its label.
    #[must_use]
    pub fn described(mut self, description: &str) -> Self {
        if !description.is_empty() {
            self.description = Some(description.to_owned());
        }
        self
    }

    /// The same, found by `keywords` too.
    #[must_use]
    pub fn with_keywords<S: AsRef<str>>(mut self, keywords: impl IntoIterator<Item = S>) -> Self {
        self.keywords.extend(
            keywords
                .into_iter()
                .map(|keyword| keyword.as_ref().to_owned()),
        );
        self
    }
}

/// A row a query found, with its score.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub item: SearchItem,
    pub score: u32,
}

/// The rows a query found on one tab (`SettingsSearchResult`), best first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabMatches {
    pub tab: SettingsTab,
    pub found: Vec<Found>,
    /// The best row's score.
    pub score: u32,
}

/// A text as the search compares it: lowered, without its Latin diacritics, its runs of
/// white space one space, trimmed (`normalizeSearchQuery` with the switcher's folding).
#[must_use]
pub fn fold(text: &str) -> String {
    strip_marks(&text.to_lowercase())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `calculateTextMatchScore`: `exact` when `text` is `word`, `prefix` when it starts with
/// it, `contains` when it holds it, else 0.
fn text_score(text: &str, word: &str, exact: u32, prefix: u32, contains: u32) -> u32 {
    if !text.contains(word) {
        0
    } else if text == word {
        exact
    } else if text.starts_with(word) {
        prefix
    } else {
        contains
    }
}

/// `calculateMatchScore`: the row's score for the query's `words` (folded), 0 when a word
/// matches nothing of it.
#[must_use]
pub fn score(item: &SearchItem, words: &[&str]) -> u32 {
    let label = fold(&item.label);
    let description = item.description.as_deref().map(fold).unwrap_or_default();
    let keywords: Vec<String> = item.keywords.iter().map(|keyword| fold(keyword)).collect();
    let mut total = 0;
    for word in words {
        let mut word_score = text_score(&label, word, 100, 50, 25);
        word_score += keywords
            .iter()
            .map(|keyword| text_score(keyword, word, 80, 40, 20))
            .sum::<u32>();
        if description.contains(word) {
            word_score += 10;
        }
        if word_score == 0 {
            return 0;
        }
        total += word_score;
    }
    total
}

/// What `query` finds among `items` (`searchSettings`): the tabs with a row that matches,
/// the best first (in `items`' order among equals), each with its rows, the best first (in
/// `items`' order among equals). Nothing for a query of only white space.
#[must_use]
pub fn search(items: impl IntoIterator<Item = SearchItem>, query: &str) -> Vec<TabMatches> {
    let query = fold(query);
    let words: Vec<&str> = query.split(' ').filter(|word| !word.is_empty()).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut tabs: Vec<TabMatches> = Vec::new();
    for item in items {
        let score = score(&item, &words);
        if score == 0 {
            continue;
        }
        match tabs.iter_mut().find(|tab| tab.tab == item.tab) {
            Some(tab) => {
                tab.score = tab.score.max(score);
                tab.found.push(Found { item, score });
            }
            None => tabs.push(TabMatches {
                tab: item.tab,
                score,
                found: vec![Found { item, score }],
            }),
        }
    }
    // Both sorts are stable: equals keep the index's order.
    for tab in &mut tabs {
        tab.found
            .sort_by_key(|found| std::cmp::Reverse(found.score));
    }
    tabs.sort_by_key(|tab| std::cmp::Reverse(tab.score));
    tabs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<SearchItem> {
        vec![
            SearchItem::new(SettingsTab::ChatSettings, None, "Chat"),
            SearchItem::new(SettingsTab::ChatSettings, Some("Display"), "Reactions")
                .described("Show emoji reactions on messages"),
            SearchItem::new(
                SettingsTab::Accessibility,
                Some("Animation"),
                "Play animated emojis",
            ),
            SearchItem::new(SettingsTab::Language, Some("Time format"), "Time format")
                .with_keywords(["2:30 PM", "14:30"]),
            SearchItem::new(SettingsTab::AccountSecurity, Some("Security"), "Passkeys")
                .described("Use passkeys to sign in without a password"),
            SearchItem::new(SettingsTab::Appearance, Some("Theme"), "Thème café"),
        ]
    }

    fn labels(found: &[TabMatches]) -> Vec<(SettingsTab, Vec<&str>)> {
        found
            .iter()
            .map(|tab| {
                (
                    tab.tab,
                    tab.found
                        .iter()
                        .map(|found| found.item.label.as_str())
                        .collect(),
                )
            })
            .collect()
    }

    #[test]
    fn a_query_finds_a_row_by_its_label_and_by_its_description() {
        let by_label = search(items(), "reactions");
        assert_eq!(
            labels(&by_label),
            [(SettingsTab::ChatSettings, vec!["Reactions"])]
        );
        let by_description = search(items(), "without a password");
        assert_eq!(
            labels(&by_description),
            [(SettingsTab::AccountSecurity, vec!["Passkeys"])]
        );
        let by_keyword = search(items(), "14:30");
        assert_eq!(
            labels(&by_keyword),
            [(SettingsTab::Language, vec!["Time format"])]
        );
    }

    #[test]
    fn case_white_space_and_diacritics_are_ignored() {
        assert_eq!(
            labels(&search(items(), "  REACTIONS ")),
            [(SettingsTab::ChatSettings, vec!["Reactions"])]
        );
        assert_eq!(
            labels(&search(items(), "theme cafe")),
            [(SettingsTab::Appearance, vec!["Thème café"])]
        );
        assert!(search(items(), "   ").is_empty());
        assert!(search(items(), "nothing like this").is_empty());
    }

    #[test]
    fn every_word_must_match_and_label_matches_rank_above_description_matches() {
        // "emoji" is in the Accessibility row's label and only in the Chat row's
        // description: Accessibility first.
        let found = search(items(), "emoji");
        assert_eq!(
            labels(&found),
            [
                (SettingsTab::Accessibility, vec!["Play animated emojis"]),
                (SettingsTab::ChatSettings, vec!["Reactions"]),
            ]
        );
        assert_eq!(found[0].score, 25);
        assert_eq!(found[1].score, 10);
        // Within a tab too: the tab's own row ("Chat", exact) before a row that only
        // mentions it.
        let mut with_chat = items();
        with_chat.insert(
            0,
            SearchItem::new(SettingsTab::ChatSettings, Some("Input"), "Smileys")
                .described("Turn text smileys into emoji when you chat"),
        );
        assert_eq!(
            labels(&search(with_chat, "chat")),
            [(SettingsTab::ChatSettings, vec!["Chat", "Smileys"])]
        );
        assert!(search(items(), "reactions password").is_empty());
    }

    #[test]
    fn scores_follow_the_original() {
        let row = SearchItem::new(SettingsTab::Themes, Some("Base theme"), "Theme")
            .described("Pick a theme")
            .with_keywords(["dark theme"]);
        // Label exact 100, keyword contains 20, description 10.
        assert_eq!(score(&row, &["theme"]), 130);
        // Label prefix 50, keyword contains 20, description contains 10.
        assert_eq!(score(&row, &["the"]), 80);
        // Label contains 25, keyword contains 20, description contains 10.
        assert_eq!(score(&row, &["hem"]), 55);
        assert_eq!(score(&row, &["dark"]), 40);
    }
}

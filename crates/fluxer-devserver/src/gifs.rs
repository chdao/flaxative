//! The GIF endpoints (`api/gif/GifController.ts`), answered from the scenario's fixtures
//! (`[textchat] gifs_featured`, `gifs_search`) instead of the provider.

use serde_json::{Value, json};

use crate::scenario::World;

impl World {
    /// `GET /gifs/featured`.
    pub(crate) fn gifs_featured(&self) -> Value {
        if self.chat.gifs_featured.is_null() {
            json!({"gifs": [], "categories": []})
        } else {
            self.chat.gifs_featured.clone()
        }
    }

    /// `GET /gifs/trending`: the featured GIFs.
    pub(crate) fn gifs_trending(&self) -> Value {
        self.gifs_featured()["gifs"].clone()
    }

    /// `GET /gifs/search?q=`: the fixture's GIFs whose title or slug contains `q`, or all of
    /// them when none does (the fixture set is tiny).
    pub(crate) fn gifs_search(&self, query: &str) -> Value {
        let all = self
            .chat
            .gifs_search
            .as_array()
            .cloned()
            .unwrap_or_default();
        let query = query.to_lowercase();
        let matching: Vec<Value> = all
            .iter()
            .filter(|gif| {
                ["title", "slug"].iter().any(|key| {
                    gif[*key]
                        .as_str()
                        .is_some_and(|text| text.to_lowercase().contains(&query))
                })
            })
            .cloned()
            .collect();
        Value::Array(if matching.is_empty() { all } else { matching })
    }

    /// `GET /gifs/suggest?q=`: titles of the fixture's GIFs that start like `q`.
    pub(crate) fn gifs_suggest(&self, query: &str) -> Value {
        let query = query.to_lowercase();
        let mut suggestions: Vec<String> = self
            .chat
            .gifs_search
            .as_array()
            .into_iter()
            .flatten()
            .chain(
                self.gifs_featured()["gifs"]
                    .as_array()
                    .into_iter()
                    .flatten(),
            )
            .filter_map(|gif| gif["title"].as_str())
            .map(str::to_lowercase)
            .filter(|title| title.starts_with(&query))
            .collect();
        suggestions.sort();
        suggestions.dedup();
        json!(suggestions)
    }
}

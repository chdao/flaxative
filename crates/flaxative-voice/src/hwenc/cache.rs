//! The self-test verdicts kept on disk (#888), so that an encoder is tested once per adapter,
//! driver and client version, not at every share or start.
//!
//! One line per verdict: `key<TAB>pass|fail<TAB>summary`. The key names everything that can
//! change the answer: the format, the client's version, the adapter's PCI ids and driver
//! version, the transform and the resolution class. A new driver or client is a new key: the
//! old lines stay until the file is rewritten without them ([`Cache::retain_client`]). No
//! frame data, no names of people or machines: PCI ids, a driver version, a transform name.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The key format; a change of it makes every older line a stranger.
const FORMAT: &str = "v1";

/// What a verdict line says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cached {
    pub passed: bool,
    /// The self-test's one-line summary with its numbers.
    pub summary: String,
}

/// What a verdict is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key<'a> {
    pub client: &'a str,
    /// `10de:2484`.
    pub adapter: &'a str,
    pub driver: &'a str,
    pub transform: &'a str,
    pub class: u8,
}

impl Key<'_> {
    /// The key as stored: tabs and line breaks of the parts are replaced.
    #[must_use]
    pub fn text(&self) -> String {
        let clean = |part: &str| part.replace(['\t', '\n', '\r', '|'], " ");
        format!(
            "{FORMAT}|{}|{}|{}|{}|L{}",
            clean(self.client),
            clean(self.adapter),
            clean(self.driver),
            clean(self.transform),
            self.class
        )
    }
}

/// The verdicts of one file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cache {
    entries: BTreeMap<String, Cached>,
}

impl Cache {
    /// Reads `text`; malformed lines are skipped.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let entries = text
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\t');
                let key = parts.next()?;
                let passed = match parts.next()? {
                    "pass" => true,
                    "fail" => false,
                    _ => return None,
                };
                let summary = parts.next().unwrap_or_default().to_owned();
                key.starts_with(FORMAT)
                    .then(|| (key.to_owned(), Cached { passed, summary }))
            })
            .collect();
        Self { entries }
    }

    /// The file's text.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        for (key, cached) in &self.entries {
            let summary = cached.summary.replace(['\t', '\n', '\r'], " ");
            out.push_str(key);
            out.push('\t');
            out.push_str(if cached.passed { "pass" } else { "fail" });
            out.push('\t');
            out.push_str(&summary);
            out.push('\n');
        }
        out
    }

    #[must_use]
    pub fn get(&self, key: &Key<'_>) -> Option<&Cached> {
        self.entries.get(&key.text())
    }

    pub fn insert(&mut self, key: &Key<'_>, cached: Cached) {
        self.entries.insert(key.text(), cached);
    }

    /// Drops the lines of other client versions (an update re-tests).
    pub fn retain_client(&mut self, client: &str) {
        let prefix = format!("{FORMAT}|{}|", client.replace(['\t', '\n', '\r', '|'], " "));
        self.entries.retain(|key, _| key.starts_with(&prefix));
    }

    /// Every verdict of this client, for the diagnostic.
    pub fn entries(&self) -> impl Iterator<Item = (&str, &Cached)> {
        self.entries
            .iter()
            .map(|(key, cached)| (key.as_str(), cached))
    }
}

/// The cache file and the client version its keys name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    pub path: PathBuf,
    pub client: String,
}

impl Store {
    /// The cache as on disk; empty when there is none or it cannot be read.
    #[must_use]
    pub fn load(&self) -> Cache {
        std::fs::read_to_string(&self.path)
            .map(|text| Cache::parse(&text))
            .unwrap_or_default()
    }

    /// Adds one verdict and writes the file (other clients' lines dropped), through a
    /// temporary file renamed over it.
    pub fn save(&self, key: &Key<'_>, cached: Cached) {
        let mut cache = self.load();
        cache.retain_client(&self.client);
        cache.insert(key, cached);
        if let Err(error) = write(&self.path, &cache.render()) {
            tracing::info!(%error, "voice: the encoder self-test verdict was not saved");
        }
    }
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key<'a>(client: &'a str, driver: &'a str, class: u8) -> Key<'a> {
        Key {
            client,
            adapter: "10de:2484",
            driver,
            transform: "NVIDIA H.264 Encoder MFT",
            class,
        }
    }

    #[test]
    fn the_key_names_client_adapter_driver_transform_and_class() {
        assert_eq!(
            key("2026.1121.400", "32.0.15.6094", 42).text(),
            "v1|2026.1121.400|10de:2484|32.0.15.6094|NVIDIA H.264 Encoder MFT|L42"
        );
        // A new driver, client or class is another key.
        let base = key("a", "1", 42).text();
        assert_ne!(base, key("a", "2", 42).text());
        assert_ne!(base, key("b", "1", 42).text());
        assert_ne!(base, key("a", "1", 51).text());
        // Separators in names cannot forge another key or line.
        let odd = Key {
            transform: "evil\tpass\nv1|x",
            ..key("a", "1", 42)
        };
        assert!(!odd.text().contains(['\t', '\n']));
    }

    #[test]
    fn the_file_round_trips_and_skips_garbage() {
        let mut cache = Cache::default();
        cache.insert(
            &key("a", "1", 42),
            Cached {
                passed: true,
                summary: "passed: 6012 kbit/s, 41.2 dB".to_owned(),
            },
        );
        cache.insert(
            &key("a", "1", 51),
            Cached {
                passed: false,
                summary: "bitrate:\tlow".to_owned(),
            },
        );
        let text = cache.render();
        let back = Cache::parse(&format!("{text}garbage\nv0|old\tpass\tx\nv1|y\tmaybe\tz\n"));
        assert_eq!(back.get(&key("a", "1", 42)).map(|c| c.passed), Some(true));
        assert_eq!(
            back.get(&key("a", "1", 51)).map(|c| c.summary.as_str()),
            Some("bitrate: low")
        );
        assert_eq!(back.entries().count(), 2);
    }

    #[test]
    fn the_store_keeps_this_client_only() {
        let dir = std::env::temp_dir().join(format!("fluxer-hwenc-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old = Store {
            path: dir.join("encoders.txt"),
            client: "old".to_owned(),
        };
        let cached = Cached {
            passed: true,
            summary: String::new(),
        };
        old.save(&key("old", "1", 42), cached.clone());
        assert!(old.load().get(&key("old", "1", 42)).is_some());
        let new = Store {
            client: "new".to_owned(),
            ..old.clone()
        };
        new.save(&key("new", "1", 42), cached);
        let cache = new.load();
        assert!(
            cache.get(&key("old", "1", 42)).is_none(),
            "an update re-tests"
        );
        assert!(cache.get(&key("new", "1", 42)).is_some());
        let _ = std::fs::remove_dir_all(&dir);
        // A missing file is an empty cache.
        assert_eq!(new.load(), Cache::default());
    }
}

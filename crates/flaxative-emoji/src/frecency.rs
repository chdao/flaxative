//! Usage frecency as the original's `feat/emoji/state/UsageFrecency.ts`: what "Frequently
//! used" shows and what orders search results within a tier. Keys are the original's
//! (`unicode:{name}`, `custom:{guild}:{id}`, or sticker/meme ids); this module does not
//! interpret them.

use std::cmp::Ordering;
use std::collections::BTreeMap;

/// Scores halve every seven days.
pub const HALF_LIFE_MS: i64 = 7 * 86_400_000;
/// At most this many keys are kept; the lowest-ranked go first.
pub const MAX_KEYS: usize = 200;
/// Use counts saturate here.
pub const MAX_COUNT: u32 = 100_000;
/// Keys longer than this (in UTF-16 code units) are refused.
pub const MAX_KEY_LEN: usize = 256;

/// `log2(count + 1) · 0.5^(age / 7 days)`, with a use in the future counted as now.
pub fn score(count: u32, last_used_ms: i64, now_ms: i64) -> f64 {
    let age = now_ms.saturating_sub(last_used_ms).max(0) as f64;
    (f64::from(count) + 1.0).log2() * 0.5f64.powf(age / HALF_LIFE_MS as f64)
}

fn valid_key(key: &str) -> bool {
    let len: usize = key.chars().map(char::len_utf16).sum();
    (1..=MAX_KEY_LEN).contains(&len)
}

/// JavaScript's string `<`: UTF-16 code unit order.
fn compare_keys(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Use counts and last-use times per key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frecency {
    entries: BTreeMap<String, (u32, i64)>,
}

impl Frecency {
    pub fn new() -> Frecency {
        Frecency::default()
    }

    /// Loads stored `(count, last_used_ms)` entries, dropped and clamped as the original's
    /// `sanitizeUsageMap`: invalid keys and zero counts go, counts saturate at
    /// [`MAX_COUNT`], last uses are clamped to `0..=now_ms`, and only the best
    /// [`MAX_KEYS`] stay.
    pub fn load(map: BTreeMap<String, (u32, i64)>, now_ms: i64) -> Frecency {
        let entries = map
            .into_iter()
            .filter(|(key, (count, _))| valid_key(key) && *count >= 1)
            .map(|(key, (count, last))| (key, (count.min(MAX_COUNT), last.clamp(0, now_ms.max(0)))))
            .collect();
        let mut frecency = Frecency { entries };
        frecency.prune(now_ms);
        frecency
    }

    /// The entries to store.
    pub fn dump(&self) -> BTreeMap<String, (u32, i64)> {
        self.entries.clone()
    }

    /// The entries, borrowed.
    pub fn entries(&self) -> &BTreeMap<String, (u32, i64)> {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Counts one use of `key` now. An invalid key is ignored.
    pub fn record(&mut self, key: &str, now_ms: i64) {
        if !valid_key(key) {
            return;
        }
        let entry = self.entries.entry(key.to_owned()).or_insert((0, now_ms));
        *entry = (entry.0.saturating_add(1).min(MAX_COUNT), now_ms);
        if self.entries.len() > MAX_KEYS {
            self.prune(now_ms);
        }
    }

    /// The key's score now; 0 for an unknown key.
    pub fn score(&self, key: &str, now_ms: i64) -> f64 {
        self.entries
            .get(key)
            .map_or(0.0, |&(count, last)| score(count, last, now_ms))
    }

    /// The `n` best keys: score, then latest use, then count (all higher first), then key.
    pub fn top(&self, n: usize, now_ms: i64) -> Vec<&str> {
        self.ranked(now_ms)
            .into_iter()
            .take(n)
            .map(|(key, _)| key)
            .collect()
    }

    /// Merges entries from another device (`mergeWireUsageMaps`): per key the larger count
    /// and the later use, then sanitised as [`Frecency::load`].
    pub fn merge(&mut self, incoming: &BTreeMap<String, (u32, i64)>, now_ms: i64) {
        let mut merged = std::mem::take(&mut self.entries);
        for (key, &(count, last)) in incoming {
            merged
                .entry(key.clone())
                .and_modify(|e| *e = (e.0.max(count), e.1.max(last)))
                .or_insert((count, last));
        }
        *self = Frecency::load(merged, now_ms);
    }

    fn ranked(&self, now_ms: i64) -> Vec<(&str, f64)> {
        let mut ranked: Vec<(&str, (u32, i64), f64)> = self
            .entries
            .iter()
            .map(|(key, &(count, last))| (key.as_str(), (count, last), score(count, last, now_ms)))
            .collect();
        ranked.sort_by(|a, b| {
            b.2.total_cmp(&a.2)
                .then_with(|| b.1.1.cmp(&a.1.1))
                .then_with(|| b.1.0.cmp(&a.1.0))
                .then_with(|| compare_keys(a.0, b.0))
        });
        ranked.into_iter().map(|(key, _, s)| (key, s)).collect()
    }

    fn prune(&mut self, now_ms: i64) {
        if self.entries.len() <= MAX_KEYS {
            return;
        }
        let keep: Vec<String> = self
            .ranked(now_ms)
            .into_iter()
            .take(MAX_KEYS)
            .map(|(key, _)| key.to_owned())
            .collect();
        let mut kept = BTreeMap::new();
        for key in keep {
            if let Some((key, value)) = self.entries.remove_entry(&key) {
                kept.insert(key, value);
            }
        }
        self.entries = kept;
    }
}

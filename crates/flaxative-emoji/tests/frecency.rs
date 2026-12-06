//! Frecency as the original's `feat/emoji/state/UsageFrecency.ts`.

use std::collections::BTreeMap;

use flaxative_emoji::{Frecency, frecency};

const DAY: i64 = 86_400_000;
const NOW: i64 = 1_800_000_000_000;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-12
}

#[test]
fn frecency_matches_formula_and_tie_breaks() {
    // score = log2(count + 1) * 0.5^(age / 7 days)
    assert!(close(frecency::score(1, NOW, NOW), 1.0));
    assert!(close(frecency::score(3, NOW, NOW), 2.0));
    assert!(close(frecency::score(3, NOW - 7 * DAY, NOW), 1.0));
    assert!(close(frecency::score(7, NOW - 14 * DAY, NOW), 0.75));
    // A use in the future counts as now.
    assert!(close(frecency::score(1, NOW + DAY, NOW), 1.0));

    let mut map = BTreeMap::new();
    map.insert("unicode:b".to_owned(), (3, NOW - 7 * DAY)); // 1.0, older
    map.insert("unicode:a".to_owned(), (1, NOW)); // 1.0, newer
    map.insert("unicode:c".to_owned(), (3, NOW)); // 2.0
    map.insert("unicode:e".to_owned(), (1, NOW - DAY)); // < 1
    map.insert("unicode:d".to_owned(), (1, NOW - DAY)); // same as e: key order
    let f = Frecency::load(map, NOW);
    assert!(close(f.score("unicode:c", NOW), 2.0));
    assert_eq!(f.score("unicode:missing", NOW), 0.0);
    assert_eq!(
        f.top(10, NOW),
        [
            "unicode:c",
            "unicode:a",
            "unicode:b",
            "unicode:d",
            "unicode:e"
        ]
    );
    assert_eq!(f.top(2, NOW), ["unicode:c", "unicode:a"]);

    // Same score, last use and count: key order decides.
    let mut map = BTreeMap::new();
    map.insert("x".to_owned(), (1, NOW));
    map.insert("y".to_owned(), (1, NOW));
    let f = Frecency::load(map, NOW);
    assert_eq!(f.top(2, NOW), ["x", "y"]);

    let mut f = Frecency::default();
    f.record("unicode:a", NOW - DAY);
    f.record("unicode:a", NOW);
    assert_eq!(f.dump().get("unicode:a"), Some(&(2, NOW)));
    assert!(close(f.score("unicode:a", NOW), 3f64.log2()));
}

#[test]
fn frecency_keeps_200_keys() {
    let mut f = Frecency::default();
    for i in 0..200 {
        f.record(&format!("unicode:{i:03}"), NOW - 30 * DAY + i);
    }
    assert_eq!(f.len(), 200);
    f.record("unicode:new", NOW);
    assert_eq!(f.len(), 200);
    // The oldest, lowest-scored key is the one dropped.
    assert!(f.dump().contains_key("unicode:new"));
    assert!(!f.dump().contains_key("unicode:000"));

    // Loading more than 200 keys keeps the best 200.
    let map: BTreeMap<String, (u32, i64)> = (0..250)
        .map(|i| (format!("k{i:03}"), (1 + i as u32, NOW)))
        .collect();
    let f = Frecency::load(map, NOW);
    assert_eq!(f.len(), 200);
    assert!(f.dump().contains_key("k249"));
    assert!(!f.dump().contains_key("k049"));
}

#[test]
fn load_sanitises_like_the_original() {
    let mut map = BTreeMap::new();
    map.insert(String::new(), (5, NOW)); // empty key
    map.insert("k".repeat(257), (5, NOW)); // too long
    map.insert("zero".to_owned(), (0, NOW)); // count < 1
    map.insert("huge".to_owned(), (u32::MAX, NOW)); // capped at 100 000
    map.insert("future".to_owned(), (1, NOW + DAY)); // clamped to now
    map.insert("past".to_owned(), (1, -5)); // clamped to 0
    let f = Frecency::load(map, NOW);
    let dump = f.dump();
    assert_eq!(dump.len(), 3);
    assert_eq!(dump["huge"], (100_000, NOW));
    assert_eq!(dump["future"], (1, NOW));
    assert_eq!(dump["past"], (1, 0));

    // Recording an invalid key does nothing; counts saturate at the cap.
    let mut f = Frecency::load(dump, NOW);
    f.record("", NOW);
    assert_eq!(f.len(), 3);
    f.record("huge", NOW);
    assert_eq!(f.dump()["huge"], (100_000, NOW));
}

#[test]
fn merge_takes_the_larger_count_and_latest_use() {
    let mut local = BTreeMap::new();
    local.insert("a".to_owned(), (5, NOW - DAY));
    local.insert("b".to_owned(), (1, NOW));
    let mut incoming = BTreeMap::new();
    incoming.insert("a".to_owned(), (2, NOW));
    incoming.insert("c".to_owned(), (4, NOW - 2 * DAY));
    let mut f = Frecency::load(local, NOW);
    f.merge(&incoming, NOW);
    let dump = f.dump();
    assert_eq!(dump["a"], (5, NOW));
    assert_eq!(dump["b"], (1, NOW));
    assert_eq!(dump["c"], (4, NOW - 2 * DAY));
}

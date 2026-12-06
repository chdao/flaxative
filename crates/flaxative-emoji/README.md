# flaxative-emoji

## What it does

Unicode emoji data and the rules the original client applies to it, as pure data with no I/O
(Text chat spec §4, §7):

- the dataset (names, surrogates, keywords, categories, skin-tone variants, the 128 text
  emoticons), parsed once on first use from an embedded JSON;
- lookups by name (any alias, or a keyword only one emoji has), by `name::skin-tone-N`
  shortcode, and by surrogates (FE0F ignored, skin-toned spellings give the base emoji);
- search ranked like the original's `EmojiSearchIndex` (exact name, name prefix, whole word
  in a name, name contains, keyword prefix, keyword contains; then frecency, then name);
- Twemoji file names and URLs (`EmojiCodepointUtils.ts`: FE0F stripped unless the sequence
  has a ZWJ);
- frecency (`UsageFrecency.ts`: `log2(count+1) · 0.5^(age/7 days)`, 200 keys);
- emoticons at the start of a text, and the jumbo-emoji rule (`JumboDetector.ts`).

## How to use it

```text
use flaxative_emoji::{dataset, search, twemoji_url, Category, Frecency, SkinTone};

let thumbs = dataset().by_name("+1").unwrap();
assert_eq!(thumbs.with_skin(SkinTone::Medium), "👍🏽");
assert_eq!(dataset().by_surrogate("❤").unwrap().names[0], "heart");
let people = dataset().in_category(Category::People);  // picker section, in order
let hits = search(":smile", 10);                         // ranked as the original
let url = twemoji_url("https://static.example", "❤️");  // …/emoji/2764.svg?v=2

let mut usage = Frecency::default();                     // or Frecency::load(map, now_ms)
usage.record("unicode:thumbsup", now_ms);
let frequent = usage.top(42, now_ms);
```

- `Category::ALL`, `key()`, `label()`, `icon_name()` (Phosphor component name).
- `Emoji` fields `names`, `surrogates`, `keywords`, `category`, `skins` (each also has an
  accessor), `diversity()` (the five uniform tones) and `with_skin(SkinTone)`.
- `search(query, limit)` (`limit` 0 = all) and `search_with(query, limit, frecency)`;
  `normalize_query`, `match_tier` and `compare_names` let callers rank custom emoji the
  same way.
- `emoticon_at(text) -> Option<(name, byte_len)>`; whether it stands alone and the setting
  are the caller's rules.
- `is_jumbo(tokens)` with `JumboToken::{Emoji, Text(&str), Other}`; compact mode (never
  jumbo) is the caller's check.
- `Frecency::{load, dump, record, score, top, merge}` over
  `BTreeMap<String, (u32 count, i64 last_used_ms)>`.

## What it depends on

`serde` and `serde_json` only. No I/O; the dataset is compiled in with `include_str!`.

## Data attribution

`data/emojis.json` is copied unchanged from the Fluxer web app
(`fluxer_app/src/media/data/emojis.json` in the fork at `~/src/fluxer-soundboard`, last changed
in commit `70e1ce682ac1da6502ea08253296aa4727330ce8`, 2026-09-21). It is part of Fluxer,
licensed AGPL-3.0-or-later, like the fork's other assets this client bundles. The emoji names
and keywords derive from Unicode CLDR data; the images it points at are Twemoji (CC-BY 4.0),
served by the instance's static CDN and not bundled here. To update it, copy the file again
and fix the counts the tests pin.

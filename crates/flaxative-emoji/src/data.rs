//! The vendored Unicode emoji dataset (`data/emojis.json`, from the fork's
//! `fluxer_app/src/media/data/emojis.json`) and its lookups, as the original's
//! `feat/expressions/utils/UnicodeEmojis.ts` builds them.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Range;
use std::sync::OnceLock;

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};

const EMOJIS_JSON: &str = include_str!("../data/emojis.json");

/// The eight Unicode emoji categories, in the order of the dataset and the picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    People,
    Nature,
    Food,
    Activity,
    Travel,
    Objects,
    Symbols,
    Flags,
}

impl Category {
    /// Every category in the original's order.
    pub const ALL: [Category; 8] = [
        Category::People,
        Category::Nature,
        Category::Food,
        Category::Activity,
        Category::Travel,
        Category::Objects,
        Category::Symbols,
        Category::Flags,
    ];

    /// The dataset's key (`"people"`, `"food"`, …).
    pub const fn key(self) -> &'static str {
        match self {
            Category::People => "people",
            Category::Nature => "nature",
            Category::Food => "food",
            Category::Activity => "activity",
            Category::Travel => "travel",
            Category::Objects => "objects",
            Category::Symbols => "symbols",
            Category::Flags => "flags",
        }
    }

    /// The category of a dataset key.
    pub fn from_key(key: &str) -> Option<Category> {
        Category::ALL.into_iter().find(|c| c.key() == key)
    }

    /// The picker's section label (`getCategoryLabel`).
    pub const fn label(self) -> &'static str {
        match self {
            Category::People => "People",
            Category::Nature => "Nature",
            Category::Food => "Food & drink",
            Category::Activity => "Activities",
            Category::Travel => "Travel & places",
            Category::Objects => "Objects",
            Category::Symbols => "Symbols",
            Category::Flags => "Flags",
        }
    }

    /// The Phosphor icon of the category rail (`categoryIcons`), by its component name.
    pub const fn icon_name(self) -> &'static str {
        match self {
            Category::People => "Smiley",
            Category::Nature => "Leaf",
            Category::Food => "BowlFood",
            Category::Activity => "GameController",
            Category::Travel => "Bicycle",
            Category::Objects => "Magnet",
            Category::Symbols => "Heart",
            Category::Flags => "Flag",
        }
    }
}

/// The picker's six skin tones; `Default` is no modifier.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SkinTone {
    #[default]
    Default,
    Light,
    MediumLight,
    Medium,
    MediumDark,
    Dark,
}

/// `SKIN_TONE_SURROGATES` of `@fluxer/constants/src/EmojiConstants.ts`.
const SKIN_TONE_MODIFIERS: [&str; 5] = [
    "\u{1F3FB}",
    "\u{1F3FC}",
    "\u{1F3FD}",
    "\u{1F3FE}",
    "\u{1F3FF}",
];

impl SkinTone {
    /// Every tone in the picker's order.
    pub const ALL: [SkinTone; 6] = [
        SkinTone::Default,
        SkinTone::Light,
        SkinTone::MediumLight,
        SkinTone::Medium,
        SkinTone::MediumDark,
        SkinTone::Dark,
    ];

    /// 0-based index into an emoji's skin variants; `None` for `Default`.
    pub const fn index(self) -> Option<usize> {
        match self {
            SkinTone::Default => None,
            SkinTone::Light => Some(0),
            SkinTone::MediumLight => Some(1),
            SkinTone::Medium => Some(2),
            SkinTone::MediumDark => Some(3),
            SkinTone::Dark => Some(4),
        }
    }

    /// The Fitzpatrick modifier character (the form the original stores the tone in).
    pub fn modifier(self) -> Option<&'static str> {
        self.index().map(|i| SKIN_TONE_MODIFIERS[i])
    }

    /// The tone of a stored modifier; the empty string is `Default`.
    pub fn from_modifier(modifier: &str) -> Option<SkinTone> {
        if modifier.is_empty() {
            return Some(SkinTone::Default);
        }
        SKIN_TONE_MODIFIERS
            .iter()
            .position(|m| *m == modifier)
            .map(|i| SkinTone::ALL[i + 1])
    }
}

/// One skin-toned variant of an emoji.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SkinVariant {
    pub names: Vec<String>,
    pub surrogates: String,
}

/// A Unicode emoji of the dataset.
///
/// The fields are public; each also has an accessor of the same name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Emoji {
    /// Shortcode names; the first is the unique name.
    pub names: Vec<String>,
    /// The emoji as text, as the dataset spells it (with FE0F where it has one).
    pub surrogates: String,
    pub keywords: Vec<String>,
    pub category: Category,
    /// Skin-toned variants: none, the five uniform tones, or (multi-person emoji) 25
    /// combinations whose first five are the uniform tones.
    pub skins: Vec<SkinVariant>,
}

impl Emoji {
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The unique name (first name).
    pub fn name(&self) -> &str {
        self.names.first().map_or("", String::as_str)
    }

    pub fn surrogates(&self) -> &str {
        &self.surrogates
    }

    pub fn keywords(&self) -> &[String] {
        &self.keywords
    }

    pub fn category(&self) -> Category {
        self.category
    }

    /// The five uniform skin-tone variants, or `None` if the emoji has no skin tones.
    pub fn diversity(&self) -> Option<[&str; 5]> {
        if self.skins.len() < 5 {
            return None;
        }
        Some(std::array::from_fn(|i| self.skins[i].surrogates.as_str()))
    }

    /// The emoji in a skin tone; itself when the tone is `Default` or it has no tones.
    pub fn with_skin(&self, tone: SkinTone) -> Cow<'_, str> {
        match (tone.index(), self.diversity()) {
            (Some(i), Some(variants)) => Cow::Borrowed(variants[i]),
            _ => Cow::Borrowed(&self.surrogates),
        }
    }
}

/// The parsed dataset with its lookup tables.
#[derive(Debug)]
pub struct Dataset {
    emojis: Vec<Emoji>,
    categories: [Range<usize>; 8],
    by_name: HashMap<String, usize>,
    by_surrogate: HashMap<String, usize>,
    shortcuts: Vec<(String, String)>,
}

/// The shared dataset, parsed on first use.
pub fn dataset() -> &'static Dataset {
    static DATASET: OnceLock<Dataset> = OnceLock::new();
    DATASET.get_or_init(Dataset::embedded)
}

/// FE0F (variation selector 16) removed: the key of the original's canonical surrogate map.
fn canonical(surrogates: &str) -> String {
    surrogates.chars().filter(|&c| c != '\u{FE0F}').collect()
}

impl Dataset {
    /// Parses the embedded JSON afresh. [`dataset`] caches this; call it directly only to
    /// measure the parse.
    pub fn embedded() -> Dataset {
        let raw: RawData =
            serde_json::from_str(EMOJIS_JSON).expect("the embedded emojis.json is valid");
        Dataset::build(raw)
    }

    fn build(raw: RawData) -> Dataset {
        let mut emojis = Vec::with_capacity(2048);
        let mut categories: [Range<usize>; 8] = Default::default();
        for (key, entries) in raw.categories.0 {
            let Some(category) = Category::from_key(&key) else {
                continue;
            };
            let start = emojis.len();
            emojis.extend(entries.into_iter().map(|e| Emoji {
                names: e.names,
                surrogates: e.surrogates,
                keywords: e.keywords,
                category,
                skins: e.skins,
            }));
            categories[category as usize] = start..emojis.len();
        }

        let mut by_name = HashMap::with_capacity(emojis.len() * 2);
        let mut by_surrogate = HashMap::with_capacity(emojis.len() * 3);
        for (index, emoji) in emojis.iter().enumerate() {
            for name in &emoji.names {
                by_name.insert(name.clone(), index);
            }
            by_surrogate.insert(canonical(&emoji.surrogates), index);
            for skin in &emoji.skins {
                by_surrogate.insert(canonical(&skin.surrogates), index);
            }
        }

        // A keyword that belongs to exactly one emoji and is not a name is an alias of it.
        let mut keyword_owner: HashMap<&str, (usize, usize)> = HashMap::new();
        for (index, emoji) in emojis.iter().enumerate() {
            for keyword in &emoji.keywords {
                let entry = keyword_owner.entry(keyword.as_str()).or_insert((0, index));
                entry.0 += 1;
                entry.1 = index;
            }
        }
        let aliases: Vec<(String, usize)> = keyword_owner
            .into_iter()
            .filter(|(kw, (count, _))| *count == 1 && !by_name.contains_key(*kw))
            .map(|(kw, (_, owner))| (kw.to_owned(), owner))
            .collect();
        for (kw, owner) in aliases {
            // The original resolves the owner by its first name, which a later emoji may share.
            let target = by_name
                .get(&emojis[owner].names[0])
                .copied()
                .unwrap_or(owner);
            by_name.insert(kw, target);
        }

        Dataset {
            emojis,
            categories,
            by_name,
            by_surrogate,
            shortcuts: raw.shortcuts.0,
        }
    }

    /// Every emoji, category by category in the original's order.
    pub fn all(&self) -> &[Emoji] {
        &self.emojis
    }

    /// The emoji of one category, in order.
    pub fn in_category(&self, category: Category) -> &[Emoji] {
        &self.emojis[self.categories[category as usize].clone()]
    }

    /// The emoji with this shortcode name (any of its names, or a keyword only it has).
    pub fn by_name(&self, name: &str) -> Option<&Emoji> {
        self.by_name.get(name).map(|&i| &self.emojis[i])
    }

    /// A shortcode name with an optional `::skin-tone-N` suffix (N in 1..=5).
    pub fn by_shortcode(&self, shortcode: &str) -> Option<(&Emoji, SkinTone)> {
        match shortcode.split_once("::skin-tone-") {
            None => self.by_name(shortcode).map(|e| (e, SkinTone::Default)),
            Some((name, digit)) => {
                let n: usize = digit.parse().ok().filter(|n| (1..=5).contains(n))?;
                if digit.len() != 1 {
                    return None;
                }
                self.by_name(name).map(|e| (e, SkinTone::ALL[n]))
            }
        }
    }

    /// The emoji spelled by these surrogates (FE0F ignored); skin-toned spellings give
    /// their base emoji.
    pub fn by_surrogate(&self, surrogates: &str) -> Option<&Emoji> {
        self.by_surrogate
            .get(&canonical(surrogates))
            .map(|&i| &self.emojis[i])
    }

    /// The text emoticons (`":)"` → `"slight_smile"`), in the dataset's order.
    pub fn shortcuts(&self) -> &[(String, String)] {
        &self.shortcuts
    }
}

#[derive(Deserialize)]
struct RawData {
    shortcuts: Ordered<String>,
    categories: Ordered<Vec<RawEmoji>>,
}

#[derive(Deserialize)]
struct RawEmoji {
    names: Vec<String>,
    surrogates: String,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    skins: Vec<SkinVariant>,
}

/// A JSON object read in document order (the original iterates it in that order).
struct Ordered<V>(Vec<(String, V)>);

impl<'de, V: Deserialize<'de>> Deserialize<'de> for Ordered<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OrderedVisitor<V>(PhantomData<V>);

        impl<'de, V: Deserialize<'de>> Visitor<'de> for OrderedVisitor<V> {
            type Value = Ordered<V>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::with_capacity(map.size_hint().unwrap_or(0));
                while let Some(entry) = map.next_entry()? {
                    entries.push(entry);
                }
                Ok(Ordered(entries))
            }
        }

        deserializer.deserialize_map(OrderedVisitor(PhantomData))
    }
}

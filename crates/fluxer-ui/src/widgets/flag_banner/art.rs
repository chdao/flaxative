//! Where a flag's art comes from (flag banners, #1528), and the names the picker lists.
//!
//! Every flag is drawn from art compiled into the client, the same on every server and
//! independent of its emoji set (Charles, 2026-11-29: "these flags don't look that good, can we
//! another source for them?"): [`FLAG_SET`], the 251 flags of lipis/flag-icons (MIT; the 249
//! ISO 3166-1 alpha-2 codes, `EU`, `UN`; 4:3, losslessly minified and gzip-compressed, each
//! decompressed by the SVG parser only when that flag is first drawn), and [`SUBDIVISIONS`],
//! the Wikimedia Commons flags of Quebec and Maryland. Provenance and licences:
//! `assets/flags/README.md`. [`art_for`] is the one resolver; it makes no request. A code
//! without art (a server-side addition this build does not know) is never an error: the row
//! falls back to the member's banner.

use std::sync::LazyLock;

use fluxer_proto::models::FlagCode;

include!(concat!(env!("OUT_DIR"), "/flag_set.rs"));

/// The bundled subdivision flags: (code, SVG). Provenance: `assets/flags/README.md`.
pub const SUBDIVISIONS: &[(&str, &[u8])] = &[
    ("CA-QC", include_bytes!("../../../assets/flags/CA-QC.svg")),
    ("US-MD", include_bytes!("../../../assets/flags/US-MD.svg")),
];

/// Where the crop of `code`'s art is centred, as fractions of the flag's width and height: its
/// middle, except for a flag whose emblems a middle crop of a wide banner would cut (Quebec:
/// its fleurs-de-lis sit at a quarter and three quarters of its height, so the crop keeps the
/// top pair whole).
#[must_use]
pub fn focus(code: &FlagCode) -> (f32, f32) {
    match code.as_str() {
        "CA-QC" => (0.5, 0.25),
        _ => (0.5, 0.5),
    }
}

/// The art of `code`: its SVG (gzip-compressed for [`FLAG_SET`]'s; the parser takes either),
/// or `None` for a code without bundled art.
#[must_use]
pub fn art_for(code: &FlagCode) -> Option<&'static [u8]> {
    if let Some((_, svg)) = SUBDIVISIONS
        .iter()
        .find(|(subdivision, _)| *subdivision == code.as_str())
    {
        return Some(svg);
    }
    FLAG_SET
        .binary_search_by(|(listed, _)| (*listed).cmp(code.as_str()))
        .ok()
        .map(|index| FLAG_SET[index].1)
}

/// One entry of the country and region list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Country {
    pub code: FlagCode,
    /// The English name shown.
    pub name: &'static str,
    /// Other names the search matches ("United Kingdom" for `GB`, "Québec" for `CA-QC`).
    pub aliases: Vec<&'static str>,
}

/// Every flag the picker offers: the 249 ISO 3166-1 alpha-2 codes, `EU`, `UN`, and the bundled
/// subdivisions, in alphabetical order of their names (`assets/flags/names.tsv`; sources in its
/// README). Quebec and Maryland sort among the countries by name.
pub static COUNTRIES: LazyLock<Vec<Country>> = LazyLock::new(|| {
    let mut countries: Vec<Country> = include_str!("../../../assets/flags/names.tsv")
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .filter_map(|line| {
            let mut columns = line.split('\t');
            let code = FlagCode::new(columns.next()?)?;
            let name = columns.next()?;
            let aliases = columns
                .next()
                .unwrap_or_default()
                .split(';')
                .filter(|alias| !alias.is_empty())
                .collect();
            Some(Country {
                code,
                name,
                aliases,
            })
        })
        .collect();
    countries.sort_by_cached_key(|country| fold(country.name));
    countries
});

/// The name of `code` in the list, if it is there.
#[must_use]
pub fn name_of(code: &FlagCode) -> Option<&'static str> {
    COUNTRIES
        .iter()
        .find(|country| country.code == *code)
        .map(|country| country.name)
}

/// `text` lower-cased with the accents of Latin letters taken off ("Québec" → "quebec"), for
/// the search.
#[must_use]
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            other => other,
        })
        .collect()
}

/// The entries matching `query` (by name, other name or code, accents and case ignored), in
/// list order, those whose code or a name starts with it first. An empty query matches all.
#[must_use]
pub fn search(query: &str) -> Vec<&'static Country> {
    let query = fold(query.trim());
    if query.is_empty() {
        return COUNTRIES.iter().collect();
    }
    let names = |country: &'static Country| {
        std::iter::once(country.name)
            .chain(country.aliases.iter().copied())
            .map(fold)
            .collect::<Vec<_>>()
    };
    let mut starts = Vec::new();
    let mut contains = Vec::new();
    for country in COUNTRIES.iter() {
        let code = fold(country.code.as_str());
        let names = names(country);
        if code == query || code.starts_with(&query) || names.iter().any(|n| n.starts_with(&query))
        {
            starts.push(country);
        } else if names.iter().any(|n| n.contains(&query)) {
            contains.push(country);
        }
    }
    starts.extend(contains);
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(text: &str) -> FlagCode {
        FlagCode::new(text).expect("code")
    }

    #[test]
    fn the_list_has_every_country_and_the_extras() {
        assert_eq!(COUNTRIES.len(), 249 + 2 + SUBDIVISIONS.len());
        for extra in ["EU", "UN", "CA-QC", "US-MD", "CA", "JP", "GB"] {
            assert!(name_of(&code(extra)).is_some(), "{extra}");
        }
        // Alphabetical by name.
        let names: Vec<String> = COUNTRIES.iter().map(|c| fold(c.name)).collect();
        assert!(names.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn search_finds_by_name_alias_and_code() {
        let codes =
            |query: &str| -> Vec<&str> { search(query).iter().map(|c| c.code.as_str()).collect() };
        for (query, expected) in [
            ("quebec", "CA-QC"),
            ("Québec", "CA-QC"),
            ("QUEBEC", "CA-QC"),
            ("maryland", "US-MD"),
            ("ca-qc", "CA-QC"),
            ("us-md", "US-MD"),
            ("japan", "JP"),
            ("jp", "JP"),
            ("united kingdom", "GB"),
            ("Türkiye", "TR"),
            ("european", "EU"),
        ] {
            assert_eq!(codes(query).first().copied(), Some(expected), "{query}");
        }
        assert!(codes("land").contains(&"US-MD"), "by a part of the name");
        assert_eq!(search("").len(), COUNTRIES.len());
        assert!(search("zzzz").is_empty());
    }

    /// Every listed code has bundled art, and nothing else is bundled: the set is exactly the
    /// list (251 codes and the two subdivisions), and no flag is drawn from the emoji set.
    #[test]
    fn every_listed_code_has_bundled_art() {
        assert_eq!(FLAG_SET.len(), 251);
        assert!(
            FLAG_SET.windows(2).all(|pair| pair[0].0 < pair[1].0),
            "sorted"
        );
        for country in COUNTRIES.iter() {
            assert!(
                art_for(&country.code).is_some(),
                "{}",
                country.code.as_str()
            );
        }
        for (listed, _) in FLAG_SET.iter().chain(SUBDIVISIONS) {
            assert!(
                name_of(&code(listed)).is_some(),
                "{listed} is bundled but not listed"
            );
        }
        // Gzip, so the binary stays small; Quebec and Maryland plain.
        assert!(
            FLAG_SET
                .iter()
                .all(|(_, svg)| svg.starts_with(&[0x1f, 0x8b]))
        );
        // A code without art: none (the row falls back to the banner).
        assert_eq!(art_for(&code("CA-XX")), None);
        assert_eq!(art_for(&code("XX")), None);
    }
}

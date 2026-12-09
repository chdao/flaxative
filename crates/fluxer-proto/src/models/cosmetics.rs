//! Member cosmetics (sub-project 21): the banner behind a member-list row ("nameplate") and the
//! font of the member's name, with the instance catalogue, the community banner lists, the
//! choice, the moderator reset, the blocklist and `GUILD_NAMEPLATES_UPDATE`.
//!
//! Sources on the fork branch `feature/member-cosmetics`:
//! `packages/schema/src/domains/cosmetics/CosmeticsSchemas.ts`,
//! `fluxer_api/src/api/cosmetics/{CosmeticsMappers,CosmeticsService,CosmeticsController}.ts`.
//!
//! Everything the server sends is read leniently: a value the client cannot trust (an asset
//! hash that is not a hash, a font format other than TrueType or CFF OpenType, a family name
//! that is empty, too long or not printable) makes the part that holds it `None`
//! (or drops that list entry), never the member, the list or the event. Asset hashes are
//! checked here because they are pasted into media URLs: only `^(a_)?[0-9a-f]{8,32}$` passes.
//! The server only advertises the feature through `features.member_cosmetics`
//! ([`WellKnown::member_cosmetics`](super::WellKnown::member_cosmetics)) and READY's
//! `gateway_features`; the client sends none of these requests otherwise.
//!
//! Personal name banners (personal name banners spec §5, fork branch
//! `feat-personal-nameplates`): [`NameplateRef::personal`], [`NameplateFlags`],
//! [`PersonalNameplate`], [`PersonalNameplates`], [`MyGuildCosmetics`], [`PersonalUpload`] and
//! the personal fields of [`SetCosmetics`], [`ResetCosmetics`] and [`EverywhereAccepted`]. The
//! server advertises them separately (`features.personal_nameplates`, READY's
//! `personal_nameplates`). No `Debug` of these types prints a banner id, a hash or a URL.
//!
//! Flag banners (flag banners spec, issue #1528; fork contract of 2026-11-29): [`FlagCode`],
//! [`MemberCosmetics::flag`], [`NameplateFlags::HIDE_FLAGS`] and the `flag` parts of
//! [`SetCosmetics`] and [`ResetCosmetics`]. A flag banner is not a picture: the server sends a
//! code, and the client draws the flag from art it has. Advertised as `features.flag_banners`
//! and READY's `flag_banners`. No `Debug` prints the code (a member's `Debug` would otherwise
//! name their country).
//!
//! Preset name banners (preset banners spec, 2026-12-08): [`PresetCode`],
//! [`MemberCosmetics::preset`], the `preset` part of [`SetCosmetics`] and
//! [`MyGuildCosmetics::preset`] / [`MyGuildCosmetics::preset_displayed`]. A preset is one of the
//! fork's built-in banners (`PRESET_BANNER_CODES`), drawn by the client from a recipe it ships:
//! the server sends only the code. Advertised as `features.preset_banners` and READY's
//! `preset_banners`. A member wears at most one of a flag and a preset (the server's rule); the
//! moderator reset has no preset part (`nameplate: true` and `{}` take it off). No `Debug`
//! prints the code.

use std::fmt;

use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize, Serializer};

use super::{UserPartial, is_false};
use crate::Snowflake;
use crate::lenient::{lenient_default, lenient_option, lenient_vec};

/// The longest family name the client accepts, in characters (spec §5.3).
pub const FONT_FAMILY_MAX: usize = 64;
/// The longest font display name kept, in characters (`FONT_DISPLAY_NAME_MAX` of the fork's
/// `CosmeticsSchemas.ts`).
pub const FONT_DISPLAY_NAME_MAX: usize = 64;
/// The longest font licence kept, in characters (`FONT_LICENCE_MAX`).
pub const FONT_LICENCE_MAX: usize = 64;
/// The longest font attribution kept, in characters (`FONT_ATTRIBUTION_MAX`).
pub const FONT_ATTRIBUTION_MAX: usize = 256;
/// The longest licence URL kept, in bytes (`FONT_LICENCE_URL_MAX`); a longer one is dropped.
pub const FONT_LICENCE_URL_MAX: usize = 2048;

/// An asset hash of a banner or a font file: 8 to 32 lowercase hex digits, prefixed with `a_`
/// when the banner is animated. Anything else is refused when read, so a hash is always safe
/// to put in a media path.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct AssetHash(String);

impl AssetHash {
    /// The prefix of an animated banner's hash.
    pub const ANIMATED_PREFIX: &'static str = "a_";

    /// `Some` when `text` matches `^(a_)?[0-9a-f]{8,32}$`.
    #[must_use]
    pub fn new(text: &str) -> Option<AssetHash> {
        let digits = text.strip_prefix(Self::ANIMATED_PREFIX).unwrap_or(text);
        let valid = (8..=32).contains(&digits.len())
            && digits
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        valid.then(|| AssetHash(text.to_owned()))
    }

    /// The hash as the server sent it, `a_` included.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the hash carries the `a_` prefix (an animated banner).
    #[must_use]
    pub fn is_animated(&self) -> bool {
        self.0.starts_with(Self::ANIMATED_PREFIX)
    }

    /// The hash without `a_`: the still image's file name
    /// (`{media}/nameplates/{id}/{still}.webp`).
    #[must_use]
    pub fn still(&self) -> &str {
        self.0
            .strip_prefix(Self::ANIMATED_PREFIX)
            .unwrap_or(&self.0)
    }
}

impl fmt::Display for AssetHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for AssetHash {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        AssetHash::new(&text).ok_or_else(|| de::Error::custom("not an asset hash"))
    }
}

/// The format of a font file: TrueType outlines (`ttf`) or CFF outlines (`otf`). Any other
/// value (`woff2`, …) is refused when read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontFormat {
    Ttf,
    Otf,
}

impl FontFormat {
    /// The file extension, which is also the wire value.
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            FontFormat::Ttf => "ttf",
            FontFormat::Otf => "otf",
        }
    }
}

/// A font family name, as read from the font file by the server: 1 to [`FONT_FAMILY_MAX`]
/// characters, printable as the server's `isPrintableFamily` (`FontValidator.ts`): no
/// whitespace at either end and no control (Cc), format (Cf), private-use (Co), noncharacter
/// or line/paragraph separator (Zl, Zp) character. Anything else is refused when read.
///
/// The server also refuses code points unassigned (Cn) in its JavaScript engine's Unicode
/// version; the client cannot match a moving table without a Unicode property crate, so it
/// refuses only the 66 permanent noncharacters of Cn.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct FontFamily(String);

impl FontFamily {
    /// `Some` when `text` is a usable family name.
    #[must_use]
    pub fn new(text: &str) -> Option<FontFamily> {
        let count = text.chars().count();
        let trimmed = text.trim_matches(char::is_whitespace) == text;
        let valid =
            (1..=FONT_FAMILY_MAX).contains(&count) && trimmed && !text.chars().any(unprintable);
        valid.then(|| FontFamily(text.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The format characters (Cf) of Unicode 16, as inclusive ranges.
const FORMAT_CHARS: &[(char, char)] = &[
    ('\u{ad}', '\u{ad}'),
    ('\u{600}', '\u{605}'),
    ('\u{61c}', '\u{61c}'),
    ('\u{6dd}', '\u{6dd}'),
    ('\u{70f}', '\u{70f}'),
    ('\u{890}', '\u{891}'),
    ('\u{8e2}', '\u{8e2}'),
    ('\u{180e}', '\u{180e}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{202a}', '\u{202e}'),
    ('\u{2060}', '\u{2064}'),
    ('\u{2066}', '\u{206f}'),
    ('\u{feff}', '\u{feff}'),
    ('\u{fff9}', '\u{fffb}'),
    ('\u{110bd}', '\u{110bd}'),
    ('\u{110cd}', '\u{110cd}'),
    ('\u{13430}', '\u{1343f}'),
    ('\u{1bca0}', '\u{1bca3}'),
    ('\u{1d173}', '\u{1d17a}'),
    ('\u{e0001}', '\u{e0001}'),
    ('\u{e0020}', '\u{e007f}'),
];

/// A character the server's `UNPRINTABLE` (`/[\p{Cc}\p{Cf}\p{Cs}\p{Co}\p{Cn}\p{Zl}\p{Zp}]/u`)
/// matches, except the Cn code points that are merely unassigned so far: control, format,
/// private use, the 66 noncharacters, and U+2028/U+2029. Surrogates (Cs) cannot be a `char`.
fn unprintable(c: char) -> bool {
    let code = u32::from(c);
    let format = FORMAT_CHARS
        .iter()
        .any(|&(first, last)| (first..=last).contains(&c));
    let private_use = matches!(code, 0xE000..=0xF8FF | 0xF_0000..=0xF_FFFD | 0x10_0000..=0x10_FFFD);
    let noncharacter = matches!(code, 0xFDD0..=0xFDEF) || code & 0xFFFE == 0xFFFE;
    c.is_control() || format || private_use || noncharacter || matches!(c, '\u{2028}' | '\u{2029}')
}

/// `text` as the client keeps a string a server sent with a banner or a font (hostile-server
/// review of member cosmetics, finding 4): without the characters [`unprintable`] matches
/// (control and format characters, the bidi overrides U+202A-202E, isolates U+2066-2069 and
/// marks U+200E/U+200F among them), then cut to at most `max` characters. Such a string is only
/// shown, on one line, joined with others (" · "): a reordering character would make it lie
/// about the text around it.
#[must_use]
pub fn server_text(text: &str, max: usize) -> String {
    text.chars()
        .filter(|&c| !unprintable(c))
        .take(max)
        .collect()
}

/// Reads a string field through [`server_text`] with at most `MAX` characters.
fn capped_text<'de, D: Deserializer<'de>, const MAX: usize>(
    deserializer: D,
) -> Result<String, D::Error> {
    // Borrowed when the input allows; a long string is read once and cut.
    let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
    Ok(server_text(&text, MAX))
}

/// Reads `licence_url`: kept only when it is an `http` or `https` URL of at most
/// [`FONT_LICENCE_URL_MAX`] bytes with nothing [`unprintable`] in it; otherwise empty (no link).
fn licence_url<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
    let usable = text.len() <= FONT_LICENCE_URL_MAX
        && !text.chars().any(|c| unprintable(c) || c.is_whitespace())
        && url::Url::parse(&text)
            .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some());
    Ok(if usable {
        text.into_owned()
    } else {
        String::new()
    })
}

impl fmt::Display for FontFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for FontFamily {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        FontFamily::new(&text).ok_or_else(|| de::Error::custom("not a usable font family name"))
    }
}

/// The banner a member wears (`MemberCosmeticsResponse.nameplate`). It never names the
/// community the banner comes from.
///
/// Its `Debug` names neither the id nor the hash (lesson b of the game icons build): a member's
/// `Debug` would otherwise pair the member with a banner, a personal one included.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameplateRef {
    pub id: Snowflake,
    pub asset: AssetHash,
    /// The member's own banner (personal name banners spec §5.5): `true` only when the server
    /// sent `"personal": true`; absent or anything else is `false`. Written back only when
    /// true, so a community banner's ref is written exactly as before.
    #[serde(
        default,
        deserialize_with = "lenient_default",
        skip_serializing_if = "is_false"
    )]
    pub personal: bool,
}

impl fmt::Debug for NameplateRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NameplateRef")
            .field("personal", &self.personal)
            .field("animated", &self.asset.is_animated())
            .finish_non_exhaustive()
    }
}

/// The font of a member's name (`MemberCosmeticsResponse.name_font`); the file is
/// `{media}/cosmetic-fonts/{id}/{asset}.{format}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameFontRef {
    pub id: Snowflake,
    pub asset: AssetHash,
    pub format: FontFormat,
    pub family: FontFamily,
}

/// The longest flag code: `XX-YYY` (ISO 3166-2 subdivision codes have at most three
/// characters after the country's).
const FLAG_CODE_MAX: usize = 6;

/// The flag a member wears (flag banners, #1528): an ISO 3166-1 alpha-2 code (`CA`, `EU`,
/// `UN`), or an ISO 3166-2 subdivision code from the server's fixed list (`CA-QC`, `US-MD`).
/// Upper case, `^[A-Z]{2}$` or `^[A-Z]{2}-[A-Z0-9]{1,3}$`: anything else is refused when read
/// (and so dropped by the lenient readers). Whether the code is one the server allows is the
/// server's check; the client draws a code it has no art for as nothing (the row falls back to
/// its banner).
///
/// Its `Debug` is `FlagCode(..)`: it never names the code (a member's `Debug` would pair the
/// member with a country), as [`NameplateRef`] never names its banner.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FlagCode {
    bytes: [u8; FLAG_CODE_MAX],
    len: u8,
}

impl FlagCode {
    /// `Some` when `text` has the shape of a flag code (see [`FlagCode`]).
    #[must_use]
    pub fn new(text: &str) -> Option<FlagCode> {
        let raw = text.as_bytes();
        let country = raw.len() >= 2 && raw[..2].iter().all(u8::is_ascii_uppercase);
        let valid = country
            && match raw.len() {
                2 => true,
                4..=FLAG_CODE_MAX => {
                    raw[2] == b'-'
                        && raw[3..]
                            .iter()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                }
                _ => false,
            };
        if !valid {
            return None;
        }
        let mut bytes = [0u8; FLAG_CODE_MAX];
        bytes[..raw.len()].copy_from_slice(raw);
        Some(FlagCode {
            bytes,
            // At most `FLAG_CODE_MAX`.
            len: u8::try_from(raw.len()).ok()?,
        })
    }

    /// The code, as the server sent it (`CA`, `CA-QC`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        // Only ASCII is ever stored (`new`).
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }

    /// The country part: the first two letters (`CA` of `CA-QC`).
    #[must_use]
    pub fn country(&self) -> &str {
        &self.as_str()[..2]
    }

    /// Whether it names a subdivision (`CA-QC`) rather than a country.
    #[must_use]
    pub fn is_subdivision(&self) -> bool {
        self.len > 2
    }
}

impl fmt::Debug for FlagCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FlagCode(..)")
    }
}

impl Serialize for FlagCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for FlagCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        FlagCode::new(&text).ok_or_else(|| de::Error::custom("not a flag code"))
    }
}

/// The longest preset code, in bytes (`^[a-z][a-z0-9_]{1,15}$`).
const PRESET_CODE_MAX: usize = 16;

/// A built-in name banner a member wears (preset banners spec §4.1): 2 to 16 characters,
/// `^[a-z][a-z0-9_]{1,15}$` (lower case keeps it apart from a [`FlagCode`]). Anything else is
/// refused when read (and so dropped by the lenient readers). Whether the code is one of the
/// server's list is the server's check: a well-formed code the client has no recipe for
/// (`zz_future`) is carried, and draws the fallback banner. It is only ever looked up in a
/// fixed table, never turned into a path, a URL, a size or a shader parameter.
///
/// Sixteen bytes inline, zero-padded (a code is never empty and never holds a zero byte), so it
/// is `Copy` and a cheap cache key. Its `Debug` is `PresetCode(..)`: it never names the code
/// (a member's `Debug` would pair the member with a choice), as [`FlagCode`] never does.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PresetCode {
    bytes: [u8; PRESET_CODE_MAX],
}

impl PresetCode {
    /// `Some` when `text` has the shape of a preset code (see [`PresetCode`]).
    #[must_use]
    pub fn new(text: &str) -> Option<PresetCode> {
        let raw = text.as_bytes();
        let valid = (2..=PRESET_CODE_MAX).contains(&raw.len())
            && raw[0].is_ascii_lowercase()
            && raw[1..]
                .iter()
                .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !valid {
            return None;
        }
        let mut bytes = [0u8; PRESET_CODE_MAX];
        bytes[..raw.len()].copy_from_slice(raw);
        Some(PresetCode { bytes })
    }

    /// The code, as the server sent it (`ocean`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        let len = self
            .bytes
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(PRESET_CODE_MAX);
        // Only ASCII is ever stored (`new`).
        std::str::from_utf8(&self.bytes[..len]).unwrap_or_default()
    }
}

impl fmt::Debug for PresetCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PresetCode(..)")
    }
}

impl Serialize for PresetCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for PresetCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        PresetCode::new(&text).ok_or_else(|| de::Error::custom("not a preset code"))
    }
}

/// `GuildMember.cosmetics`: what a member wears in that community. The server leaves the key
/// out when both are `null` and writes both otherwise; each part that does not parse is
/// `None`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberCosmetics {
    #[serde(default, deserialize_with = "lenient_option")]
    pub nameplate: Option<NameplateRef>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub name_font: Option<NameFontRef>,
    /// The flag the member wears (flag banners, #1528), shown by the community and allowed:
    /// absent, `null` or anything that is not a [`FlagCode`] reads as `None`. Written only when
    /// set, so a member without one is written exactly as before. A client whose live READY
    /// did not list `flag_banners` draws none even when a payload carries one.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub flag: Option<FlagCode>,
    /// The built-in banner the member wears (preset banners spec §4.2), when listed and allowed:
    /// absent, `null` or anything that is not a [`PresetCode`] reads as `None`; a well-formed
    /// code the client has no recipe for is kept. Written only when set, so a member without
    /// one is written exactly as before. A client whose live READY did not list
    /// `preset_banners` draws none even when a payload carries one.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub preset: Option<PresetCode>,
}

impl MemberCosmetics {
    /// Neither a banner, a font, a flag nor a preset.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nameplate.is_none()
            && self.name_font.is_none()
            && self.flag.is_none()
            && self.preset.is_none()
    }
}

/// A banner (`NameplateResponse`): an instance banner (`guild_id` `None`) or a community's.
/// `user` and `worn_by` come only in a community's own list (and admin lists).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Nameplate {
    pub id: Snowflake,
    /// `None` for an instance banner. Always written, as `null` for an instance banner.
    #[serde(default)]
    pub guild_id: Option<Snowflake>,
    /// At most [`NAMEPLATE_NAME_MAX`] characters, nothing unprintable ([`server_text`]).
    #[serde(deserialize_with = "capped_text::<_, NAMEPLATE_NAME_MAX>")]
    pub name: String,
    pub asset: AssetHash,
    #[serde(default, deserialize_with = "lenient_default")]
    pub animated: bool,
    /// Who uploaded it.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub user: Option<UserPartial>,
    /// How many memberships wear it.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub worn_by: Option<u32>,
}

/// The reference a member would wear for a listed banner (the picker's, Member cosmetics
/// plan Task 22): the URL builders take a [`NameplateRef`].
impl From<&Nameplate> for NameplateRef {
    fn from(plate: &Nameplate) -> Self {
        Self {
            id: plate.id,
            asset: plate.asset.clone(),
            personal: false,
        }
    }
}

/// An instance name font (`CosmeticFontResponse`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CosmeticFont {
    pub id: Snowflake,
    /// The name shown in the picker: at most [`FONT_DISPLAY_NAME_MAX`] characters, nothing
    /// unprintable ([`server_text`]).
    #[serde(deserialize_with = "capped_text::<_, FONT_DISPLAY_NAME_MAX>")]
    pub display_name: String,
    /// The family name the client registers the font under.
    pub family: FontFamily,
    pub asset: AssetHash,
    pub format: FontFormat,
    /// An SPDX identifier such as `OFL-1.1`: at most [`FONT_LICENCE_MAX`] characters, nothing
    /// unprintable ([`server_text`]).
    #[serde(deserialize_with = "capped_text::<_, FONT_LICENCE_MAX>")]
    pub licence: String,
    /// An `http(s)` URL, or empty when the server sent anything else ([`licence_url`]).
    #[serde(deserialize_with = "licence_url")]
    pub licence_url: String,
    /// At most [`FONT_ATTRIBUTION_MAX`] characters, nothing unprintable ([`server_text`]).
    #[serde(deserialize_with = "capped_text::<_, FONT_ATTRIBUTION_MAX>")]
    pub attribution: String,
}

/// `GET /cosmetics/catalogue` (`CosmeticsCatalogueResponse`): the instance banners and fonts
/// anyone may wear, and the default community banner limits. A banner or font that does not
/// parse is dropped.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CosmeticsCatalogue {
    #[serde(default, deserialize_with = "lenient_vec")]
    pub nameplates: Vec<Nameplate>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub fonts: Vec<CosmeticFont>,
    /// Unreadable or missing limits read as the server's defaults.
    #[serde(default, deserialize_with = "lenient_default")]
    pub limits: CatalogueLimits,
    /// The personal presets the requester may wear (as [`MyGuildCosmetics::personal_presets`]):
    /// what Settings → Profile's "Name style" offers, where no community's choices are loaded.
    /// Empty when absent (a server without personal presets); an entry that is not a code is
    /// dropped.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub personal_presets: Vec<PresetCode>,
}

/// `CosmeticsCatalogueResponse.limits`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogueLimits {
    /// How many banners a community may own (`max_guild_nameplates`).
    pub max_guild_nameplates: u32,
    /// The largest banner upload in bytes, before conversion (`nameplate_upload_max_size`).
    pub upload_max_bytes: u64,
}

impl CatalogueLimits {
    /// The server's default `max_guild_nameplates`.
    pub const DEFAULT_MAX_GUILD_NAMEPLATES: u32 = 20;
    /// The server's default `nameplate_upload_max_size`: 4 MiB.
    pub const DEFAULT_UPLOAD_MAX_BYTES: u64 = 4 * 1024 * 1024;
}

impl Default for CatalogueLimits {
    fn default() -> Self {
        CatalogueLimits {
            max_guild_nameplates: Self::DEFAULT_MAX_GUILD_NAMEPLATES,
            upload_max_bytes: Self::DEFAULT_UPLOAD_MAX_BYTES,
        }
    }
}

/// One field of a partial update whose absent key and `null` mean different things: `Keep`
/// leaves the key out (unchanged), `Clear` writes `null` (removed), `Set` writes the value.
/// Use it with `#[serde(default, skip_serializing_if = "Patch::is_keep")]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Patch<T> {
    #[default]
    Keep,
    Clear,
    Set(T),
}

impl<T> Patch<T> {
    #[must_use]
    pub fn is_keep(&self) -> bool {
        matches!(self, Patch::Keep)
    }
}

impl<T: Serialize> Serialize for Patch<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Patch::Keep | Patch::Clear => serializer.serialize_none(),
            Patch::Set(value) => value.serialize(serializer),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Patch<T> {
    /// A present key: `null` is `Clear`, a value is `Set`. An absent key is `Keep` through
    /// `#[serde(default)]`.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Option::<T>::deserialize(deserializer)? {
            None => Patch::Clear,
            Some(value) => Patch::Set(value),
        })
    }
}

/// Body of `PUT /guilds/{g}/members/@me/cosmetics` and `PUT /users/@me/cosmetics/everywhere`
/// (`MemberCosmeticsUpdateRequest`). The first answers the updated `GuildMember`, the second
/// [`EverywhereAccepted`].
///
/// `personal_nameplate_id` is sent only to a server whose READY on this connection listed
/// `personal_nameplates` (`flaxative_core` strips it otherwise). Its `Debug` says whether each
/// part is kept, cleared or set, never which banner or font.
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetCosmetics {
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    pub nameplate_id: Patch<Snowflake>,
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    pub name_font_id: Patch<Snowflake>,
    /// One of the user's own banners, shown where the community displays them
    /// (`nameplate_id` is then the fallback shown where it does not).
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    pub personal_nameplate_id: Patch<Snowflake>,
    /// The flag to wear (flag banners, #1528): set, cleared (`null`) or kept (absent). Sent
    /// only to a server whose READY on this connection listed `flag_banners` (`flaxative_core`
    /// strips it otherwise).
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    pub flag: Patch<FlagCode>,
    /// The built-in banner to wear (preset banners spec §4.2): set, cleared (`null`) or kept
    /// (absent). Sent only to a server whose READY on this connection listed `preset_banners`
    /// (`flaxative_core` strips it otherwise). The server keeps at most one of a flag and a
    /// preset, and refuses a request that sets both.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    pub preset: Patch<PresetCode>,
}

impl SetCosmetics {
    /// The same choice without its personal part: what a server without personal banners
    /// is sent.
    #[must_use]
    pub fn without_personal(self) -> Self {
        Self {
            personal_nameplate_id: Patch::Keep,
            ..self
        }
    }

    /// The same choice without its flag: what a server without flag banners is sent.
    #[must_use]
    pub fn without_flag(self) -> Self {
        Self {
            flag: Patch::Keep,
            ..self
        }
    }

    /// The same choice without its preset: what a server without preset banners is sent.
    #[must_use]
    pub fn without_preset(self) -> Self {
        Self {
            preset: Patch::Keep,
            ..self
        }
    }

    /// Nothing is changed: every part is kept.
    #[must_use]
    pub fn changes_nothing(&self) -> bool {
        self.nameplate_id.is_keep()
            && self.name_font_id.is_keep()
            && self.personal_nameplate_id.is_keep()
            && self.flag.is_keep()
            && self.preset.is_keep()
    }
}

impl fmt::Debug for SetCosmetics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn part<T>(patch: Patch<T>) -> fmt::Arguments<'static> {
            match patch {
                Patch::Keep => format_args!("keep"),
                Patch::Clear => format_args!("clear"),
                Patch::Set(_) => format_args!("set"),
            }
        }
        f.debug_struct("SetCosmetics")
            .field("nameplate_id", &part(self.nameplate_id))
            .field("name_font_id", &part(self.name_font_id))
            .field("personal_nameplate_id", &part(self.personal_nameplate_id))
            .field("flag", &part(self.flag))
            .field("preset", &part(self.preset))
            .finish()
    }
}

/// The `202` answer of `PUT /users/@me/cosmetics/everywhere` (`CosmeticsEverywhereResponse`):
/// how many communities the choice goes to, how many were skipped because they block the
/// banner, and how many do not display personal banners (they show the fallback instead).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EverywhereAccepted {
    pub guild_count: u32,
    #[serde(default)]
    pub skipped_count: u32,
    /// Absent (a server without personal banners) or unreadable: 0. Always written, as the
    /// fork's schema requires it (client plan Task 10).
    #[serde(default, deserialize_with = "lenient_default")]
    pub hidden_count: u32,
}

/// Body of `DELETE /guilds/{g}/members/{u}/cosmetics` (`MemberCosmeticsResetRequest`): what a
/// moderator takes off the member. Each part travels only when true (the schema's
/// `const: true`).
///
/// The server reads an empty body as "remove everything" (`CosmeticsController.ts`; the flag
/// too on a server with flag banners), so a reset
/// that removes nothing ([`ResetCosmetics::removes_nothing`]) is refused when written instead
/// of going out as `{}`, and `{}` reads back as both parts. There is no `Default`, so no
/// caller gets the empty reset by accident.
///
/// `nameplate` clears both banner slots on a server with personal banners (so an old client's
/// "Reset banner and font" takes off what it saw); `personal_nameplate` clears only the
/// personal one, and is sent only to a server whose READY on this connection listed
/// `personal_nameplates`. `flag` takes off the member's flag (flag banners, #1528), sent only
/// to a server whose READY on this connection listed `flag_banners`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetCosmetics {
    pub nameplate: bool,
    pub name_font: bool,
    pub personal_nameplate: bool,
    pub flag: bool,
}

impl ResetCosmetics {
    /// True when no part is ticked: such a reset cannot be sent.
    #[must_use]
    pub fn removes_nothing(self) -> bool {
        !self.nameplate && !self.name_font && !self.personal_nameplate && !self.flag
    }
}

/// The wire form of [`ResetCosmetics`]: each key present only when true.
#[derive(Serialize, Deserialize)]
struct ResetCosmeticsWire {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nameplate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name_font: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    personal_nameplate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    flag: Option<bool>,
}

impl Serialize for ResetCosmetics {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.removes_nothing() {
            return Err(serde::ser::Error::custom(
                "a cosmetics reset must remove the banner, the font, the personal banner or the flag",
            ));
        }
        ResetCosmeticsWire {
            nameplate: self.nameplate.then_some(true),
            name_font: self.name_font.then_some(true),
            personal_nameplate: self.personal_nameplate.then_some(true),
            flag: self.flag.then_some(true),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ResetCosmetics {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = ResetCosmeticsWire::deserialize(deserializer)?;
        if wire.nameplate.is_none()
            && wire.name_font.is_none()
            && wire.personal_nameplate.is_none()
            && wire.flag.is_none()
        {
            // The fork reads an empty body as "remove everything": the flag too (flag
            // banners), the personal banner through `nameplate`.
            return Ok(ResetCosmetics {
                nameplate: true,
                name_font: true,
                personal_nameplate: false,
                flag: true,
            });
        }
        Ok(ResetCosmetics {
            nameplate: wire.nameplate == Some(true),
            name_font: wire.name_font == Some(true),
            personal_nameplate: wire.personal_nameplate == Some(true),
            flag: wire.flag == Some(true),
        })
    }
}

/// `GET|PUT /guilds/{g}/nameplate-blocklist` (`NameplateBlocklistRequest` /
/// `NameplateBlocklistResponse`): the banners a community refuses; a `PUT` replaces the list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameplateBlocklist {
    #[serde(default, deserialize_with = "lenient_vec")]
    pub nameplate_ids: Vec<Snowflake>,
}

impl NameplateBlocklist {
    /// The most ids a community may block (`MAX_NAMEPLATE_BLOCKLIST`).
    pub const MAX_IDS: usize = 200;
}

/// Body of `POST /guilds/{g}/nameplates` (`NameplateCreateRequest`): a name of 2–32
/// characters and the image as a `data:` URI. Answered with the new [`Nameplate`]. Its
/// `Debug` gives the image's length, not the image.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct NameplateCreate {
    pub name: String,
    pub image: String,
}

impl fmt::Debug for NameplateCreate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NameplateCreate")
            .field("name", &self.name)
            .field("image_len", &self.image.len())
            .finish()
    }
}

/// Body of `PATCH /guilds/{g}/nameplates/{id}` (`NameplateUpdateRequest`). Answered with the
/// renamed [`Nameplate`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NameplateRename {
    pub name: String,
}

/// The shortest banner name, in characters (`NAMEPLATE_NAME`).
pub const NAMEPLATE_NAME_MIN: usize = 2;
/// The longest banner name, in characters (`NAMEPLATE_NAME`).
pub const NAMEPLATE_NAME_MAX: usize = 32;

/// `d` of `GUILD_NAMEPLATES_UPDATE`: a community's full banner list, sent to that community
/// only. A banner that does not parse is dropped.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuildNameplatesUpdate {
    pub guild_id: Snowflake,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub nameplates: Vec<Nameplate>,
}

/// A community's `nameplate_flags` (personal name banners spec §5.4), kept as the server sent
/// it: **every** bit, the ones this client does not know included (lesson c of the game icons
/// build). Bit 0 is [`HIDE_PERSONAL`](Self::HIDE_PERSONAL); bit 1 is
/// [`HIDE_EXTERNAL`](Self::HIDE_EXTERNAL) ("banners from other communities", #1494, built with
/// #1541); bit 2 is [`HIDE_FLAGS`](Self::HIDE_FLAGS) (flag banners, #1528); bit 3 is
/// [`HIDE_OTHER_TAGS`](Self::HIDE_OTHER_TAGS); bit 4 is
/// [`NO_WEAR_ELSEWHERE`](Self::NO_WEAR_ELSEWHERE) (#1541). The client keeps every bit it reads; its PATCH carries
/// bit 0 only (`NameplateFlags::default().with_hide_personal(..)`, so 0 or 1), since the
/// fork refuses any other bit there and keeps the stored ones itself.
///
/// Read leniently: anything but an integer from 0 to `u32::MAX` (a string, a negative or
/// fractional number, `null`) reads as 0. Written as the raw integer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct NameplateFlags(u32);

impl NameplateFlags {
    /// `HIDE_PERSONAL_NAMEPLATES`: members' own banners are not displayed in the community.
    pub const HIDE_PERSONAL: u32 = 1;
    /// `HIDE_FLAG_BANNERS`: members' flags are not displayed in the community (bit 2).
    pub const HIDE_FLAGS: u32 = 4;
    /// `HIDE_OTHER_GUILD_TAGS` (community tags, #1530): inside the community, only its own tag
    /// is shown after members' names (bit 3).
    pub const HIDE_OTHER_TAGS: u32 = 8;
    /// `HIDE_EXTERNAL_NAMEPLATES` (#1541): banners of other communities worn here are not
    /// displayed (bit 1). The server leaves them out of member objects.
    pub const HIDE_EXTERNAL: u32 = 2;
    /// `NO_WEAR_ELSEWHERE` (#1541): this community's own banners are not worn in other
    /// communities (bit 4). Setting it takes them off where they are worn elsewhere.
    pub const NO_WEAR_ELSEWHERE: u32 = 16;

    /// The flags with exactly these bits.
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// Every bit, as the server sent it.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Bit 0: the community does not display members' own banners.
    #[must_use]
    pub const fn hide_personal(self) -> bool {
        self.0 & Self::HIDE_PERSONAL != 0
    }

    /// The same flags with bit 0 set (`hide`) or cleared; every other bit unchanged.
    #[must_use]
    pub const fn with_hide_personal(self, hide: bool) -> Self {
        if hide {
            Self(self.0 | Self::HIDE_PERSONAL)
        } else {
            Self(self.0 & !Self::HIDE_PERSONAL)
        }
    }

    /// Bit 2: the community does not display members' flags.
    #[must_use]
    pub const fn hide_flags(self) -> bool {
        self.0 & Self::HIDE_FLAGS != 0
    }

    /// The same flags with bit 2 set (`hide`) or cleared; every other bit unchanged.
    #[must_use]
    pub const fn with_hide_flags(self, hide: bool) -> Self {
        if hide {
            Self(self.0 | Self::HIDE_FLAGS)
        } else {
            Self(self.0 & !Self::HIDE_FLAGS)
        }
    }

    /// Bit 3: the community shows no other community's tag (#1530).
    #[must_use]
    pub const fn hide_other_tags(self) -> bool {
        self.0 & Self::HIDE_OTHER_TAGS != 0
    }

    /// The same flags with bit 3 set (`hide`) or cleared; every other bit unchanged.
    #[must_use]
    pub const fn with_hide_other_tags(self, hide: bool) -> Self {
        if hide {
            Self(self.0 | Self::HIDE_OTHER_TAGS)
        } else {
            Self(self.0 & !Self::HIDE_OTHER_TAGS)
        }
    }

    /// Bit 1: the community does not display banners of other communities (#1541).
    #[must_use]
    pub const fn hide_external(self) -> bool {
        self.0 & Self::HIDE_EXTERNAL != 0
    }

    /// The same flags with bit 1 set (`hide`) or cleared; every other bit unchanged.
    #[must_use]
    pub const fn with_hide_external(self, hide: bool) -> Self {
        if hide {
            Self(self.0 | Self::HIDE_EXTERNAL)
        } else {
            Self(self.0 & !Self::HIDE_EXTERNAL)
        }
    }

    /// Bit 4: members may not wear this community's banners in other communities (#1541).
    #[must_use]
    pub const fn no_wear_elsewhere(self) -> bool {
        self.0 & Self::NO_WEAR_ELSEWHERE != 0
    }

    /// The same flags with bit 4 set (`keep`) or cleared; every other bit unchanged.
    #[must_use]
    pub const fn with_no_wear_elsewhere(self, keep: bool) -> Self {
        if keep {
            Self(self.0 | Self::NO_WEAR_ELSEWHERE)
        } else {
            Self(self.0 & !Self::NO_WEAR_ELSEWHERE)
        }
    }

    /// No bit set.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0 == 0
    }
}

impl Serialize for NameplateFlags {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(self.0)
    }
}

impl<'de> Deserialize<'de> for NameplateFlags {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Lenient;
        impl<'de> de::Visitor<'de> for Lenient {
            type Value = NameplateFlags;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an integer bitfield")
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<NameplateFlags, E> {
                Ok(NameplateFlags(u32::try_from(v).unwrap_or(0)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<NameplateFlags, E> {
                Ok(NameplateFlags(u32::try_from(v).unwrap_or(0)))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<NameplateFlags, E> {
                Ok(NameplateFlags(0))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<NameplateFlags, E> {
                Ok(NameplateFlags(0))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<NameplateFlags, E> {
                Ok(NameplateFlags(0))
            }
            fn visit_unit<E: de::Error>(self) -> Result<NameplateFlags, E> {
                Ok(NameplateFlags(0))
            }
            fn visit_none<E: de::Error>(self) -> Result<NameplateFlags, E> {
                Ok(NameplateFlags(0))
            }
            fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<NameplateFlags, D::Error> {
                NameplateFlags::deserialize(d)
            }
            fn visit_seq<A: de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<NameplateFlags, A::Error> {
                while seq.next_element::<de::IgnoredAny>()?.is_some() {}
                Ok(NameplateFlags(0))
            }
            fn visit_map<A: de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<NameplateFlags, A::Error> {
                while map
                    .next_entry::<de::IgnoredAny, de::IgnoredAny>()?
                    .is_some()
                {}
                Ok(NameplateFlags(0))
            }
        }
        deserializer.deserialize_any(Lenient)
    }
}

/// The most personal banner slots any limit gives (`PERSONAL_NAMEPLATES_CEILING` of the fork's
/// `CosmeticsConstants.ts`): slots are `0..10`.
pub const PERSONAL_NAMEPLATES_CEILING: u8 = 10;

/// One of the user's own banners (`PersonalNameplateResponse`, `GET /users/@me/nameplates`).
/// Its id stays the same for its slot through every replace, delete and upload; the routes
/// that change it name the [`slot`](Self::slot), never the id.
///
/// Its `Debug` is `PersonalNameplate(slot 0, animated)`: no id, hash or URL (lesson b).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalNameplate {
    pub id: Snowflake,
    /// `a_` first when animated; the still is `{media}/nameplates/{id}/{still}.webp`.
    pub asset: AssetHash,
    #[serde(default, deserialize_with = "lenient_default")]
    pub animated: bool,
    /// 0 to 9 on today's server; a slot that is not a `u8` costs the entry.
    pub slot: u8,
    /// In how many of the user's communities they wear it, shown or not (up to 30 s old).
    #[serde(default, deserialize_with = "lenient_default")]
    pub worn_in_count: u32,
}

impl PersonalNameplate {
    /// The reference the URL builders take, marked personal.
    #[must_use]
    pub fn nameplate_ref(&self) -> NameplateRef {
        NameplateRef {
            id: self.id,
            asset: self.asset.clone(),
            personal: true,
        }
    }
}

impl fmt::Debug for PersonalNameplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = if self.animated { "animated" } else { "still" };
        write!(f, "PersonalNameplate(slot {}, {kind})", self.slot)
    }
}

/// `limits` of `GET /users/@me/nameplates`. Absent or unreadable: the server's defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalLimits {
    /// How many personal banners the user may have; 0 when they may not upload or show one
    /// (they can still list and delete what they have).
    #[serde(
        default = "PersonalLimits::default_max",
        deserialize_with = "lenient_max_personal"
    )]
    pub max_personal_nameplates: u8,
    /// The largest upload in bytes, before conversion (`nameplate_upload_max_size`).
    #[serde(
        default = "PersonalLimits::default_upload_max",
        deserialize_with = "lenient_upload_max"
    )]
    pub upload_max_bytes: u64,
}

impl PersonalLimits {
    /// The server's default `max_personal_nameplates`.
    pub const DEFAULT_MAX_PERSONAL_NAMEPLATES: u8 = 1;

    fn default_max() -> u8 {
        Self::DEFAULT_MAX_PERSONAL_NAMEPLATES
    }

    fn default_upload_max() -> u64 {
        CatalogueLimits::DEFAULT_UPLOAD_MAX_BYTES
    }
}

impl Default for PersonalLimits {
    fn default() -> Self {
        Self {
            max_personal_nameplates: Self::DEFAULT_MAX_PERSONAL_NAMEPLATES,
            upload_max_bytes: CatalogueLimits::DEFAULT_UPLOAD_MAX_BYTES,
        }
    }
}

fn lenient_max_personal<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    lenient_option(deserializer).map(|value| value.unwrap_or(PersonalLimits::default_max()))
}

fn lenient_upload_max<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    lenient_option(deserializer).map(|value| value.unwrap_or(PersonalLimits::default_upload_max()))
}

/// `GET /users/@me/nameplates` (`PersonalNameplateListResponse`): the user's banners in slot
/// order (empty slots and banners being deleted are left out) and their limits. An entry that
/// does not parse is dropped.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalNameplates {
    #[serde(default, deserialize_with = "lenient_vec")]
    pub nameplates: Vec<PersonalNameplate>,
    #[serde(default, deserialize_with = "lenient_default")]
    pub limits: PersonalLimits,
}

/// `GET /guilds/{g}/members/@me/cosmetics` (`MyGuildCosmeticsResponse`): the user's own choices
/// in a community, which the member object cannot show (it holds only what is displayed).
/// Each id that does not parse reads as `None`; an unreadable `personal_displayed` as `false`.
///
/// Its `Debug` says which choices are set, never which banner or font.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MyGuildCosmetics {
    /// The community or instance banner: shown where personal banners are not (the fallback).
    #[serde(default, deserialize_with = "lenient_option")]
    pub nameplate_id: Option<Snowflake>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub personal_nameplate_id: Option<Snowflake>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub name_font_id: Option<Snowflake>,
    /// The community displays personal banners and, when one is chosen, it passes the display
    /// checks (not blocked here, within the user's limit, available).
    #[serde(default, deserialize_with = "lenient_default")]
    pub personal_displayed: bool,
    /// The flag the user chose here (flag banners, #1528), shown or not; `None` for none, on a
    /// server without flag banners, or when it does not parse.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub flag: Option<FlagCode>,
    /// Whether a flag is displayed here: the community shows flag banners (bit 2 of
    /// `nameplate_flags` clear) and they are on for the user. `None` from a server without
    /// flag banners (the key is absent) or when unreadable.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub flag_displayed: Option<bool>,
    /// The built-in banner the user chose here (preset banners spec §4.2), shown or not; `None`
    /// for none, on a server without preset banners, or when it does not parse.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub preset: Option<PresetCode>,
    /// Whether a preset is displayed here: member cosmetics and preset banners are both on for
    /// the user. `None` from a server without preset banners (the key is absent) or when
    /// unreadable.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub preset_displayed: Option<bool>,
    /// The personal presets the user may wear (personal presets spec 2026-12-09): built-in
    /// banners the server accepts only from the users it assigns them to. Only ever the
    /// requester's own; empty when absent, and an entry that is not a code is dropped.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub personal_presets: Vec<PresetCode>,
}

impl fmt::Debug for MyGuildCosmetics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MyGuildCosmetics")
            .field("nameplate", &self.nameplate_id.is_some())
            .field("personal_nameplate", &self.personal_nameplate_id.is_some())
            .field("name_font", &self.name_font_id.is_some())
            .field("personal_displayed", &self.personal_displayed)
            .field("flag", &self.flag.is_some())
            .field("flag_displayed", &self.flag_displayed)
            .field("preset", &self.preset.is_some())
            .field("preset_displayed", &self.preset_displayed)
            .field("personal_presets", &self.personal_presets.len())
            .finish()
    }
}

/// Body of `POST /users/@me/nameplates` and `PUT /users/@me/nameplates/{slot}`
/// (`PersonalNameplateUploadRequest`): the picture as a `data:` URI. Answered with the
/// [`PersonalNameplate`]. Its `Debug` is `PersonalUpload(<n> bytes)`, never the picture.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalUpload {
    pub image: String,
}

impl fmt::Debug for PersonalUpload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PersonalUpload({} bytes)", self.image.len())
    }
}

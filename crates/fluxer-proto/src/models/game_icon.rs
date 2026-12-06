//! Game icons on activities (game icons spec §5): the `icon` the server attaches to another
//! user's activity, and the answer of the own lookup `POST /game-icons/steam/lookup`
//! (spec §6.7).
//!
//! The server writes `icon: {source: "steam", hash: "<16 lowercase hex>"}`: the hash is the
//! first 64 bits of the SHA-256 of the stored WebP, and the icon's media path is
//! `game-icons/steam/<hash>.webp`. Everything is read leniently: an `icon` that is not an
//! object, names another source, or whose hash is not exactly 16 lowercase hex characters
//! reads as no icon, so a hash is always safe to put in a media path.
//!
//! The capability is `features.game_icons` in discovery
//! ([`WellKnown::game_icons`](super::WellKnown::game_icons)) and `game_icons` in READY's
//! `gateway_features` ([`ReadyPayload::game_icons`](crate::gateway::ReadyPayload::game_icons)).
//!
//! Since 2026-11-28 (issue #1523, the game icons spec's addendum "Larger picture from Steam's
//! cover") the `icon` may also carry `cover`: the hash of a 128×128 WebP cut from the game's
//! Steam cover, at `game-icons/steam/<cover>.webp`. It is read as leniently: a `cover` that
//! is not exactly 16 lowercase hex characters is dropped and the icon stays.
//!
//! An icon hash maps to a store item with some effort, so `Debug` never prints it:
//! [`GameIcon`] prints `GameIcon(Steam)` (or `GameIcon(Steam, cover)`) and [`IconHash`]
//! `IconHash(..)`.

use std::fmt;

use serde::de::Deserializer;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

/// Where an icon comes from: the owner segment of its media path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconSource {
    /// A Steam store icon (`"steam"`).
    Steam,
}

impl IconSource {
    /// The wire `source`, also the media path's owner segment.
    #[must_use]
    pub const fn wire(self) -> &'static str {
        match self {
            Self::Steam => "steam",
        }
    }

    /// The source of a wire `source`; `None` for any source this client does not know.
    #[must_use]
    pub fn from_wire(source: &str) -> Option<Self> {
        match source {
            "steam" => Some(Self::Steam),
            _ => None,
        }
    }
}

/// An icon's hash: 8 bytes, written as exactly 16 lowercase hex characters. Uppercase is
/// refused, because the server writes lowercase and the media path requires it. `Display`
/// prints the 16 characters; `Debug` prints `IconHash(..)`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct IconHash([u8; 8]);

impl IconHash {
    /// `Some` when `text` is exactly 16 lowercase hex characters.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.as_bytes();
        if digits.len() != 16 {
            return None;
        }
        let mut bytes = [0u8; 8];
        let (pairs, _) = digits.as_chunks::<2>();
        for (byte, [high, low]) in bytes.iter_mut().zip(pairs) {
            *byte = (nibble(*high)? << 4) | nibble(*low)?;
        }
        Some(Self(bytes))
    }

    /// The 8 bytes.
    #[must_use]
    pub const fn bytes(self) -> [u8; 8] {
        self.0
    }
}

fn nibble(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

impl fmt::Display for IconHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for IconHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IconHash(..)")
    }
}

/// A stored game icon: `{source, hash}` and, when the server also stored a larger picture
/// cut from the game's Steam cover, `cover`. `Debug` prints `GameIcon(Steam)` or
/// `GameIcon(Steam, cover)` and never a hash.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct GameIcon {
    /// Where the icon comes from.
    pub source: IconSource,
    /// The stored image's hash (the 32 px icon).
    pub hash: IconHash,
    /// The stored 128 px cover picture's hash (#1523); `None` when the server has none (an
    /// older server, or a game without a cover).
    pub cover: Option<IconHash>,
}

impl fmt::Debug for GameIcon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.cover.is_some() {
            write!(f, "GameIcon({:?}, cover)", self.source)
        } else {
            write!(f, "GameIcon({:?})", self.source)
        }
    }
}

impl GameIcon {
    /// The icon `hash` of `source`, without a cover.
    #[must_use]
    pub const fn new(source: IconSource, hash: IconHash) -> Self {
        Self {
            source,
            hash,
            cover: None,
        }
    }

    /// The same icon with the cover picture `cover`.
    #[must_use]
    pub const fn with_cover(self, cover: IconHash) -> Self {
        Self {
            cover: Some(cover),
            ..self
        }
    }

    /// Reads an `icon` leniently (spec §5.2): `None` when it is not an object, its `source`
    /// is not one this client knows, or its `hash` is not exactly 16 lowercase hex
    /// characters. `cover` (#1523) is read the same way, and anything else there (not a
    /// string, not exactly 16 lowercase hex characters) is no cover: the icon stays. Unknown
    /// members are ignored. Never fails, never panics.
    #[must_use]
    pub fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let source = IconSource::from_wire(object.get("source")?.as_str()?)?;
        let hash = IconHash::parse(object.get("hash")?.as_str()?)?;
        let cover = object
            .get("cover")
            .and_then(Value::as_str)
            .and_then(IconHash::parse);
        Some(Self {
            source,
            hash,
            cover,
        })
    }
}

impl Serialize for GameIcon {
    /// `{source, hash}` and `cover` when there is one, as the server writes it (fixtures and
    /// the devserver use it; the client never sends an icon).
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let fields = if self.cover.is_some() { 3 } else { 2 };
        let mut icon = serializer.serialize_struct("GameIcon", fields)?;
        icon.serialize_field("source", self.source.wire())?;
        icon.serialize_field("hash", &self.hash.to_string())?;
        if let Some(cover) = self.cover {
            icon.serialize_field("cover", &cover.to_string())?;
        }
        icon.end()
    }
}

/// The answer of `POST /game-icons/steam/lookup` (spec §6.7): `{"icon": {source, hash}}`
/// or `{"icon": null}`. Read leniently: anything that is not an object holding a readable
/// `icon` is `icon: None`, never an error. `Debug` prints `OwnGameIcon(icon)` or
/// `OwnGameIcon(none)`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct OwnGameIcon {
    /// The stored icon of the asked app; `None` when the server has none (yet).
    pub icon: Option<GameIcon>,
}

impl fmt::Debug for OwnGameIcon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let icon = if self.icon.is_some() { "icon" } else { "none" };
        write!(f, "OwnGameIcon({icon})")
    }
}

impl OwnGameIcon {
    /// [`OwnGameIcon`] of any JSON. Never fails, never panics.
    #[must_use]
    pub fn from_json(value: &Value) -> Self {
        Self {
            icon: value.get("icon").and_then(GameIcon::from_json),
        }
    }
}

impl<'de> Deserialize<'de> for OwnGameIcon {
    /// [`OwnGameIcon::from_json`]: fails only when the input is not JSON at all.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::from_json(&Value::deserialize(deserializer)?))
    }
}

impl Serialize for OwnGameIcon {
    /// `{"icon": {source, hash} | null}`, the server's shape (for the devserver).
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut answer = serializer.serialize_struct("OwnGameIcon", 1)?;
        answer.serialize_field("icon", &self.icon)?;
        answer.end()
    }
}

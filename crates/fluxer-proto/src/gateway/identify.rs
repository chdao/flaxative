//! Payloads of the handshake: `HELLO` from the server, `IDENTIFY` / `RESUME` from the client,
//! and the client's own presence.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::enums::UserStatus;
use crate::models::{Activity, CustomStatus};

/// The fork's `GatewayIdentifyFlags.UNREAD_COUNTS`: the session asks for `unread_count` on
/// READY's read states (unread counts spec §5.2). Far from upstream's bits; a gateway that
/// does not know it ignores it.
pub const IDENTIFY_FLAG_UNREAD_COUNTS: u32 = 1 << 30;

/// `flags` of `IDENTIFY`: `DEBOUNCE_MESSAGE_REACTIONS` (1 << 1) | `CHANNEL_THREADS` (1 << 2) |
/// `GUILD_VISITS` (1 << 3), as the Electron client sends (`GatewayIdentifyFlags` in the fork),
/// and [`IDENTIFY_FLAG_UNREAD_COUNTS`], sent to every server (unread counts spec §15 D8).
pub const IDENTIFY_FLAGS: u32 = 14 | IDENTIFY_FLAG_UNREAD_COUNTS;

/// `d` of `HELLO` (op 10).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// Milliseconds between heartbeats; 41250 on the reference instance.
    pub heartbeat_interval: u64,
}

/// `properties` of `IDENTIFY`: what this client is (`GatewaySocketProperties` in the fork).
///
/// [`Default`] fills the values that are fixed for this client (`browser`, `device`,
/// `desktop_app_channel`) and leaves the rest empty for the application to set; `e2ee_capable`
/// defaults to `false` and is the caller's to switch on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientProperties {
    /// Operating system family, e.g. `linux`, `windows`.
    pub os: String,
    /// Operating system version.
    pub os_version: String,
    /// Always [`ClientProperties::BROWSER`].
    pub browser: String,
    /// Version of this client.
    pub browser_version: String,
    /// Always [`ClientProperties::DEVICE`].
    pub device: String,
    /// Locale of the operating system.
    pub system_locale: String,
    /// Locale the client UI runs in.
    pub locale: String,
    /// Build identifier of this client.
    pub build_version: String,
    /// Version of this client, in the field the Electron shell reports its own version in.
    pub desktop_app_version: String,
    /// Always [`ClientProperties::DESKTOP_APP_CHANNEL`].
    pub desktop_app_channel: String,
    /// CPU architecture, e.g. `x86_64`.
    pub desktop_arch: String,
    /// Operating system family, as `os`.
    pub desktop_os: String,
    /// Whether this client can take part in end-to-end encrypted voice. The server reads it
    /// here, not in op 4, and refuses a non-capable client from an encrypted channel with
    /// [`GatewayErrorCode::VoiceE2eeRequired`](super::GatewayErrorCode::VoiceE2eeRequired).
    /// Set by the caller; `false` by default.
    pub e2ee_capable: bool,
}

impl ClientProperties {
    /// Value of `browser`.
    pub const BROWSER: &'static str = "Flaxative";
    /// Value of `device`.
    pub const DEVICE: &'static str = "desktop";
    /// Value of `desktop_app_channel`.
    pub const DESKTOP_APP_CHANNEL: &'static str = "stable";
}

impl Default for ClientProperties {
    fn default() -> Self {
        Self {
            os: String::new(),
            os_version: String::new(),
            browser: Self::BROWSER.to_owned(),
            browser_version: String::new(),
            device: Self::DEVICE.to_owned(),
            system_locale: String::new(),
            locale: String::new(),
            build_version: String::new(),
            desktop_app_version: String::new(),
            desktop_app_channel: Self::DESKTOP_APP_CHANNEL.to_owned(),
            desktop_arch: String::new(),
            desktop_os: String::new(),
            e2ee_capable: false,
        }
    }
}

/// The client's own presence: `presence` of `IDENTIFY` and `d` of op 3 (`GatewayPresence` in
/// the fork). Not to be confused with the `PRESENCE_UPDATE` dispatch, which is
/// [`GatewayEvent::PresenceUpdate`](super::GatewayEvent::PresenceUpdate).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PresenceUpdate {
    /// The status to show.
    pub status: UserStatus,
    /// Whether the user is away from the keyboard.
    pub afk: bool,
    /// Whether this is a mobile client; `false` here.
    pub mobile: bool,
    /// The custom status, or `null` (always written). Read leniently, as everywhere.
    #[serde(default, deserialize_with = "crate::models::presence::custom_status")]
    pub custom_status: Option<CustomStatus>,
    /// What the user is playing, for servers with the capability (game activity spec §5.1).
    /// `None` writes **no key** — today's frame, for a server without it; `Some(vec![])`
    /// writes `[]` (clears); never `null`. Read leniently: an absent key is `None`, `null`
    /// and `[]` are `Some(vec![])`.
    #[serde(
        default,
        deserialize_with = "crate::models::activity::present_activities",
        skip_serializing_if = "Option::is_none"
    )]
    pub activities: Option<Vec<Activity>>,
}

/// `d` of `IDENTIFY` (op 2). `Debug` redacts the token.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Identify {
    /// The raw session token.
    pub token: String,
    /// What this client is.
    pub properties: ClientProperties,
    /// Initial presence; left out of the frame when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence: Option<PresenceUpdate>,
    /// [`IDENTIFY_FLAGS`].
    pub flags: u32,
}

impl fmt::Debug for Identify {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identify")
            .field("token", &"<redacted>")
            .field("properties", &self.properties)
            .field("presence", &self.presence)
            .field("flags", &self.flags)
            .finish()
    }
}

/// `d` of `RESUME` (op 6). `Debug` redacts the token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resume {
    /// The raw session token.
    pub token: String,
    /// `session_id` of the `READY` being resumed.
    pub session_id: String,
    /// Sequence number of the last dispatch received.
    pub seq: u64,
}

impl fmt::Debug for Resume {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resume")
            .field("token", &"<redacted>")
            .field("session_id", &self.session_id)
            .field("seq", &self.seq)
            .finish()
    }
}

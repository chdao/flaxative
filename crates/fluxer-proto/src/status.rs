//! The voice status snapshot the local status API serves to companion apps (stream decks,
//! overlays).
//!
//! The types mirror `packages/desktop_ipc/src/DesktopBridgeTypes.ts` in the Electron fork
//! member for member, in the fork's order and camelCase on the wire, so companion apps
//! written against the Electron client keep working. They live here, not in
//! `flaxative-status-api` (which serves them and re-exports them), because `flaxative-core` builds
//! the snapshot and must not depend on a crate that does I/O.
//!
//! One member is the native client's own: [`VoiceStatusPayload::game`] (#1146), appended,
//! optional and left out of the JSON when there is none, so the protocol version stays 1 and
//! a companion app written for the Electron client reads the payload as before.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Where the local user's voice connection stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoiceStatusConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
}

/// One member of the voice channel the local user is in. A user who is there from several
/// devices appears once.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatusParticipant {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub is_self: bool,
    pub speaking: bool,
    pub self_mute: bool,
    pub self_deaf: bool,
    pub server_mute: bool,
    pub server_deaf: bool,
    pub camera_on: bool,
    pub streaming: bool,
}

/// The voice channel the local user is in. `guild_id` is `None` for DM calls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatusChannel {
    pub guild_id: Option<String>,
    pub guild_name: Option<String>,
    pub channel_id: String,
    pub channel_name: Option<String>,
    pub participants: Vec<VoiceStatusParticipant>,
}

/// The voice status snapshot pushed to companion apps. Its `Debug` does not name the game.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatusPayload {
    pub connection_state: VoiceStatusConnectionState,
    pub connected: bool,
    pub self_user_id: Option<String>,
    pub presence_status: Option<String>,
    pub self_mute: bool,
    pub self_deaf: bool,
    pub self_video: bool,
    pub self_stream: bool,
    pub channel: Option<VoiceStatusChannel>,
    /// The display name of the game the local user is playing (game activity, #1146): not in
    /// the fork's type, so written only when `Some` (no `"game"` member at all otherwise) and
    /// read as `None` when missing. `None` while game detection is off, while the game is
    /// hidden, while the user's status is invisible and while streaming privacy is on
    /// (`flaxative_core::games::rules::status_api_game`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<String>,
}

impl fmt::Debug for VoiceStatusPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // No game is named in a log (Game activity spec §9.4): only whether there is one.
        f.debug_struct("VoiceStatusPayload")
            .field("connection_state", &self.connection_state)
            .field("connected", &self.connected)
            .field("self_user_id", &self.self_user_id)
            .field("presence_status", &self.presence_status)
            .field("self_mute", &self.self_mute)
            .field("self_deaf", &self.self_deaf)
            .field("self_video", &self.self_video)
            .field("self_stream", &self.self_stream)
            .field("channel", &self.channel)
            .field("game", &self.game.as_ref().map(|_| ".."))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(game: Option<&str>) -> VoiceStatusPayload {
        VoiceStatusPayload {
            connection_state: VoiceStatusConnectionState::Disconnected,
            connected: false,
            self_user_id: Some("1".to_owned()),
            presence_status: Some("online".to_owned()),
            self_mute: false,
            self_deaf: false,
            self_video: false,
            self_stream: false,
            channel: None,
            game: game.map(str::to_owned),
        }
    }

    #[test]
    fn game_is_written_only_when_there_is_one() {
        let without = serde_json::to_value(payload(None)).expect("json");
        assert!(without.get("game").is_none(), "{without}");
        let with = serde_json::to_value(payload(Some("Example Quest"))).expect("json");
        assert_eq!(with["game"], "Example Quest");
        // Last, after the fork's members.
        let text = serde_json::to_string(&payload(Some("Example Quest"))).expect("json");
        assert!(text.ends_with(r#","game":"Example Quest"}"#), "{text}");
    }

    #[test]
    fn a_payload_without_game_still_reads() {
        let mut json = serde_json::to_value(payload(None)).expect("json");
        assert_eq!(
            serde_json::from_value::<VoiceStatusPayload>(json.clone()).expect("reads"),
            payload(None)
        );
        json["game"] = serde_json::json!("Example Quest");
        assert_eq!(
            serde_json::from_value::<VoiceStatusPayload>(json).expect("reads"),
            payload(Some("Example Quest"))
        );
    }

    #[test]
    fn debug_does_not_name_the_game() {
        let printed = format!("{:?}", payload(Some("Example Quest")));
        assert!(!printed.contains("Example Quest"), "{printed}");
        assert!(printed.contains("game"), "{printed}");
    }
}

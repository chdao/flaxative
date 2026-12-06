//! The JSON envelopes the status API puts around the voice status snapshot.
//!
//! The snapshot itself (`VoiceStatusPayload` and its parts) is defined in
//! `fluxer_proto::status`, where `flaxative-core` can build it without depending on this crate's
//! I/O (`flaxative_core::selectors::voice_status`); it is re-exported from here.

pub use fluxer_proto::status::{
    VoiceStatusChannel, VoiceStatusConnectionState, VoiceStatusParticipant, VoiceStatusPayload,
};
use serde::Serialize;

use crate::AppInfo;

/// Version of the status protocol, sent in the `hello` message.
pub const STATUS_API_PROTOCOL_VERSION: u32 = 1;

/// What the `hello` announces beyond the read-only protocol: `["control"]` while companion
/// control is on (Desktop shell spec §11). The protocol version stays 1.
const CONTROL_CAPABILITIES: &[&str] = &["control"];

/// First WebSocket message: `{"type":"hello","version":1,"app":{..}}`, plus
/// `"capabilities":["control"]` while control is on.
#[derive(Serialize)]
struct HelloMessage<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    version: u32,
    app: &'a AppInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    capabilities: Option<&'static [&'static str]>,
}

/// Body of the one-shot `GET /status`: the hello fields plus `voice_status`.
#[derive(Serialize)]
struct SnapshotMessage<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    version: u32,
    app: &'a AppInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    capabilities: Option<&'static [&'static str]>,
    voice_status: Option<&'a VoiceStatusPayload>,
}

/// WebSocket push: `{"type":"voice_status","data":..}`.
#[derive(Serialize)]
struct VoiceStatusMessage<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    data: Option<&'a VoiceStatusPayload>,
}

fn capabilities(control: bool) -> Option<&'static [&'static str]> {
    control.then_some(CONTROL_CAPABILITIES)
}

pub(crate) fn hello_json(app: &AppInfo, control: bool) -> String {
    to_json(&HelloMessage {
        kind: "hello",
        version: STATUS_API_PROTOCOL_VERSION,
        app,
        capabilities: capabilities(control),
    })
}

pub(crate) fn snapshot_json(
    app: &AppInfo,
    control: bool,
    voice_status: Option<&VoiceStatusPayload>,
) -> String {
    to_json(&SnapshotMessage {
        kind: "hello",
        version: STATUS_API_PROTOCOL_VERSION,
        app,
        capabilities: capabilities(control),
        voice_status,
    })
}

pub(crate) fn voice_status_json(data: Option<&VoiceStatusPayload>) -> String {
    to_json(&VoiceStatusMessage {
        kind: "voice_status",
        data,
    })
}

/// JSON text of a status, used to detect changes (`"null"` for `None`).
pub(crate) fn status_json(status: Option<&VoiceStatusPayload>) -> String {
    to_json(&status)
}

/// Serialising these plain structs (string keys, no custom impls) cannot fail; the fallback
/// only exists so that no code path here can panic.
fn to_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

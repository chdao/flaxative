//! The frame every gateway message travels in.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::identify::{Identify, PresenceUpdate, Resume};
use super::opcodes::Opcode;

/// One gateway frame, `{op, d, s, t}` (`GatewayPayload` in the fork's `GatewaySocket.ts`).
///
/// `s` and `t` are set on dispatches (`op` 0) only. On input a member that is absent and one
/// that is `null` read the same. On output `d` is always written, `null` when there is none (a
/// first heartbeat is `{"op":1,"d":null}`), while `s` and `t` are left out when unset. A `d` of
/// JSON `null` therefore reads as `None`.
///
/// `Debug` prints `d` as `<redacted>` for the frames that carry the user's own data:
/// `IDENTIFY` and `RESUME` hold the token, and a `PRESENCE_UPDATE` (op 3) the game the user
/// plays and its Steam app id (game icons spec §5.4: no log line or `Debug` output names
/// either); and for the dispatches that carry other users' presences (`PRESENCE_UPDATE`,
/// `READY`, `READY_SUPPLEMENTAL`, `GUILD_CREATE`, `GUILD_MEMBER_LIST_UPDATE`: their games and
/// icon hashes). Every other frame prints its payload.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    /// What the frame is.
    pub op: Opcode,
    /// The payload; its shape depends on `op` and, for dispatches, on `t`.
    #[serde(default)]
    pub d: Option<Value>,
    /// Sequence number of a dispatch, echoed in heartbeats and `RESUME`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s: Option<u64>,
    /// Dispatch name, e.g. `MESSAGE_CREATE`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t: Option<String>,
}

/// The dispatches that carry other users' presences: their games and, on a server with game
/// icons, the icons' hashes.
const PRESENCE_DISPATCHES: [&str; 5] = [
    "PRESENCE_UPDATE",
    "READY",
    "READY_SUPPLEMENTAL",
    "GUILD_CREATE",
    "GUILD_MEMBER_LIST_UPDATE",
];

impl fmt::Debug for Envelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        /// Prints as its text, unquoted.
        struct Redacted;
        impl fmt::Debug for Redacted {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("<redacted>")
            }
        }
        let mut out = f.debug_struct("Envelope");
        out.field("op", &self.op);
        let presences = self.op == Opcode::Dispatch
            && self
                .t
                .as_deref()
                .is_some_and(|t| PRESENCE_DISPATCHES.contains(&t));
        match self.op {
            Opcode::Identify | Opcode::Resume | Opcode::PresenceUpdate => out.field("d", &Redacted),
            _ if presences => out.field("d", &Redacted),
            _ => out.field("d", &self.d),
        };
        out.field("s", &self.s).field("t", &self.t).finish()
    }
}

impl Envelope {
    /// A frame the client sends: no sequence number, no dispatch name.
    pub fn new(op: Opcode, d: Option<Value>) -> Self {
        Self {
            op,
            d,
            s: None,
            t: None,
        }
    }

    /// `HEARTBEAT` carrying the last sequence number seen, `null` before the first dispatch.
    pub fn heartbeat(last_seq: Option<u64>) -> Self {
        Self::new(Opcode::Heartbeat, last_seq.map(Value::from))
    }

    /// `IDENTIFY`. The frame holds the token: never log it.
    pub fn identify(identify: &Identify) -> Self {
        Self::new(Opcode::Identify, serde_json::to_value(identify).ok())
    }

    /// `RESUME`. The frame holds the token: never log it.
    pub fn resume(resume: &Resume) -> Self {
        Self::new(Opcode::Resume, serde_json::to_value(resume).ok())
    }

    /// `PRESENCE_UPDATE` (op 3), the client announcing its own status.
    pub fn presence_update(presence: &PresenceUpdate) -> Self {
        Self::new(Opcode::PresenceUpdate, serde_json::to_value(presence).ok())
    }
}

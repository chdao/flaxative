//! Gateway opcodes and WebSocket close codes, copied from the fork's
//! `packages/constants/src/GatewayConstants.ts`. Values this client does not know are kept in
//! an `Unknown` variant and convert back unchanged.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Declares an integer-backed enum with an `Unknown` fallback and lossless `From` both ways.
macro_rules! wire_codes {
    (
        $(#[$meta:meta])*
        $name:ident: $repr:ty { $( $(#[$vmeta:meta])* $variant:ident = $value:literal ),+ $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$vmeta])* $variant, )+
            /// A value this client does not know; the raw number is kept.
            Unknown($repr),
        }

        impl From<$repr> for $name {
            fn from(value: $repr) -> Self {
                match value {
                    $( $value => Self::$variant, )+
                    other => Self::Unknown(other),
                }
            }
        }

        impl From<$name> for $repr {
            fn from(value: $name) -> Self {
                match value {
                    $( $name::$variant => $value, )+
                    $name::Unknown(other) => other,
                }
            }
        }
    };
}

wire_codes! {
    /// `op` of an [`Envelope`](super::Envelope) (`GatewayOpcodes` in the fork).
    ///
    /// Travels as a `u8`. A wire value that does not fit is a deserialization error for the
    /// frame, not `Unknown` and not a panic.
    Opcode: u8 {
        /// Server: an event; the frame has `s` and `t`.
        Dispatch = 0,
        /// Both ways: keep-alive carrying the last sequence number. From the server it asks for
        /// an immediate heartbeat.
        Heartbeat = 1,
        /// Client: start a session.
        Identify = 2,
        /// Client: own presence.
        PresenceUpdate = 3,
        /// Client: join, move or leave voice.
        VoiceStateUpdate = 4,
        /// Client: voice server latency probe.
        VoiceServerPing = 5,
        /// Client: continue a session after a reconnect.
        Resume = 6,
        /// Server: reconnect and resume.
        Reconnect = 7,
        /// Client: ask for guild members.
        RequestGuildMembers = 8,
        /// Server: the session is gone; `d` says whether it can be resumed.
        InvalidSession = 9,
        /// Server: first frame, carries `heartbeat_interval`.
        Hello = 10,
        /// Server: heartbeat acknowledged.
        HeartbeatAck = 11,
        /// Server: a request failed; `d` is `{code, message}`.
        GatewayError = 12,
        /// Both ways: peer-to-peer voice signalling.
        VoiceSignal = 13,
        /// Client: subscribe to member-list ranges and channels.
        LazyRequest = 14,
        /// Client: ask for guild member/online counts.
        RequestGuildCounts = 15,
        /// Client: ask for per-channel member counts.
        RequestChannelMemberCounts = 16,
        /// Client: ask for forum unread state.
        RequestForumUnreads = 28,
    }
}

impl Serialize for Opcode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(u8::from(*self))
    }
}

impl<'de> Deserialize<'de> for Opcode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        u8::deserialize(deserializer).map(Self::from)
    }
}

wire_codes! {
    /// Application close codes of the gateway WebSocket (`GatewayCloseCodes` in the fork).
    /// There is no 4006. Standard codes (1000, 1006, …) land in `Unknown`.
    CloseCode: u16 {
        /// Something went wrong server-side; reconnect and resume.
        UnknownError = 4000,
        /// The client sent an opcode the server does not know.
        UnknownOpcode = 4001,
        /// The client sent a frame the server could not decode.
        DecodeError = 4002,
        /// A frame was sent before `IDENTIFY`.
        NotAuthenticated = 4003,
        /// The token is not valid; reconnecting cannot help.
        AuthenticationFailed = 4004,
        /// `IDENTIFY` was sent twice.
        AlreadyAuthenticated = 4005,
        /// The sequence number in `RESUME` was not valid; identify afresh.
        InvalidSeq = 4007,
        /// Too many frames.
        RateLimited = 4008,
        /// The session timed out; identify afresh.
        SessionTimeout = 4009,
        /// Invalid shard in `IDENTIFY`.
        InvalidShard = 4010,
        /// The session would need sharding.
        ShardingRequired = 4011,
        /// The `v` query parameter is not supported.
        InvalidApiVersion = 4012,
    }
}

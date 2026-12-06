//! Fluxer gateway WebSocket client: connection lifecycle only
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.
//!
//! Two layers: [`GatewayMachine`] holds every protocol rule as a pure state machine, and
//! [`Connection`] is the tokio task that gives it a socket and a clock. Events come out as
//! [`fluxer_proto::GatewayEvent`]s, undigested.

pub mod compression;
pub mod connection;
pub mod machine;
mod transport;

pub use connection::{Connection, ConnectionEvent, FrameDirection, FrameTap};
pub use machine::{Compression, GatewayMachine, GatewayState, Input, Output};

/// Why a gateway socket could not be opened or used.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The gateway URL cannot be connected to.
    #[error("invalid gateway URL: {0}")]
    Url(String),
    /// TLS could not be set up.
    #[error("TLS setup failed: {0}")]
    Tls(String),
    /// The WebSocket could not be established, or failed.
    #[error("gateway connection failed: {0}")]
    Connect(#[source] Box<tokio_tungstenite::tungstenite::Error>),
    /// The server did not complete the handshake in time.
    #[error("gateway connection timed out")]
    Timeout,
    /// The zstd codec could not be created or failed while compressing.
    #[error("gateway compression failed: {0}")]
    Codec(#[source] std::io::Error),
    /// A frame could not be serialized.
    #[error("gateway frame could not be encoded: {0}")]
    Encode(#[source] serde_json::Error),
}

/// Result of this crate's fallible operations.
pub type Result<T> = std::result::Result<T, Error>;

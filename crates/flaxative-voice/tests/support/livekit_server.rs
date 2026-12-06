//! Where the LiveKit tests find their server and how they sign their tokens (#1272, #1317),
//! shared by every test that talks to a real `livekit-server`: the gate's suites
//! (`livekit_interop`, `apps/flaxative/tests/voice_livekit.rs`) and the manual tests and spikes
//! (`hw_encoder`, `livekit_camera_spike`, `livekit_video_spike`, `sender_consistency`,
//! `apps/flaxative/tests/stream_audio_livekit.rs`).
//!
//! - [`SERVER_ENV`] (`FLUXER_LIVEKIT_URL`) names the server, `ws://127.0.0.1:7880` (a
//!   `livekit-server --dev` on its default port) without it.
//! - [`KEY_ENV`] and [`SECRET_ENV`] (`FLUXER_LIVEKIT_KEY`, `FLUXER_LIVEKIT_SECRET`) are the key
//!   pair the server signs with; without them the pair of `livekit-server --dev`.
//!
//! `cargo xtask livekit-server -- <command>` starts a server of the command's own (free ports,
//! a key pair made for the run) and runs the command with the three variables set, so two
//! agents running these tests never share a server; `cargo xtask livekit-interop` does the
//! same for the gate's suites.
//!
//! Included with `#[path]` by each test binary (`apps/flaxative`'s from here too).

#![allow(dead_code, reason = "each test binary uses part of it")]

use livekit_api::access_token::AccessToken;

/// Where the test server listens, if not on its default port.
pub const SERVER_ENV: &str = "FLUXER_LIVEKIT_URL";
/// A `livekit-server --dev` on its default port.
pub const DEFAULT_SERVER: &str = "ws://127.0.0.1:7880";
/// The key pair the test server signs with, if not the one of `livekit-server --dev`.
pub const KEY_ENV: &str = "FLUXER_LIVEKIT_KEY";
pub const SECRET_ENV: &str = "FLUXER_LIVEKIT_SECRET";
/// The key pair of `livekit-server --dev`, public knowledge.
const DEV_KEY: &str = "devkey";
const DEV_SECRET: &str = "secret";

/// A variable's value, unless it is unset or empty.
fn read(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// The server's URL: [`SERVER_ENV`], else [`DEFAULT_SERVER`].
pub fn server() -> String {
    read(SERVER_ENV).unwrap_or_else(|| DEFAULT_SERVER.to_owned())
}

/// The API key and secret the tokens are signed with: [`KEY_ENV`] and [`SECRET_ENV`], else
/// the dev pair.
pub fn api_key_pair() -> (String, String) {
    (
        read(KEY_ENV).unwrap_or_else(|| DEV_KEY.to_owned()),
        read(SECRET_ENV).unwrap_or_else(|| DEV_SECRET.to_owned()),
    )
}

/// A token signed with [`api_key_pair`], to be given its identity and grants.
pub fn access_token() -> AccessToken {
    let (key, secret) = api_key_pair();
    AccessToken::with_api_key(&key, &secret)
}

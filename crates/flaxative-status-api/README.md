# flaxative-status-api

## What it does

The local companion status API the Electron app exposes to companion apps (stream decks, overlays): a small HTTP/WebSocket server on `127.0.0.1:21863` serving `/status`, with a token in the query string. It is a port of `fluxer_desktop/src/main/StatusApi.ts` in the fork and speaks the same protocol, so existing companion apps keep working. Foundation ships the server with a `null` voice status; voice (sub-project 2) publishes real payloads (Foundation spec §6).

Protocol:

- `GET /status?token=<token>` → `200`, `Cache-Control: no-store`, body `{"type":"hello","version":1,"app":{"version","channel","platform"},"voice_status":null|{..}}`.
- WebSocket upgrade on the same URL → the server sends `{"type":"hello","version":1,"app":{..}}`, then `{"type":"voice_status","data":null|{..}}`, then a new `voice_status` each time the status changes. A client may send `{"op":"get_voice_status"}` to be sent the current one again; anything else is ignored.
- `GET /avatars/default/<index>.png?token=<token>` → `200`, `Content-Type: image/png`, `Cache-Control: max-age=86400`: the client's bundled default avatar `index` (the URL `avatarUrl` carries for a user without an avatar, Desktop shell spec §11). Same peer, origin and token rules as `/status`; `404` for an unknown index (only with the token), `405` for other methods. The images are handed in by the caller; the crate reads no files.
- Companion control (Desktop shell spec §11, §18 Q7), off by default: while on, `hello` (and the one-shot `GET /status`) carry `"capabilities":["control"]` and a client may send `{"op":"set_mute","value":bool}`, `{"op":"set_deaf","value":bool}`, `{"op":"toggle_mute"}`, `{"op":"toggle_deaf"}` or `{"op":"disconnect"}`. They reach the runtime as `CompanionOp` (from `flaxative-core`) and are answered by the next `voice_status`. At most 10 ops per second per client (rolling window; more are dropped); ops while control is off, malformed ones (`set_mute` without a boolean `value`) and unknown ones are ignored. The protocol version stays 1. Switching control on or off disconnects every client so each reads the new `hello`.
- `404` for any other path (and for a request caught in the moment the API is being disabled); `403` for a wrong or missing token, a non-loopback peer, or a web `Origin` (allowed: no header, `null`, a non-http(s) scheme, or host `127.0.0.1` / `localhost` / `[::1]`); `405` for methods other than GET; `503` for a 17th WebSocket client.
- The server PINGs every 15 s and drops clients that were silent for 45 s or stopped reading (64 queued pushes, or a write stuck for 15 s). Dropped clients are expected to reconnect.

`voice_status` is `VoiceStatusPayload` (`VoiceStatusChannel`, `VoiceStatusParticipant`), typed exactly as `packages/desktop_ipc/src/DesktopBridgeTypes.ts` in the fork, camelCase on the wire, plus one member of the native client's own: `game` (#1146), the display name of the game the user plays, last and optional — there is no `"game"` member at all when there is none (game detection off, the game hidden, the user invisible, streaming privacy on). An added optional member is backward compatible, so the protocol version stays 1. The types are defined in `fluxer_proto::status` and re-exported from this crate; `flaxative_core::selectors::voice_status(&app)` builds the payload.

## How to use it

Call from inside a Tokio runtime; the runtime (`apps/flaxative`) owns the handle:

```rust
use flaxative_status_api::{AppInfo, StatusApi, StatusApiConfig};

let api = StatusApi::start(StatusApiConfig::new(
    settings.companion_apps_enabled,
    settings.status_api_token.clone(), // secrecy::SecretString
    AppInfo::stable(env!("CARGO_PKG_VERSION")),
));
api.publish(None);            // or Some(VoiceStatusPayload { .. }); pushes only on change
api.set_token(new_token);     // token regeneration: disconnects current clients
api.set_enabled(false);       // the "Companion apps" toggle: releases the port
api.stop();                   // also happens on drop
```

`StatusApiConfig` also takes `control` ("Let companion apps control your voice") and `default_avatars` (`Arc<[bytes::Bytes]>`, PNG bytes by index); `new` sets them off and empty. Then:

```text
let mut ops = api.take_ops().expect("once");   // tokio mpsc::Receiver<CompanionOp>
while let Some(op) = ops.recv().await {
    if let Some(action) = companion_action(&app, op) { /* apply it */ }
}
api.set_control(true);        // the control switch: clients reconnect and see the capability
api.bind_error();             // Some(AddrInUse) while another program holds the port
```

`take_ops` hands the receiver out once; ops that find its queue (64) full are dropped. `bind_error()` is `Some` only while the API is enabled, not listening and retrying, and backs the settings' port warning (`flaxative_core::shell::companion::port_warning`). Build the payload with `flaxative_core::selectors::voice_status::voice_status_with(&app, Some(&DefaultAvatarBase::new(addr, token)))` so default avatars get their URL (the client's runtime does, `apps/flaxative/src/machine_rt.rs`, and polls `bind_error`, #889).

`start` never fails. As in the Electron app, the port is held only while the API is enabled: `set_enabled(true)` binds at once, `set_enabled(false)` disconnects every client and releases the port (connection refused), and `stop()` (or drop) does the same for good. `port: 0` binds a free port, which the tests use.

If the port is taken when the API wants it (typically the Electron app is running and holds 21863), `start`/`set_enabled` log one warning, `local_addr()` returns `None`, and binding is retried every 5 s in the background until it succeeds, so companion apps reach the native client once the other app quits. Retries log nothing more until the outcome changes (a different error, or `listening on …` once bound). Disabling or stopping ends the retries; enabling again starts over. The retry task holds only a weak reference to the handle, so it never outlives it.

## What it depends on

`tokio` (net, time, sync), `bytes` (the avatar images), `tokio-tungstenite` (WebSocket framing; the handshake and the one-shot HTTP response are written by hand, there is no HTTP framework), `futures-util`, `secrecy` (token), `serde` / `serde_json` (payload), `tracing`, `fluxer-proto` for the payload types (pure data), and `flaxative-core` for `CompanionOp` (no I/O; it does not depend on this crate).

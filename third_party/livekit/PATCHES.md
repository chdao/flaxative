# Changes against `livekit` 0.10.1

The published package (`livekit-0.10.1.crate`, sha256
`9ae9e2c73d80a565c359ceb014552f84a588f7b14f6817103c1a1715c8cda00c`, upstream
[livekit/rust-sdks](https://github.com/livekit/rust-sdks) commit `88705b15`, path `livekit/`)
with the changes below. Line numbers name the published files. See `../README.md` for how to
upgrade.

## Stereo audio publishing (Text chat 54, #354; #223)

0.10.1 never marks a published audio track as stereo: `AddTrackRequest` is built without
`stereo` or `AudioTrackFeature::TfStereo` (`src/room/participant/local_participant.rs:414-429`)
and `TrackPublishOptions` has no option for it. The server then answers without `stereo=1` for
the track and libwebrtc's Opus encoder downmixes a two-channel source. The JS client
(`forceStereo`) sends `stereo` + `TF_STEREO` and rewrites the answer's Opus `a=fmtp` for that
track's mid to `stereo=1`; the SDK already does the like for single-PC offers
(`src/rtc_engine/peer_transport.rs:335` `munge_stereo_for_audio`). The patch adds the same,
opt-in. Every change is marked `fluxer-native patch (PATCHES.md)` in the source.

- `src/room/options.rs:166` (`TrackPublishOptions`): new field `pub stereo: bool`, `false` in
  `Default` (`:185`), so every existing caller is unchanged.
- `src/room/participant/local_participant.rs:429` (`publish_track_with_video_send_encodings`,
  after the preconnect-buffer feature): calls the new `fn mark_stereo(req, kind, options)`
  (added before `mod tests`, `:1214`), which for an audio track with `stereo` sets the
  deprecated `AddTrackRequest.stereo` and adds `TfStereo` to `audio_features`. Video and mono
  audio are untouched.
- `src/rtc_engine/rtc_session.rs:2057` (`SessionInner::create_sender`, before the transceiver
  is added): for a stereo audio track, `publisher_pc.add_stereo_track(track id)`.
- `src/rtc_engine/peer_transport.rs`:
  - `TransportInner` (`:49`) gains `stereo_track_ids: HashSet<String>` (empty in `new`, `:90`).
  - New `pub async fn add_stereo_track(&self, track_id)`, and the private
    `munge_stereo_answer`, `munge_stereo_for_mids` and `add_stereo_params` (before
    `clear_pending_initial_offer`, `:248`).
  - `set_remote_description` (`:168`): an *answer* is passed through `munge_stereo_answer`
    before it is applied. That finds the mids of the transceivers whose sender's track is a
    stereo track, and on the Opus `a=fmtp` line of each such `m=audio` section adds
    `stereo=1` and `sprop-stereo=1`, each only when a parameter of that name is absent (an
    existing `stereo=` is left alone); an Opus payload without an fmtp line gets one after its
    `a=rtpmap`. Other sections, other lines, CRLF/LF and the trailing line ending are kept.
    With no stereo track, for an offer, or when the munged SDP does not parse, the
    description is applied as it came.
- Unpublishing (#360): `LocalParticipant::unpublish_track` (`local_participant.rs:701`, after
  `remove_track`) calls the new `RtcEngine::remove_stereo_track(track id)` (`mod.rs`, before
  `mute_track`; like `remove_track` it does not wait for a reconnection), which goes through
  the new `RtcSession::remove_stereo_track` (after `remove_track`) to the new
  `pub async fn PeerTransport::remove_stereo_track` (after `add_stereo_track`): the track's id
  leaves `stereo_track_ids`, so the set holds only published tracks. A removed id matched no
  sender any more, so answers are munged as before.
- Unit tests: `add_track_request_marks_stereo` (`local_participant.rs`, `mod tests`),
  `answer_munging_sets_stereo_only_for_stereo_mid` and `stereo_track_ids_are_dropped_on_unpublish`
  (`peer_transport.rs`, `mod tests`). End to
  end: `screen_share_audio_arrives_in_stereo` in `crates/flaxative-voice/tests/livekit_interop.rs`
  against `livekit-server` 1.12.0.

Receiving stereo in dual peer connection mode (#359; a server that declines single PC): there
the server offers and the subscriber answers, and libwebrtc's answer does not repeat the
offer's `stereo=1`, so the track was decoded as mono. As the JS client does for the mids its
offer marks stereo, `PeerTransport::create_anwser` (`peer_transport.rs:211`) now reads the
mids of the offer's `m=audio` sections whose Opus `a=fmtp` has `stereo=1`
(`stereo_mids_of_offer`, new) and, before the answer becomes the local description and is
sent, adds `stereo=1` (only that: this side does not send) to their Opus fmtp
(`munge_stereo_receive`, new; `munge_stereo_for_mids` and `add_stereo_params` became
`munge_stereo_for_mids_with` and `add_params`, which take the parameter names). An answer that
does not parse once munged is used as it came. In single PC mode (the SDK's default,
`RoomOptions::single_peer_connection`) the receiving side's own offer already carries
`stereo=1` for every Opus payload (upstream's `munge_stereo_for_audio`), and the interop test
receives stereo from `livekit-server` 1.12.0, the instance's version. Unit tests:
`own_answer_receives_stereo_for_the_offers_stereo_mids` (which mids, which parameter) and
`own_answer_with_stereo_is_accepted` (through real peer connections: the answer and the local
description keep `stereo=1`; fails without the patch). No interop test runs dual PC mode: the
client never turns single PC off, and `livekit-server` 1.12.0 accepts it.

This is a candidate for upstream (livekit/rust-sdks).

## Sender parameters of a published video track (#224)

0.10.1 keeps a local track's RTP sender to itself: `LocalVideoTrack::transceiver()` is
`pub(crate)` (`src/room/track/local_video_track.rs:324`) and `Room::publisher_senders()` is
behind the test-only feature `__lk-e2e-test`. A screen share's new bitrate ceiling,
degradation preference or scalability mode could only take effect by publishing again (a
viewer gap). libwebrtc's `RtpSender::set_parameters` changes them in place.

- `src/room/track/local_video_track.rs` (after `transceiver`):
  `pub fn update_sender_parameters(&self, update: impl FnOnce(&mut RtpParameters)) ->
  Result<(), RtcError>` reads the sender's parameters, lets `update` change them and applies
  them with `set_parameters` (an `InvalidState` error when the track is not published, or
  libwebrtc's own refusal, which changes nothing); `pub fn sender_parameters(&self) ->
  Option<RtpParameters>` reads them.
- Unit test: `sender_parameters_change_in_place` (same file, `mod tests`), through a real
  peer connection's transceiver.
- Used by `flaxative-voice` (`LiveKitRoom::update_screen_encoding`, `screen_sender_parameters`).

## Sender parameters of a published audio track (#1561)

The same gap for audio: `LocalAudioTrack::transceiver()` is `pub(crate)`
(`src/room/track/local_audio_track.rs:148`), so the microphone's bitrate ceiling, given once
in `TrackPublishOptions::audio_encoding` at publish, could not follow a voice channel whose
bitrate changes during a call without publishing the track again. The JS client sets the
sender's `encodings[].maxBitrate` in place (`sender.setParameters`).

- `src/room/track/local_audio_track.rs` (after `transceiver`): `pub fn
  update_sender_parameters(&self, update: impl FnOnce(&mut RtpParameters)) -> Result<(),
  RtcError>` and `pub fn sender_parameters(&self) -> Option<RtpParameters>`, as for the video
  track above.
- Unit test: `sender_parameters_change_in_place` (same file, new `mod tests`), through a real
  peer connection's transceiver.
- Used by `flaxative-voice` (`LiveKitRoom::set_mic_bitrate`).

## Forgetting the WebRTC runtime (#931)

`LkRuntime::instance()` (`src/rtc_engine/lk_runtime.rs:75`) hands out the process's runtime (its
peer connection factory, and with it libwebrtc's audio device module and audio state) for as
long as anything holds it, and makes a new one only after the last holder let go. The client
keeps it for the whole run (`flaxative-voice` `rtc.rs`, `WebRtcRuntime`), so a runtime whose audio
device stopped pulling remote audio (#931: voices silent until a restart, across rooms) could
not be replaced without a restart.

- `src/rtc_engine/lk_runtime.rs:97` (before `pc_factory`): new
  `pub fn LkRuntime::forget_instance()`, which clears the `Weak` the next `instance()` upgrades,
  so that it makes a new runtime even while the old one is still held. Holders of the old one
  keep using it until they drop it.
- Used by `flaxative-voice` (`WebRtcRuntime::remake`) at the join after a subscribed track got no
  audio at all. End to end: `a_stalled_audio_device_makes_the_runtime_again_at_the_next_join`
  in `crates/flaxative-voice/tests/livekit_interop.rs` (a new factory although the old one is held,
  and a voice is heard with it).

## Track signals sent in order (#573)

Upstream's `RemoteParticipant::add_publication`
(`src/room/participant/remote_participant.rs:347` in the published 0.10.1) registers four
callbacks on the publication: `on_subscription_update_needed` (`:358`) sends each
`UpdateSubscription` (from `RemoteTrackPublication::set_subscribed`), and
`on_enabled_status_changed`, `on_video_dimensions_changed` and `on_video_quality_changed`
(`:404`, `:428`, `:453`) each send an `UpdateTrackSettings`. Each callback sends its signal from
a `tokio::spawn`ed task of its own (the `tokio::spawn` lines are `:364`, `:408`, `:432`,
`:457`). Two updates asked one after the other therefore race: on a multi-thread runtime the
second task can write its signal before the first. The client asks "unsubscribed" for a screen
share nobody watches as soon as it is published, then "subscribed" when the user watches it;
when the subscribe overtook the unsubscribe, the SFU ended up unsubscribed while the SDK (and
the client) believed the track subscribed, and the stream stayed on "loading" for good (#573:
`livekit-server` 1.12.0's debug log showed `subscribing to track` then `unsubscribing from
track` for the share in every failing run; the end-to-end test failed 20 times in 30 on four
busy cores before, 0 in 100 after).

- `RemoteInfo` (`:52`) gains `signals: SignalQueue<proto::signal_request::Message>`, made in
  `RemoteParticipant::new` with the engine's session number and `send_request_in` (below).
  Once an `UpdateSubscription` has been handed to the signal client it logs
  `subscriber: UpdateSubscription handed to the signal client: tracks=…, subscribe=…` at
  `debug`, in send order, as the queue sends one signal at a time. Handed over is not
  necessarily written: `SignalClient::send` returns as well when it holds the signal for a
  resume (it is written when the resume completes) or drops it because the session was
  cancelled.
- The four callbacks of `add_publication` build their signal synchronously, in the order they
  are called, and `push` it on that queue instead of spawning a task that sends it.
- New `struct SignalQueue<T>` (end of the file): `push` appends to a FIFO and starts a sender
  task when none is running; that one task sends the oldest signal, one at a time, until the
  FIFO is empty. Signals about one participant's tracks are thus written in the order they were
  asked for. Whether a sender runs is decided under the FIFO's lock, both by `push` and by the
  sender when it finds the FIFO empty and stops, so no signal is left without a sender. A send
  that panics loses its signal only (logged at `warn`); a sender task dropped with its runtime
  clears the flag, and the next push sends what was left. A long resume keeps one task waiting,
  not one per signal.
- The queue is bound to its participant and its session. `push` records the engine's session
  number (`RtcEngine::session_generation`) with the signal, and the sender drops a signal whose
  session is no longer current; the send itself goes through `RtcEngine::send_request_in`,
  which checks the number again under the engine's handle lock and hands the signal to that
  session's signal client (`send_request` took whichever session was current when the send
  ran). `close` drops what is queued and every later push; it is called when the participant
  is disconnected (`Room::handle_participant_disconnect`, `src/room/mod.rs`, which a full
  reconnect's `handle_restarting` calls for every participant) and when its `RemoteInfo` is
  dropped. Without this, after a full reconnect an unsubscribe still queued on the old
  participant (deafen) could be sent on the new session after the new participant's
  subscribe (undeafen), and leave the track unsubscribed. The debug line says
  `UpdateSubscription dropped, its session ended` for such a signal.
- `src/rtc_engine/mod.rs`: `EngineInner` gains `session_generation: AtomicU64`, counted up
  under the `running_handle` write lock in `try_restart_connection` when the current session
  is closed (a resume keeps the session and the number); `RtcEngine::session_generation` and
  `RtcEngine::send_request_in` are new, `pub(crate)`.
- Unit tests (same file, `mod tests`): `signals_reach_the_server_in_the_order_they_were_asked`
  (the unsubscribe's send is held up and the subscribe must not overtake it; with upstream's
  task per signal it fails, the subscribe being sent while the unsubscribe waits);
  `one_task_sends_however_many_are_waiting` and
  `a_dropped_sender_task_does_not_leave_the_queue_behind` (both fail with a task per signal);
  `pushes_racing_the_sender_are_all_sent_once_in_order` (pushes from another thread as the
  sender finishes, on a multi-thread runtime; fails within a few rounds if the sender clears
  its flag outside the lock); `a_send_that_panics_loses_only_its_signal`;
  `a_signal_of_an_ended_session_is_not_sent_on_the_next_one` and
  `a_closed_queue_sends_nothing_more` (deafen queued behind a held send, full reconnect,
  subscribe on the new participant: the stale unsubscribe must not follow; both fail when the
  queue ignores the session and `close`). End to end:
  `watching_a_real_share_puts_its_frames_on_the_bus` in `apps/flaxative/tests/voice_livekit.rs`.

This is a candidate for upstream (livekit/rust-sdks).

## Peer connections closed before they are freed (#1572)

webrtc-sys's `PeerConnection` (the handle `libwebrtc::peer_connection::PeerConnection` wraps) is
also the native connection's observer, and its destructor does not close the connection. A
connection whose last handle goes without `close` keeps running in libwebrtc, and its signalling
thread then calls into the freed observer (`OnSignalingChange`, `OnIceCandidate`): SIGSEGV
(#842's crash in `fluxer/voice_livekit`). 0.10.1 closes its connections only in
`SessionInner::close`, which `RtcSession::close` reaches after awaiting the session's tasks, so
they were freed unclosed when a join was dropped before it returned (single peer connection
mode makes the publisher connection and its first offer in `RtcSession::connect` before
`SignalClient::connect`; a join cancelled or retried after it, in
`wait_pc_connection`, drops the whole `RtcSession`), and when a `Room::close` was dropped
before it got there (a leave that timed out, or a quit that did not wait for it, while it
unpublished the tracks or awaited the tasks).

- `src/rtc_engine/peer_transport.rs`: `impl Drop for PeerTransport` (after the struct) closes
  its connection. Closing a closed connection does nothing. This alone guarantees the order on
  every path: a transport is the owner, and any other handle of its connection is dropped
  later, closed.
- `src/rtc_engine/rtc_session.rs`: the synchronous start of `SessionInner::close` (mark the
  session closed, wake `pc_state_notify`, detach the publisher's senders, close both
  connections) is now `SessionInner::close_peer_connections`, done once (`closed.swap`);
  `close` calls it first, as before. New `pub fn RtcSession::close_peer_connections`, and
  `impl Drop for RtcSession` (before `impl RtcSession`): a session dropped without a finished
  close (never closed, or a close dropped while it awaited the tasks) closes its connections
  at once instead of when its tasks let go of it; after a finished close it does nothing.
- `src/room/mod.rs` (after `close_with_reason`): new `pub fn Room::close_peer_connections`,
  which closes the current session's connections now, synchronously, without telling the
  server. `flaxative-voice` calls it when a leave ends, however it ends (`rtc.rs`,
  `ClosePeerConnections`), so a leave that timed out or was cancelled halfway leaves no
  connection of the current session running. A session that a full reconnect is still
  building in the engine's detached task is not reached by it; its connections close when
  that session is dropped (the transport's `Drop`).
- `src/rtc_engine/peer_transport.rs`, `pub mod audit`, re-exported (hidden) as
  `rtc_engine::peer_connection_audit`: off unless a test turns it on (`record(true)`); then
  each new transport hands a clone of its connection to a record (`peek`, `take`), with
  whether the transport is gone. For tests that check every connection is closed.
- Unit tests: `a_dropped_transport_closes_its_peer_connection` (`peer_transport.rs`, an offer
  in flight) and `a_join_dropped_while_signalling_closes_its_peer_connection`
  (`rtc_session.rs`, against a listener that never answers); both fail without the patch. End
  to end: `closing_while_joining_closes_the_peer_connection` (no server) and
  `a_cancelled_join_or_leave_closes_the_peer_connections` (`livekit-server` 1.12.0: joins
  cancelled at points spread over a join and while the connection connects, and a leave
  cancelled after its first step) in `crates/flaxative-voice/tests/livekit_interop.rs`.

This is a candidate for upstream (livekit/rust-sdks).

## Build: tested on its own, outside the workspace

Nothing in the library changes; this only makes the package's unit tests build and run with
`cargo test --lib --manifest-path third_party/livekit/Cargo.toml` (step `vendored-tests` of
`cargo xtask ci`). The package is excluded from the workspace (`exclude`), so Cargo does not
lock its unused TLS features; see `../README.md`.

- `Cargo.toml` (the normalised manifest crates.io serves):
  - `[lib] doctest = false`: upstream's `ignore`d doc examples (e.g.
    `src/platform_audio/mod.rs:339`) do not compile on their own.
  - The `[[example]]` (`platform_audio`) and the fifteen `[[test]]` targets are removed: they
    need a LiveKit server and the `__lk-e2e-test` feature. Their files stay in `examples/` and
    `tests/` as published.
  - `[dev-dependencies]` keeps only `http` and `tokio` (`rt`, `macros`, `time`), which the unit
    tests in `src/` use; `anyhow`, `livekit-api` (`services`), `livekit-data-stream`
    (`test-utils`), `livekit-token`, `rand`, `serial_test`, `test-case` and `test-log` served the
    removed targets only.
  - `[lints]`: `clippy::all`, and rustc's `dead_code`, `deprecated`,
    `mismatched_lifetime_syntaxes`, `unreachable_patterns` and `unused_imports`, are allowed.
    Upstream's code does not build clean under `clippy -D warnings`, and it stays as
    published. The patch's own code was checked with those lints on.
- `rustfmt.toml` (new): upstream's formatting (`edition = "2021"`,
  `use_small_heuristics = "Max"`), so `cargo fmt --all` leaves the sources as published.
- `LICENSE` (new): the Apache License 2.0 text. The package declares `license = "Apache-2.0"`
  but ships no licence file.
- `PATCHES.md` (this file).

The package's `Cargo.lock`, `Cargo.toml.orig` and `.cargo_vcs_info.json` stay as published.
The client's build never reads that `Cargo.lock`; `vendored-tests` replaces it with the
workspace's for the test run and restores it.

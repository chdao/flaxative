# third_party

Upstream crates vendored into this repository because the client needs a change the published
release does not have. Each one is the crates.io package as published, plus the changes its
`PATCHES.md` lists, and replaces the registry crate through `[patch.crates-io]` in the
workspace `Cargo.toml`. It keeps the published version number, so every requirement on that
version (ours and other crates') resolves to the vendored copy. In `Cargo.lock` the only change
is that the crate's entry loses its registry `source` and `checksum` (a path package); no crate
is added or removed, so `cargo deny` sees the same graph as with the registry crate.

| Directory | Crate | Why | Licence |
|-----------|-------|-----|---------|
| `cosmic-text/` | [`cosmic-text`](https://crates.io/crates/cosmic-text) 0.15.0 ([pop-os/cosmic-text](https://github.com/pop-os/cosmic-text)) | iced's text shaping, made safe for any server string (#1363): a bidi paragraph separator inside one line (U+2029, U+001C to U+001E, U+0085) between left-to-right and right-to-left text (`"Ada\u{2029}עדה"`) made `ShapeLine::build` assert (`shape.rs:960`), and the panic poisoned iced's global font system lock, so every later text draw failed too. Such a line is now shaped with its first paragraph's direction. Member name fonts out of the last-resort glyph fallback (#1484): iced's one font system tried every face for a glyph no other font had, so a loaded name font could draw characters of any text; a program can now exclude families from that step. Patched here rather than by cleaning strings in the UI because every iced text widget, text input and editor, and every string of every source, goes through this one function (see its `PATCHES.md`). | MIT or Apache-2.0 (`cosmic-text/LICENSE-MIT`, `cosmic-text/LICENSE-APACHE`) |
| `cpal/` | [`cpal`](https://crates.io/crates/cpal) 0.18.2 ([RustAudio/cpal](https://github.com/RustAudio/cpal)) | Virtual microphones (#344): the PipeWire host enumerated `Audio/Sink`, `Audio/Source`, `Audio/Duplex`, their `/Internal` variants and streams only, so a virtual source (`Audio/Source/Virtual`: a soundboard's virtual mic, `pw-loopback`, `module-remap-source`), which the voice settings list, was not found by `device_by_id` and the engine fell back to the default microphone. It is now a source like any other (upstream master has the same gap). Its unit tests run with `--features pipewire` (see its `PATCHES.md`). | Apache-2.0 (`cpal/LICENSE`) |
| `deep_filter/` | DeepFilterNet's `libDF` 0.5.6 ([Rikorose/DeepFilterNet](https://github.com/Rikorose/DeepFilterNet) tag `v0.5.6`, path `libDF/`) and its DeepFilterNet3 model | The DeepFilterNet noise suppression (#868). Not on crates.io at this version, so it is a **path dependency** of `flaxative-audio`, not a `[patch.crates-io]` replacement, trimmed to the tract inference with the model compiled in; its own unit tests are not vendored, `flaxative-audio`'s tests cover it (see its `PATCHES.md`). | MIT or Apache-2.0 (`deep_filter/LICENSE-MIT`, `deep_filter/LICENSE-APACHE`) |
| `iced_widget/` | [`iced_widget`](https://crates.io/crates/iced_widget) 0.14.2 ([iced-rs/iced](https://github.com/iced-rs/iced) at `54abf81d`, path `widget/`) | The clipboard keys of PC keyboards in every text box: Shift+Insert pastes (the CLIPBOARD selection, as Ctrl+V), Ctrl+Insert copies, Shift+Delete cuts the selection or, without one, deletes. iced's text input and text editor bind Ctrl+C/X/V only, and the text input has no hook for its keys; patched here rather than by wrapping each field because every single-line field of the client, popups' included, is that one widget (see its `PATCHES.md`). | MIT (`iced_widget/LICENSE`) |
| `image-webp/` | [`image-webp`](https://crates.io/crates/image-webp) 0.2.4 ([image-rs/image-webp](https://github.com/image-rs/image-webp) at `08b57d47`) | The WebP decoder `image` uses, made safe for hostile files (cosmetics re-check 2): it allocated the VP8 planes from a bitstream's own header before comparing it with the frame, read chunks past the RIFF size, stepped from frame to frame without the pad byte, and allocated up to 65,536 Huffman groups from one 16-bit field. Each bitstream must now be its frame's size before anything is allocated, the container is walked as `flaxative-platform`'s `webp_shape` walks it, groups are capped as libwebp caps them, and one decode allocates at most a budget derived from the canvas, its prefix codes and transforms within a smaller one of their own, a freed buffer refunded (cosmetics re-check 3; see its `PATCHES.md`). `flaxative-platform` now depends on it directly, to set its memory limit, which `image`'s wrapper never does. | MIT or Apache-2.0 (`image-webp/LICENSE-MIT`, `image-webp/LICENSE-APACHE`) |
| `livekit/` | [`livekit`](https://crates.io/crates/livekit) 0.10.1 ([livekit/rust-sdks](https://github.com/livekit/rust-sdks) at `88705b15`) | Publish an audio track as stereo: `TrackPublishOptions::stereo`, used for the screen share's sound (Text chat 54, #223, #354). 0.10.1 has no way to ask for it, so the Opus encoder downmixes. Track signals in order (#573): each subscription and track-settings update was sent from a task of its own, so a subscribe could overtake the unsubscribe asked just before it and leave a watched stream loading for good; they now go through one ordered queue per participant, dropped once the participant is gone or its session ended. Stereo received in dual peer connection mode too (#359). A published video track's RTP sender parameters changed in place (#224: `LocalVideoTrack::update_sender_parameters`), so a screen share's new bitrate needs no new publish. The same for a published audio track (#1561: `LocalAudioTrack::update_sender_parameters`), so the microphone follows a voice channel's new bitrate during a call. Peer connections closed before they are freed (#1572): a transport closes its connection when dropped, and a room's connections can be closed at once, so a join or a leave cancelled halfway no longer frees a connection libwebrtc still runs (a crash). | Apache-2.0 (`livekit/LICENSE`) |
| `rusty_ffmpeg/` | [`rusty_ffmpeg`](https://crates.io/crates/rusty_ffmpeg) 0.16.7+ffmpeg.8 | The FFmpeg bindings under `rsmpeg` 0.18.0 (Text chat 64, #404): generated with the workspace's bindgen 0.72 (0.71 makes FFmpeg's structs opaque with libclang ≥ 22), rebuilt when the committed Windows binding changes, and on Windows calling avutil, avcodec and avformat through the bundled DLLs by name, since LiveKit's `webrtc.lib` carries Chromium's own FFmpeg under the same names (#1577). The newer 0.17 binds FFmpeg 8.1, which `rsmpeg` 0.18 does not use. | MIT (`rusty_ffmpeg/LICENSE`) |
| `smithay-clipboard/` | [`smithay-clipboard`](https://crates.io/crates/smithay-clipboard) 0.7.3 ([Smithay/smithay-clipboard](https://github.com/smithay/smithay-clipboard) at `26c2f53f`) | Files dropped on the window under Wayland (#1588). iced's Wayland clipboard (`window_clipboard` → `clipboard_wayland` → this crate) creates the client's `wl_data_device` for each seat, and Mutter keeps one data device per client (a second one unlinks the first, and a drag goes to one device only), so a drop listener of our own beside it would break paste or miss drops on GNOME. Its empty drag and drop handlers now hand drags offering `text/uri-list` to the one drop target the process sets (`dnd::set_drop_target`, set by `flaxative-platform`'s `file_drop`); without a target it behaves as published, and the clipboard is unchanged (see its `PATCHES.md`). | MIT (`smithay-clipboard/LICENSE`) |
| `webrtc-sys/` | [`webrtc-sys`](https://crates.io/crates/webrtc-sys) 0.3.53 ([livekit/rust-sdks](https://github.com/livekit/rust-sdks), path `webrtc-sys/`) | Hardware H.264 above 720p30 (#764): its NVENC encoder took the H.264 level from the SDP offer (3.1, so NVENC refused 1080p60 and the share ran on OpenH264) and never set the profile; a "Prefer hardware" sender whose hardware encoder broke asked for it again and sent nothing. VAAPI on AMD and Intel (#857): a fixed level 4.1, garbage every 5 s (picture order count), CABAC under Constrained Baseline, the frame rate never given; render nodes tried with the default VA driver only; and the order in which a sender tries the hardware encoders, software last. Remote audio (#931): after the factory's last peer connection closed, its audio device was never initialised again, so no remote voice was heard until a restart. | Apache-2.0 (`webrtc-sys/LICENSE`) |

## What a vendored crate is made of

- The package's files exactly as published (the `.crate` archive from crates.io, its checksum
  the one `Cargo.lock` had). The first commit that adds a crate here adds only those files, so
  the history shows the patch as its own diff.
- `PATCHES.md`: every change against the published package, with the upstream file and line it
  touches and why.
- Changes to its `Cargo.toml` that make its unit tests build on their own (listed in
  `PATCHES.md`): no integration-test or example targets and only the dev-dependencies its unit
  tests use, no doctests (upstream's `ignore`d examples do not compile), and `[lints]` that
  keep upstream's code as published without warnings.
- A `rustfmt.toml` with upstream's formatting, so `cargo fmt --all` leaves its sources alone.
- Its licence file (`LICENSE`). The `livekit` and `webrtc-sys` packages do not ship one; the
  file is the Apache License 2.0 text, the licence their manifests declare and the upstream
  repository carries. `image-webp` ships its two (`LICENSE-MIT`, `LICENSE-APACHE`), kept as
  published; `smithay-clipboard` ships its `LICENSE` (MIT), kept as published.

`rusty_ffmpeg` is a plain dependency (through `rsmpeg`) of `flaxative-media-playback` with no TLS
or optional features to lock, but follows the same layout. It ships no `rustfmt.toml`;
`cargo fmt --all` does not reach it (it is not a member). Its patches are covered by
`flaxative-media-playback`'s build and tests, not by `vendored-tests` (its `PATCHES.md` says
why). Its `LICENSE` is the published one.

A vendored crate is **not** a workspace member: the workspace `Cargo.toml` lists it under `exclude`. Cargo
locks every optional feature of a member, and `livekit`'s TLS features (`native-tls`,
`native-tls-vendored`, `rustls-tls-webpki-roots`) would add openssl, native-tls and
webpki-roots (CDLA-Permissive-2.0, which `deny.toml` does not allow) to `Cargo.lock`. Through
`[patch.crates-io]` only the features the workspace enables are locked. `cargo xtask ci` runs
its unit tests, the patch's among them, on both runners as their own step (`vendored-tests`):
`cargo test --lib --manifest-path third_party/<crate>/Cargo.toml` for `cosmic-text`, `cpal`
(with `--features pipewire`), `image-webp`, `livekit`, `smithay-clipboard` and `webrtc-sys` (`VENDORED_CRATES`), with the workspace's `Cargo.lock`
copied over the package's published one for the run (same versions as the client; the
published file is put back afterwards). Clippy (`--workspace`) does not lint it.

## Upgrading, or re-applying a patch

1. Check whether the new upstream release already does what `PATCHES.md` describes (the stereo
   patch is a candidate for upstream). If it does, delete the directory, the
   `[patch.crates-io]` entry, the `exclude` entry and its line in `VENDORED_CRATES`
   (`xtask/src/main.rs`), and bump the workspace dependency.
2. Otherwise download the new `.crate` (`cargo download`, or `cargo fetch` and take it from
   `~/.cargo/registry/cache`), check it against the checksum crates.io publishes, and replace the
   directory's published files with its contents in a commit of their own.
3. Re-apply each change of `PATCHES.md` by hand (the line numbers name the published version),
   then the `Cargo.toml` changes, `rustfmt.toml` and `LICENSE`, and update `PATCHES.md`.
4. Bump the workspace dependency to the same version, run `FLUXER_SCREENSHOT_TESTS=1
   FLUXER_LIVEKIT_TESTS=1 cargo xtask ci`: the patch's unit tests and
   `screen_share_audio_arrives_in_stereo` in `crates/flaxative-voice/tests/livekit_interop.rs` say
   whether it still works. For `image-webp` (a dependency of `image`, not of the workspace:
   keep the version `image` asks for, and `flaxative-platform`'s direct dependency with it), its
   `src/fluxer_tests.rs` and `flaxative-platform`'s `decode_peak_alloc.rs`, `decode_fuzz_alloc.rs`,
   `webp_shapes.rs` and `webp_decode_bounds.rs` say it. `fluxer_tests.rs` compares the honest
   corpus (`fixtures/media/webp/honest`) with pixel digests recorded from the published crate:
   record them again from the new published version with `cargo run --offline --manifest-path
   tools/webp-published-digests/Cargo.toml -- fixtures/media/webp/honest >
   fixtures/media/webp/honest/digests.txt` (bump the version there too), and a digest that
   changes is a pixel the new version decodes differently.
   For `iced_widget` (a dependency of iced, not of the workspace: keep the version iced asks
   for), `flaxative-ui`'s `pc_clipboard_keys.rs` and the `pc_clipboard_keys` test of `composer.rs`
   say it; a release whose text input and `Binding::from_key_press` take Shift+Insert,
   Ctrl+Insert and Shift+Delete makes the patch unnecessary.
   For `cosmic-text` (a dependency of iced, not of the workspace: keep the version iced
   asks for), its `src/fluxer_tests.rs` and `flaxative-ui`'s `bidi_paragraph_text.rs` say it;
   a release that no longer asserts in `ShapeLine::build` makes the patch unnecessary.
   For `smithay-clipboard` (a dependency of `clipboard_wayland`, under iced's `window_clipboard`,
   not of the workspace: keep the version it asks for, and `flaxative-platform`'s direct
   dependency with it), its `src/dnd.rs` tests and `flaxative-platform`'s `file_drop` tests say
   it, and the opt-in `tests/wayland_file_drop.rs` in a private headless sway (crate README,
   "File drop") drives a real drop. A release that hands drops to the application on the
   clipboard's own device (or an iced whose winit takes Wayland drops on the same device) makes
   the patch unnecessary.

# Flaxative

A native Rust desktop client (Linux, Windows) for [Fluxer](https://github.com/fluxerapp/fluxer) instances, built with iced and wgpu
to replace the Electron app. It clones the Electron app's look and behaviour rather than
reinterpreting it. It has no default instance: on a first start the instance field is empty,
nothing is sent anywhere until you type the address of your instance (for example
`https://your-instance.example`), and accounts you already have keep theirs.

Status: in daily use, released as nightly builds (see Install). The work is split into
sub-projects (`docs/superpowers/specs/2026-11-11-fluxer-native-program-overview.md`); how
close each area is to the Electron app is recorded feature by feature in `docs/parity/`, and
what the owner still has to check by hand on real hardware in `docs/acceptance/` (most of
those records are still open). What changed, release by release, is `CHANGELOG.md`, which the
client also shows under Settings → Advanced → Updates ("What's new").

## What it does

- **Signing in:** password and TOTP, "Sign in with your browser" (for a passkey or any second
  factor the client does not handle itself), creating an account (including an admin's
  registration link on a closed instance), "Forgot your password?" with the recovery kit or
  an emailed reset link.
- **Several instances and accounts** in one window, all signed in at once: the server list
  is grouped per account, accounts are added, removed and reordered in Settings → Accounts,
  notifications, the badge and the tray cover every account, and there is one call for the
  whole client (`docs/parity/multi-instance.md` lists where this deliberately differs from
  the Electron app, which has one account per window).
- **Text chat:** communities, channels, DMs and group DMs, Markdown (the same parser the
  server and web app run), the rich composer, attachments and uploads, pictures, video and
  audio playback (bundled FFmpeg), text file previews, reactions, custom emoji, stickers and
  GIFs, embeds, voice messages (recording and playing), replies, threads and forums, search, pins, the inbox, unread and mention
  badges, text selection and copy, and the context menus, quick switcher and keybinds of the
  original.
- **Voice:** joining voice channels and DM calls (LiveKit), mute, deafen, push-to-talk and
  voice activity, per-user volume, speaking indicators, the soundboard and entrance sounds
  (with a trimmer), the channel's bitrate applied to your microphone (at join and live when
  it changes), a stereo microphone in channels of 64 kbps or more, the server's AFK move
  after its idle timeout, and, with Move Members, dragging someone onto another voice channel
  to move them.
- **Video:** screen sharing with its sound (screens, windows and applications; AV1 by default
  when the GPU encodes it; codec and encoder can be chosen under Advanced → Media), the
  camera, capture cards as a stream source, watching streams and cameras in the call grid
  and the focus view.
- **In-game overlay:** who is in your voice channel and who is talking, drawn click-through
  over games on Linux (Wayland layer-shell, X11) and Windows (a layered window; not over
  exclusive fullscreen), with its own settings and a "Toggle voice overlay" shortcut. A
  Flaxative addition; it is not shown on GNOME (#1064).
- **Game activity:** "Playing <game>" detected from process facts only (Steam on Linux and
  Windows, games added by hand), off by default, with game covers and icons in the member
  list, profiles and voice rows, and "Stream <game>" in one step. It reaches other people
  only through a server that advertises it.
- **Member cosmetics, name banners and community tags:** a banner behind a member's row and a
  font for their name (per community, or "Use in all communities"), personal and flag
  banners, and community tags beside names, with their community settings. These are
  features of the owner's server fork: on a server that does not advertise them the client
  shows nothing and sends nothing.
- **Server administration:** community settings (overview, icon and banner with cropping,
  roles, members, moderation, bans, invites, banners, tag), channel settings and permission
  overrides, reordering, and creating a community from scratch or from a Discord server
  template link, and the soundboard tab. The emoji and sticker tabs are not built yet
  (`docs/parity/serveradmin.md`).
- **Settings:** the user settings of the original, searchable: profile (avatar, banner,
  badges, local time, username), account and security (password, recovery kit, two-factor
  authentication, devices, authorized apps), privacy, the light theme and the five base
  themes, Comfy and Dense, font size and zoom, accessibility, notifications, keybinds, voice
  and video, streaming privacy. The full list with each row's status is
  `docs/parity/settings.toml` and `docs/parity/usersettings.md`.
- **Desktop shell:** its own title bar, tray icon and menu, autostart, desktop notifications
  and the taskbar badge, global shortcuts (also on Wayland through the desktop's global
  shortcuts portal), single instance with `fluxer://` and `flaxative://` links, keeping the
  screen awake while you share or watch, and the local status API for companion apps (stream
  decks, overlays) on `127.0.0.1:21863`.
- **Updates:** two channels, chosen under Settings → Advanced → Updates. **Nightly** gets every
  build that passes CI; **Stable** gets only releases promoted to it by hand. Updates
  download in the background and install when you quit (the switch "Install updates
  automatically when quitting", on by default), or at once from the header's update button.
  The AppImage replaces itself when its folder is writable; on Windows the installer's
  Velopack updater applies them.
- **Read aloud:** "Speak message" in the message menu, `/tts` (heard from every channel you
  have not muted, queued one after another, with an opt-out), narration, and the Accessibility
  and Notifications text-to-speech settings. English accounts get a natural neural voice
  (Kokoro-82M, downloaded once on first use, run on the CPU with two threads); other languages,
  and English until the model is ready, get the system voice (eSpeak NG on Linux, the Windows
  voices on Windows).

Pop-out windows, interface languages and theme files are later sub-projects of the program
overview.

## Install

Releases are published on the Forgejo repository,
`https://git.forked.io/charles/fluxer-native/releases`, as `native-<version>` (version
`YYYY.MMDD.N`), each with these files and its "What's new":

- **Linux:** `Flaxative-<version>-linux-x86_64.AppImage`. `chmod +x` it and run it.
  It needs glibc 2.35 or newer, PipeWire 0.3.53 or newer (Ubuntu 24.04+, Debian 12+, Fedora 36+,
  Arch; not stock Ubuntu 22.04 or Linux Mint 21, whose PipeWire is 0.3.48) and these libraries,
  which it does not bundle (`AppRun` names any that is missing and the package to install). It
  bundles FFmpeg (video playback; LGPL, see Licences below) under `usr/lib/flaxative`:

  | Library | Debian 12 | Ubuntu 24.04+ | Fedora | Arch |
  |---|---|---|---|---|
  | ALSA's `libasound.so.2` (voice audio; PipeWire and PulseAudio serve it) | `libasound2` | `libasound2t64` | `alsa-lib` | `alsa-lib` |
  | PipeWire's `libpipewire-0.3.so.0` (screen share audio) | `libpipewire-0.3-0` | `libpipewire-0.3-0t64` | `pipewire-libs` | `libpipewire` |
  | GLib's `libglib-2.0.so.0`, `libgobject-2.0.so.0`, `libgio-2.0.so.0` (screen capture) | `libglib2.0-0` | `libglib2.0-0t64` | `glib2` | `glib2` |
  | libva's `libva.so.2` (FFmpeg's VAAPI video decoding) | `libva2` | `libva2` | `libva` | `libva` |
  | libva's `libva-drm.so.2` | `libva-drm2` | `libva-drm2` | `libva` | `libva` |

  It also needs a Vulkan driver, Wayland or X11, and for notifications and the stored login
  a session D-Bus with a notification service and a Secret Service (KWallet, GNOME
  Keyring). Screen sharing on Wayland goes through the ScreenCast portal:
  `xdg-desktop-portal` and the backend of the desktop (`-gnome`, `-kde`, `-wlr`,
  `-hyprland`), which desktops install with PipeWire. Hardware H.264 encoding and hardware
  video decoding use the GPU's VAAPI driver when there is one; without it shares are encoded
  and videos decoded in software. Without FUSE, run it with `APPIMAGE_EXTRACT_AND_RUN=1`.
  `docs/guides/graphics.md` covers the picture sizes and formats for avatars, banners,
  emoji and the rest.
- **Windows:** `Flaxative-<version>-win-x64-Setup.exe`, an installer (see "Installing on
  Windows" below). No Visual C++ redistributable needed (Windows 10 or newer): the runtime
  DLLs the natural voice needs ship with it.
- `SHA256SUMS` for both (`sha256sum --check SHA256SUMS`), and the update manifest
  `latest.json` the client reads.

Every build that passes CI on a release branch is published (a prerelease for an integration
branch) and offered to the **nightly** channel. The **stable** channel moves only when a
published release is promoted to it by hand (`.forgejo/workflows/promote-stable.yaml`); it is
never rebuilt for that. Clients never downgrade.

### Installing on Windows

Run `Flaxative-<version>-win-x64-Setup.exe`. It installs for the current user only, without
administrator rights, into `%LocalAppData%\Flaxative\` (the program and its FFmpeg DLLs are in
`current\`), adds Flaxative to the Start menu and the Desktop (both shortcuts carry the
AppUserModelID `Forked.Flaxative`, under which its notifications show) and an entry under
Settings → Apps → Installed apps that uninstalls it. Settings, the message cache and the login live outside that folder,
so uninstalling or updating keeps them. There is no portable package: the installer is
built with [Velopack](https://velopack.io) (`cargo xtask package --target windows`), which
also writes the full `.nupkg` and the `releases.<channel>.json` its updater reads. A silent install
for scripts: `Setup.exe --silent`; uninstall: `%LocalAppData%\Flaxative\Update.exe --uninstall
--silent`. To see what the installer registered (the shortcuts' targets and
AppUserModelIDs, the uninstall entry, the autostart value, who handles `flaxative://` and
`fluxer://`), run `powershell -NoProfile -ExecutionPolicy Bypass -File
packaging\windows\check-install.ps1`; it changes nothing and exits non-zero when a shortcut
carries another AppUserModelID (`-RequireShortcuts` also fails on a missing one,
`-ShortcutFile <file.lnk>` checks one shortcut, e.g. one pinned to the task bar).

### Where it keeps its data

The client stores its settings in the platform's configuration directory
(`~/.config/flaxative/settings.toml` on Linux), a message cache in the cache directory,
logs in the state directory and each account's session token in the OS keyring, never in a
file. On its first start after the rename it moves the folders and the keyring entry of the
old name (`fluxer-native`) to the new ones, so settings and the login are kept; on Linux
`~/.config/fluxer-native` stays as a link to the new config folder for companion apps.
`flaxative --debug-info` prints the version, the GPU adapters it found, the screen and
stream-audio capture backends, the video codecs this build encodes (and which in hardware)
and decodes, and every path it uses.

## Run

```sh
flaxative                                # the login screen asks for an instance
flaxative --instance https://your-instance.example # or FLUXER_INSTANCE=…
FLUXER_LOG=fluxer_gateway=debug,info flaxative
flaxative --debug-info
flaxative --time-startup                 # how long the start took
```

All options, environment variables, logging and `--record` are described in
`apps/fluxer/README.md`.

## Build from source

Rust 1.98.1 (pinned in `rust-toolchain.toml`; `rustup` installs it on first use). On
Debian or Ubuntu the build needs:

```sh
sudo apt-get install build-essential pkg-config curl git file libssl-dev libdbus-1-dev \
  libwayland-dev libxkbcommon-dev libvulkan-dev libasound2-dev libpipewire-0.3-dev \
  libfontconfig1-dev libglib2.0-dev libva-dev
```

The LiveKit SDK's `webrtc-sys` compiles its C++ glue with clang 21 or newer (GCC is
refused): set `CXX=clang++-21`. CI builds on Ubuntu 22.04 (the glibc 2.35 baseline) with
clang from apt.llvm.org and PipeWire headers newer than the stock ones;
`tools/ci/linux-packages.sh` is the exact recipe.

On Windows: the MSVC toolchain and the Windows SDK (its `rc.exe` embeds the icon); for
`cargo xtask package` also the .NET 8 SDK with `DOTNET_ROOT` set (the pinned Velopack `vpk`
is a .NET tool, installed by xtask into the target directory) and a release `--version`.

```sh
cargo run -p fluxer                     # the client
cargo run -p fluxer -- --devserver      # against recorded fixtures: no account, no network
cargo xtask ci                          # what CI runs (see Testing)
cargo xtask package --target linux      # dist/Flaxative-<version>-linux-x86_64.AppImage
cargo xtask package --target windows --version 2026.1113.1  # dist/Flaxative-…-win-x64-Setup.exe
cargo xtask ffmpeg fetch                # the pinned LGPL FFmpeg (ci and package do it too)
```

`--devserver` logs in as a demo user on an in-process fixture server and touches neither
your settings, your keyring nor your cache; it is how every task is developed and tested.
`--devserver <scenario>` plays another scenario of `fixtures/scenarios/` (`voice` for voice
channels with a fake room, `multi` for two instances at once); the `registration` ones
(`registration`, `registration_refused`, `registration_under_age`, `registration_closed`,
`registration_approval`) and the `forgot_password` ones (`forgot_password`,
`forgot_password_expired`, `forgot_password_email`) start at the login screen instead.
The other `xtask` commands (`gen-theme`, `vendor-spec`, `extract-parity`, `parity-check`,
`check-manifest`) are described in `xtask/README.md`.

### FFmpeg

Video playback links a pinned LGPL build of FFmpeg 8.0 with dav1d (`tools/ffmpeg/`:
`ffmpeg.lock` holds the versions, the build revision and the checksums,
`configure-flags.txt` the configuration, `build.sh` the recipe; `tools/ffmpeg/README.md`
explains them). The current archives are revision 2, which adds libavdevice (with no device
in it) and carries no paths of the build machine. Nobody builds FFmpeg to build the client:
`cargo xtask ffmpeg fetch` downloads the prebuilt archive for the host from the Forgejo
release `ffmpeg-<version>-r<revision>` into the target directory and checks its SHA-256 and
its licence, and `eval "$(cargo xtask ffmpeg env)"` (PowerShell: `cargo xtask ffmpeg env |
Invoke-Expression`) sets what the Rust build and the tests need. `cargo xtask ci` and
`cargo xtask package` do both themselves. Without network access to the release,
`cargo xtask ffmpeg build` builds the archive from source (needs `nasm`, `meson`, `ninja`,
`patchelf`, `libva-dev`; `mingw-w64` and `llvm` for `--target windows`).

### Hardware video encoding

Screen sharing encodes in software (libvpx, libaom, OpenH264) everywhere. On Windows the
H.264 hardware encoder is MediaFoundation's, per GPU (`crates/fluxer-mf`). On Linux x86-64 a
build can also encode on the GPU; whether it does is decided when `webrtc-sys` is built, and
checked again at run time:

- **VAAPI** (Intel, AMD; H.264): compiled in when `pkg-config` finds libva's headers
  (`libva-dev` above; `libva` on Fedora and Arch). CI and the release packages have it. The
  SDK loads `libva.so.2` and `libva-drm.so.2` only when the client looks for an encoder; the
  bundled FFmpeg links them, which is why the package declares them (Install, above). At run
  time every render node (`/dev/dri/renderD128` …) is tried with the default driver, then with
  the driver of its kernel driver (`amdgpu`: radeonsi; `i915`/`xe`: iHD, then i965), so a
  `LIBVA_DRIVER_NAME` meant for another GPU (such as `nvidia`, which only decodes) does not
  hide an AMD or Intel encoder (#857). Measured on an AMD Radeon 610M (radeonsi) at 1280×720
  to 2560×1440 at 60 fps; Intel is untested. Without libva at build time the build log says
  `libva not found; building without hardware accelerated video codecs`.
- **NVENC** (NVIDIA; H.264, H.265, AV1, plus NVDEC decoding): compiled in only when the
  CUDA toolkit's `cuda.h` is found, in `$CUDA_HOME/include` (default `/usr/local/cuda`).
  CI's Linux job and the Linux release packages have it: they install NVIDIA's
  `cuda-cudart-dev-12-9` (headers only), so a release AppImage on an NVIDIA machine reports
  `hardware_encoders: ["nvenc", …]`. `libcuda`, `libnvidia-encode` and `libnvcuvid` come with
  the NVIDIA driver and are loaded at run time; without them the package runs as without
  NVENC. To build with it yourself, install the CUDA headers (the toolkit, or that package's
  `cuda.h`), then build in a clean target directory so that `webrtc-sys` runs its build script
  again:

  ```sh
  CUDA_HOME=/opt/cuda CARGO_TARGET_DIR=target-nvenc cargo xtask package --target linux
  ```

  The build log no longer says `cuda.h not found`. H.264 at 1280×720, 1920×1080 and
  2560×1440 at 60 fps was measured on an RTX 5090 (#764; `third_party/webrtc-sys/PATCHES.md`
  has the patch that lifted NVENC's 720p30 limit for H.264).
- **Which GPU** (#857): the client lists the GPUs (DRM cards, their kind as Vulkan reports
  it, and which one has the monitors), and a share tries the encoder of the GPU the display
  is on first, then the other GPUs' (discrete before integrated), then the software encoder;
  an encoder that cannot start or breaks mid-share gives way to the next. "Encoding GPU"
  (Advanced → Media → Configure, shown with two GPUs or more that encode) picks one GPU,
  tried alone before software. `flaxative --debug-info` prints the GPUs and the order
  (`encoder gpu:`, `encoder order:`), and each share logs it (`voice: screen share encoder
  order`). `FLUXER_ENCODER_GPU=<GPU id or render node>` picks a GPU like the setting does
  (a diagnostic).

The log line `voice: video codecs probed` names the hardware encoders found
(`hardware_encoders`), `voice: screen share published` the backend each share asked for, and
`voice: screen share encoder` the encoder that actually runs (`implementation`, and `hardware`
as WebRTC reports it), again whenever it changes. The "Encoder path" setting (auto, prefer
hardware, prefer software) chooses between hardware and software for each share. A hardware
encoder that cannot start falls back to the next one and, last, to the software one: with
"Prefer hardware" or a GPU picked under "Encoding GPU" the app says so once ("Hardware encoder
unavailable").

## Testing

`cargo xtask ci` runs exactly what CI runs, stopping at the first failure: the FFmpeg fetch,
`cargo fmt --check`, clippy with `-D warnings` (and a check that the Flaxative Preview build
compiles), `cargo deny`, the core isolation check (`fluxer-core` never depends on iced, wgpu,
winit, reqwest or tokio-tungstenite), the parity check, the workspace's tests (several test
binaries at a time; they include the `CHANGELOG.md` format check) and the vendored crates'
tests.
`xtask/README.md` lists every step. A failed test is retried once; one that passes on retry
is reported as flaky and does not fail the run, and known-flaky tests are quarantined in
`tools/ci/quarantine.toml`, each with its issue.

- **Screenshot tests** (`FLUXER_SCREENSHOT_TESTS=1`): `crates/fluxer-ui/tests/screenshots.rs`
  draws the screens offscreen with wgpu and compares them with the golden images in
  `fixtures/golden/` (Dark and Light), failing when more than 0.5 % of the pixels differ. The
  goldens are drawn on lavapipe, Mesa's software Vulkan driver, as on the CI runner, which has
  no GPU; redraw them on lavapipe too. `docs/screenshots/README.md` lists every test and the
  state it shows.
- **LiveKit interop** (`FLUXER_LIVEKIT_TESTS=1`): voice, screen share and camera against a
  real `livekit-server` (v1.12.0, fetched by `tools/livekit-test-server.sh`), which the step
  starts on loopback with free ports and a key pair of its own.
- **CI** (`.forgejo/workflows/ci.yaml`) runs `cargo xtask ci` on Linux (an Ubuntu 22.04
  container, with the screenshot and LiveKit tests) and on Windows for every push to an
  integration branch. On Windows the renderer tests (`fluxer-ui`'s integration tests) draw
  with wgpu's GL backend on Mesa's software OpenGL (llvmpipe, put next to the test binaries
  by `tools/ci/mesa-opengl.ps1`) and run only for the pushes that start a nightly release
  build (or a dispatch that asks for them); Linux runs them on every push.
- **Releases** (`.forgejo/workflows/release.yaml`): a green push to a release branch packages
  both targets, starts each package on a clean machine (the AppImage in a bare Ubuntu 24.04
  with only the declared libraries, the installer as a silent install and uninstall) and only
  then publishes. `tools/release/README.md` describes the manifest, the changelog and the
  feeds; `.forgejo/workflows/preview.yaml` builds the separate Flaxative Preview test build
  on demand.

## Licences

Flaxative is free software under the GNU Affero General Public License, version 3 or later
(`LICENSE`). It is formerly known as Fluxer Native, a name some paths and crates still carry.

Flaxative links the fork's Markdown parser (`fluxer_markdown_parser`, the same code the server
and the web app run), which is under the GNU AGPL version 3 or later like the rest of Fluxer;
that makes the client binary AGPL-3.0-or-later (`deny.toml`). Besides that, the packages ship
third-party libraries under their own licences:

- **FFmpeg** (https://ffmpeg.org), under the GNU LGPL version 2.1 or later, built without
  any GPL, nonfree or version 3 component (`tools/ffmpeg/configure-flags.txt`; the build
  refuses a configuration that enables one, and `cargo xtask ffmpeg fetch` refuses an archive
  whose `avutil_license()` is not LGPL v2.1+). The libraries are separate files a user may
  replace: `usr/lib/flaxative/` in the AppImage, the DLLs next to `flaxative.exe` on Windows.
  The licence text and a notice with the exact version, the configure line and the URL and
  SHA-256 of the source tarball (kept on the Forgejo release next to the built archives) are
  in `usr/share/doc/flaxative/licenses/ffmpeg/` (Windows: `licenses\ffmpeg\` in the install
  folder); the sources of both are `packaging/licenses/`.
- **dav1d** (AV1 decoding, linked into libavcodec), under its BSD 2-clause licence, in
  `licenses/dav1d/` next to FFmpeg's.
- The bundled assets (fonts, icons, flags, syntax definitions, default avatars, sounds) ship
  with their licence and provenance notices in the same licences folder.
- **eSpeak NG** (https://github.com/espeak-ng/espeak-ng, read aloud's phonemes and the Linux
  system voice), under the GNU GPL version 3 or later: `libespeak-ng.so.1` /
  `libespeak-ng.dll` and its data (`usr/share/flaxative/espeak-ng-data/`, Windows
  `espeak-ng-data\`), cross-built from source on Linux (`tools/espeak-ng`); the source tarball
  is attached to the Forgejo release next to the archives. Linking it makes the program as a
  whole GPL-3.0-or-later, compatible with the AGPL-3.0-or-later the rest is under. Notice and
  licence in `licenses/espeak-ng/`.
- **ONNX Runtime** (https://onnxruntime.ai, the natural voice's inference), Microsoft's CPU
  build under the MIT licence, mirrored unchanged (`tools/onnxruntime`): `libonnxruntime.so.1` /
  `onnxruntime.dll`, loaded only when the natural voice first speaks; `licenses/onnxruntime/`.
- **Microsoft Visual C++ runtime** (Windows only): `msvcp140.dll`, `msvcp140_1.dll`,
  `vcruntime140.dll` and `vcruntime140_1.dll`, which `onnxruntime.dll` needs, shipped
  unchanged next to `flaxative.exe` from Microsoft's Visual C++ 2015–2022 Redistributable
  (app-local redistribution; version and checksums in `tools/onnxruntime/onnxruntime.lock`);
  Microsoft's licence terms in `licenses\vc-runtime\LICENSE.txt`.
- **Kokoro-82M** (the natural voice's model and voices, `onnx-community/Kokoro-82M-v1.0-ONNX`),
  under Apache-2.0, downloaded at run time from Hugging Face on first use, not shipped. The
  text pipeline follows kokoro-js (Apache-2.0); `licenses/kokoro/NOTICE.txt`.

**Mesa** (MIT; `mesa-dist-win`) is used by the Windows CI job only, to draw the renderer
tests in software. It is not part of any package.

## Layout

| Path | What |
| --- | --- |
| `apps/fluxer` | the binary `flaxative`: effect runtime, configuration, logging |
| `crates/fluxer-proto` | wire types (REST models, gateway events), pure data |
| `crates/fluxer-api` | REST client |
| `crates/fluxer-gateway` | gateway state machine and WebSocket transport |
| `crates/fluxer-core` | application state and reducers; no I/O, no UI |
| `crates/fluxer-ui` | iced views and widgets, the theme, the overlay's renderer, the screenshot harness; no I/O |
| `crates/fluxer-platform` | OS adapters: paths, settings file, keyring, cache, images, notifications, tray, shortcuts, overlay windows, game detection, updates |
| `crates/fluxer-voice` | voice transport: one LiveKit room per call |
| `crates/fluxer-audio` | audio devices, the microphone's processing, the playback mixer, soundboard clips |
| `crates/fluxer-capture` | screen, window, stream audio and camera capture |
| `crates/fluxer-video` | video frames, conversions and the `FrameBus` that carries them to the views |
| `crates/fluxer-mf` | MediaFoundation's H.264 encoder on Windows |
| `crates/fluxer-media-playback` | video and audio playback with the bundled FFmpeg |
| `crates/fluxer-speech` | read aloud: eSpeak NG phonemes and system voice, the Kokoro session, the voice catalogue, WinRT voices |
| `crates/fluxer-emoji` | Unicode emoji data and the original client's emoji rules |
| `crates/fluxer-status-api` | the companion-apps status server (`127.0.0.1:21863`) |
| `crates/fluxer-devserver` | fixture server for development and tests |
| `xtask` | repository tasks (`cargo xtask ...`) |
| `third_party` | vendored and patched crates (`third_party/README.md`) |
| `packaging` | AppImage and Windows installer files, icons, licence notices |
| `tools` | FFmpeg recipe, CI and release scripts |
| `fixtures` | recorded REST and gateway data, scenarios, golden images |
| `docs` | specs and plans (`superpowers/`), parity lists, acceptance records, guides, screenshots |

Every crate has a `README.md` saying what it does, how to use it and what it depends on.

## Documents

- `docs/superpowers/specs/2026-11-11-fluxer-native-program-overview.md`: the sub-projects
  and their order; the other specs and the plans in `docs/superpowers/` describe each one.
- `docs/parity/README.md`: what each parity list covers and how it is checked.
- `docs/acceptance/`: the owner's checks per sub-project, and what is still open.
- `docs/guides/graphics.md`: sizes and formats of every picture you can upload.
- `docs/superpowers/specs/2026-11-13-fluxer-native-autoupdate-design.md` and
  `tools/release/README.md`: update channels, the manifest and the feeds.
- `CHANGELOG.md`: what changed for users, and how to write it.

Agents and contributors: read `CLAUDE.md` first.

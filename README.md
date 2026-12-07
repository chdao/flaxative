<div align="center">

<img src="packaging/logo/flaxative.svg" alt="Flaxative" width="112">

# Flaxative

**A native desktop client for [Fluxer](https://github.com/fluxerapp/fluxer).**
Written in Rust. No Electron, no browser engine.

[![License: AGPL-3.0-or-later](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue)](LICENSE)
![Linux](https://img.shields.io/badge/Linux-x86__64-informational?logo=linux&logoColor=white)
![Windows](https://img.shields.io/badge/Windows-10%2B-informational?logo=windows&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-1.98-orange?logo=rust)

[**Download**](https://github.com/chdao/flaxative/releases) ·
[What's new](CHANGELOG.md) ·
[Install guide](docs/guides/install.md) ·
[Build from source](docs/guides/building.md)

<img src="docs/screenshots/member-list-banner-activity.png" alt="Flaxative: a community with its channels, chat and member list" width="900">

</div>

Flaxative looks and behaves like the Fluxer app you know, but it is a native program drawn
on your GPU with [iced](https://iced.rs) and wgpu instead of a bundled web browser. It talks
to any Fluxer instance, and to **several instances at once**: add your accounts on different
servers and they all stay signed in, side by side in one window. On the first start you type
your instance's address, and nothing is sent anywhere before that.

It is in daily use and ships as nightly and stable builds that update themselves.

## Highlights

- **Everything you chat with:** communities, channels, DMs and group DMs, threads and forums,
  Markdown with code highlighting, replies, reactions, custom emoji, stickers, GIFs, embeds,
  pictures and video, voice messages, search, pins and the inbox.
- **Voice and video:** voice channels and DM calls, push-to-talk, per-user volume, the
  soundboard with entrance sounds, cameras, and screen sharing with sound (AV1 or H.264,
  encoded on your GPU when it can).
- **Name banners and fonts:** stand out in the member list with a banner behind your name
  and a font for it, per community or everywhere: the community's own banners, your personal
  banner (animated too) and flag banners, plus community tags beside names. Admins upload and
  moderate a community's banners. These come from the Fluxer server fork Flaxative grows
  with: on a server that does not offer them, nothing is shown or sent.
- **Several instances and accounts at once:** connect to as many Fluxer instances as you
  like, with one or more accounts on each, all live in one window: the server list is grouped
  per account, notifications, unread badges and the tray cover every account, and there is one
  call for the whole client.
- **In-game overlay:** see who is in your call and who is talking, drawn over your games on
  Linux (Wayland and X11) and Windows.
- **Game activity:** "Playing …" for running Steam games and the games you add, off until you
  turn it on.
- **Read aloud:** messages and `/tts` spoken by a natural neural voice (Kokoro), run entirely
  on your computer.
- **Runs your community:** community, channel and role settings, members, moderation, bans,
  invites, the soundboard, and creating a community from a template.
- **At home on your desktop:** its own title bar, tray icon, notifications and badge, global
  shortcuts (also on Wayland), `fluxer://` links, and a local status API for stream decks and
  overlays.

## A look around

### Chat

<table>
  <tr>
    <td><img src="docs/screenshots/code-block-highlighted.png" alt="Code blocks with syntax highlighting"></td>
    <td><img src="docs/screenshots/embed-youtube.png" alt="A link embed"></td>
  </tr>
  <tr>
    <td align="center">Markdown and highlighted code</td>
    <td align="center">Link embeds</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/attachments-mosaic-4.png" alt="A mosaic of pictures in a message"></td>
    <td><img src="docs/screenshots/forum-gallery.png" alt="A forum channel in gallery view"></td>
  </tr>
  <tr>
    <td align="center">Pictures, video and voice messages</td>
    <td align="center">Threads and forums</td>
  </tr>
</table>

### Voice, video and the soundboard

<table>
  <tr>
    <td><img src="docs/screenshots/call-grid-cameras.png" alt="A voice call with cameras on"></td>
    <td><img src="docs/screenshots/soundboard-popout.png" alt="The soundboard"></td>
  </tr>
  <tr>
    <td align="center">Calls with cameras and screen shares</td>
    <td align="center">The soundboard</td>
  </tr>
</table>

### Name banners and fonts

<p align="center">
  <img src="docs/readme/member-banners.png" alt="Member list rows with a community banner, a flag banner and a personal banner" width="820">
</p>

<table>
  <tr>
    <td width="50%"><img src="docs/readme/banner-picker.png" alt="Choosing a name banner and a name font"></td>
    <td width="50%"><img src="docs/screenshots/guild-settings-banners.png" alt="A community's banners in its settings"></td>
  </tr>
  <tr>
    <td align="center">Pick a banner and a font, for one community or all</td>
    <td align="center">Communities upload their own banners</td>
  </tr>
</table>

### People and communities

<table>
  <tr>
    <td><img src="docs/screenshots/profile-modal-overview.png" alt="A member's full profile"></td>
    <td><img src="docs/screenshots/activity-section-grouped.png" alt="Members grouped by the game they are playing"></td>
  </tr>
  <tr>
    <td align="center">Profiles, with voice and local time</td>
    <td align="center">Who is playing what</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/rail-three-accounts.png" alt="Three accounts side by side in the server list"></td>
    <td><img src="docs/screenshots/light-member-list-banner-activity.png" alt="The light theme"></td>
  </tr>
  <tr>
    <td align="center">Several instances and accounts in one window</td>
    <td align="center">Dark and light themes</td>
  </tr>
</table>

<sub>These pictures are drawn by the test suite from sample data (`docs/screenshots/`), so
they always show the current version.</sub>

## Install

Download the latest build from the
[releases page](https://github.com/chdao/flaxative/releases):

- **Linux:** `Flaxative-<version>-linux-x86_64.AppImage`. Make it executable
  (`chmod +x`) and run it. It needs glibc 2.35+ and PipeWire 0.3.53+ (Ubuntu 24.04, Debian
  12, Fedora 36, Arch or newer).
- **Windows 10 or newer:** `Flaxative-<version>-win-x64-Setup.exe`. It installs for your user,
  no administrator rights needed.

Flaxative updates itself. Choose **Nightly** (every build that passes the tests) or
**Stable** (builds promoted by hand) under Settings → Advanced → Updates.

The [install guide](docs/guides/install.md) lists the Linux libraries per distribution, the
Windows installer's details, where your data lives, and the command-line options.

## Build from source

```sh
cargo run -p flaxative                # the client
cargo run -p flaxative -- --devserver # against built-in sample data: no account, no network
cargo xtask ci                        # everything CI checks
```

You need Rust 1.98 (pinned, installed by rustup), clang 21+ and a few system libraries. The
[build guide](docs/guides/building.md) has the exact packages, the bundled FFmpeg, hardware
encoding, the test suites and a map of the repository.

## Contributing

Bug reports and ideas are welcome in the issues. The design notes are in `docs/`: one spec and
plan per area in `docs/superpowers/`, and how close each area is to the web app, feature by
feature, in `docs/parity/`. Read [`CLAUDE.md`](CLAUDE.md) for the project's conventions before
sending a change.

## Licence

Flaxative is free software under the
[GNU Affero General Public License, version 3 or later](LICENSE), like Fluxer itself, whose
Markdown parser it shares. It was formerly called Fluxer Native, a name some paths and crates
still carry. The packages bundle FFmpeg (LGPL), eSpeak NG (GPL), ONNX Runtime and other
components under their own licences: see [Licences](docs/guides/licences.md).

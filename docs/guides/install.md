# Installing and running Flaxative

What the packages need, where Flaxative keeps its data, and how to run it. Back to the [README](../../README.md).

## Packages

Releases are published on the Forgejo repository,
`https://git.forked.io/charles/fluxer-native/releases`, as `native-<version>` (version
`YYYY.MMDD.N`), each with these files and its "What's new":

- **Linux:** `Flaxative-<version>-linux-x86_64.AppImage`. `chmod +x` it and run it.
  It needs glibc 2.35 or newer, PipeWire 0.3.53 or newer (Ubuntu 24.04+, Debian 12+, Fedora 36+,
  Arch; not stock Ubuntu 22.04 or Linux Mint 21, whose PipeWire is 0.3.48) and these libraries,
  which it does not bundle (`AppRun` names any that is missing and the package to install). It
  bundles FFmpeg (video playback; LGPL, see [Licences](licences.md)) under `usr/lib/flaxative`:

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
`apps/flaxative/README.md`.

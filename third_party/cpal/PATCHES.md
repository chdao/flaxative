# Changes against `cpal` 0.18.2

The published package (`cpal-0.18.2.crate`, sha256
`6f02e8d0327b42d3e2e4ab2119af397344eb9fc54a34bf0ddeaa1277af8681f1`, the checksum `Cargo.lock`
pinned; upstream [RustAudio/cpal](https://github.com/RustAudio/cpal)) with the changes below.
Line numbers name the published files. See `../README.md` for how to upgrade.

## Build

- `Cargo.toml`: no example targets (`[[example]]` × 6) and no dev-dependencies (`anyhow`,
  `clap`, `hound`, `ringbuf`: only the examples use them), so the unit tests build on their
  own with the workspace's `Cargo.lock`; `doctest = false` under `[lib]` (the documentation's
  examples need a sound card or the removed dev-dependencies).
- `rustfmt.toml` and `LICENSE` (Apache-2.0) are as published.
- `.gitignore` is as published; it ignores `Cargo.lock`, which is tracked here anyway
  (`git add -f`) because `cargo xtask ci` swaps it for the workspace's while it tests.
- The unit tests run with `--features pipewire` (`VENDORED_CRATES` in `xtask/src/main.rs`):
  the PipeWire host, and the patch, are behind that feature.

## a. Virtual sources are sources (#344)

The PipeWire host (`src/host/pipewire/device.rs`, `init_devices`) bound and classified only
nodes of class `Audio/Sink`, `Audio/Source`, `Audio/Duplex`, their `/Internal` variants and
the two stream classes (`:866-878`, `:900-909`). A virtual source, `Audio/Source/Virtual`
(`pw-loopback`'s capture side, PulseAudio's `module-remap-source` and `module-virtual-source`,
a soundboard's virtual microphone such as `linuxsoundboard.virtual_mic`), was therefore never a
device: `Host::device_by_id("pipewire:<its node.name>")` found nothing and `flaxative-audio`,
which lists such nodes as inputs (audio devices spec §3.1), fell back to the default
microphone. Upstream master has the same gap.

- `src/host/pipewire/utils.rs:44`: `audio::SOURCE_VIRTUAL = "Audio/Source/Virtual"`.
- `src/host/pipewire/device.rs:729`: `role_of(media_class)`, the one mapping from a media
  class to the node's role (`None`: not a node cpal opens), with `SOURCE_VIRTUAL` a `Source`.
  The registry filter (`:866`) and the node's classification (`:900`) both call it, so they
  cannot disagree. A virtual source is opened as any source: an input stream with
  `target.object` set to its `object.serial`.
- Tests (`mod test`, `:1093`): `media_classes_map_to_roles` (the published mapping,
  unchanged) and `virtual_sources_are_sources`.

Also covered, with a PipeWire daemon, by `every_listed_pipewire_input_opens_as_itself` in
`crates/flaxative-audio/src/host_cpal.rs` (`FLUXER_AUDIO_DEVICE_TESTS=1`). A cpal release whose
PipeWire host enumerates `Audio/Source/Virtual` makes this patch unnecessary.

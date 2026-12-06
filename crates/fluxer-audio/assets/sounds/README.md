# Bundled chimes

The `.mp3` files here are the web app's sounds, copied unchanged (byte for byte) from
`fluxer_app/src/media/sounds/` in the Fluxer fork (AGPL-3.0-or-later, like the rest of the
fork), as named in its `features/notification/utils/SoundUtils.ts`. `src/chime.rs` compiles
them into the client and decodes each on first use.

Compared with the fork's files on 2026-12-01 (fork commit `652da9098`): all fifteen identical.
To refresh, copy the fork's file of the same name over the one here; a new sound also needs a
`Chime` variant in `src/chime.rs`.

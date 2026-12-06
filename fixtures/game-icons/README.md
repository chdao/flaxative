# Game icon fixtures

Made-up 32×32 game icons and a 128×128 cover picture for the devserver's `game_icons` and `game_icons_faults` scenarios
(game icons spec §8) and the screenshot tests: a coloured square with a white letter, never
Steam's art. The app ids that wear them are made up too (`crates/fluxer-devserver/src/game_icons.rs`).

| File | App | What |
|---|---|---|
| `q.webp` | 1000001 "Example Quest" | blue Q, 32×32 lossless WebP |
| `r.webp` | 1000002 "Example Racer" | red R, 32×32 |
| `race.webp` | 1000003 | green T, 32×32; served 2 s after its first request |
| `big.webp` | 1000004 | purple B, 32×32 in the extended container, padded past 128 KiB (refused) |
| `wide.webp` | 1000005 | amber W, 48×32 (refused: not square) |
| `not-webp.webp` | 1000006 | a PNG under a WebP name (refused) |
| `g.webp` | 1000009 "Example Glider" | teal G, 32×32; its cover (`d2b0f8e6a4c13579`) always answers 500 |
| `q-cover.webp` | 1000001 "Example Quest" | its cover picture (#1523): a large white Q on blue, darker towards the bottom, with a light diagonal band; 128×128 lossless WebP |

App 1000008 (relay in `game_icons_faults`) has no file: its icon's media path answers a `302`
off the media host, which a client must not follow.

Drawn by `fluxer_devserver::images::game_icon_fixture_files` (`game_icon_picture`). The files
are checked in so that no golden depends on the encoder; rewrite them with
`FLUXER_REGENERATE_FIXTURES=1 cargo test -p fluxer-devserver --test game_icons -- --ignored regenerate`.

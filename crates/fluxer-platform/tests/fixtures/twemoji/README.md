# Twemoji fixtures

Real Twemoji SVGs, as the static host serves them, for `tests/svg_guard.rs`: each must pass
`svg_guard::check` byte for byte and draw as before (#1531). Chosen for their variety: plain
shapes (`1f600`, `2764`), the largest file of the set, a flag (`1f1e8-1f1f6`), clip paths in
`<defs>` (`1f6dc`, `1fae8`), groups (`1f192`) and a ZWJ sequence
(`1f468-200d-1f469-200d-1f467-200d-1f466`).

Twemoji graphics are from https://github.com/jdecked/twemoji, as distributed by
`@twemoji/api@17.0.2`, licensed under Creative Commons Attribution 4.0 International
(CC-BY-4.0), copied in `LICENSE`. Test fixtures only; not shipped with the client.

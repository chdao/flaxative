# Fake releases for `xtask/tests/promote_stable.rs`

`PROMOTE_DRY_RUN=<dir> tools/release/promote-stable.sh <version>` reads the release
`native-<version>` from `<dir>/native-<version>/` instead of the Forgejo API: every plain file
there is an asset, `.draft` marks a draft, `.body` is the release body. The tests copy this
directory into a scratch directory first.

- `native-2026.1113.412/`: a published CI release, as `release.yaml` leaves it: `latest.json`
  (written by `tools/release/manifest.jq` from `../linux.asset.json` and `../windows.asset.json`,
  channel `nightly`), Velopack's `releases.nightly.json` (`../releases.nightly.json`) and the full
  package it names (`../../velopack/fake-full.nupkg`).
- `native-2026.1113.413/`: a draft.
- `native-2026.1113.411/`: a published release without `latest.json`.

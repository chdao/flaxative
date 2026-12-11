# Flaxative (fluxer-native) — agent contract

This repo is built by many agents working in parallel. Read this file fully before any change.

## What this is

A native Rust client (iced + wgpu) for Fluxer instances (built against the fork that runs
`fluxer.forked.io`, which is not a default: a fresh install asks for an instance, #1556),
replacing the Electron app. Design specs live in `docs/superpowers/specs/`; the program overview there
lists the sub-projects and their order. The server is never changed from this repo.

## Build and test

- `cargo xtask ci` runs exactly what CI runs (fmt check, clippy `-D warnings`, cargo deny,
  core isolation, parity check, tests; with `FLUXER_SCREENSHOT_TESTS=1`, as on the Linux
  runner, also the screenshot tests). A task is done only when it is green locally and on both the
  Linux and Windows runners. The Windows runner runs the renderer tests (`flaxative-ui`'s integration
  tests) for the nightly push only (`FLUXER_RENDERER_TESTS=0` otherwise, `.forgejo/workflows/ci.yaml`);
  Linux runs them on every push, and `cargo xtask ci` locally runs everything.
- A failed test is retried once by `ci` (only the tests that failed); one that passes on retry is
  listed at the end of its step as flaky and does not fail the run. Known-flaky tests are
  quarantined in `tools/ci/quarantine.toml` (binary, test, issue, date, reason): left out of the
  verdict, run on their own and reported in the log's last section. Never quarantine a test to
  get past a failure you have not understood (xtask/README.md, "Retries and quarantine").
- `cargo run -p flaxative -- --devserver` runs the app against recorded fixtures. No task needs
  credentials or the live instance; never put tokens in the repo or in fixtures.

## Crate rules (see Foundation spec §2)

- `fluxer-proto`: pure data. REST types are generated from the vendored OpenAPI document;
  gateway types are hand-written. Protocol changes start here, with a fixture, as their own task.
- `flaxative-core`: app state and reducers. Never imports `iced`, `wgpu`, `winit`, `reqwest`
  or `tokio-tungstenite`. No I/O. Everything testable with plain asserts.
- `flaxative-ui`: iced views and widgets. No I/O; emits `CoreEvent`s, renders `&App`.
  Two sanctioned exceptions. Remote images: `flaxative-ui` defines `images::ImageLoader`,
  `flaxative-platform::images::ImageCache` implements it, `apps/flaxative` injects it, and the UI calls
  it only through `iced::Task::perform` (`images::Images::request`), and cosmetics fonts through
  `ImageLoader::load_restricted` (`images::Images::request_restricted`, which also carries member
  banners and game icons and fetches only from the accounts' media hosts). Video frames: `flaxative-video`
  defines `FrameBus`, `apps/flaxative` owns it and publishes capture, remote and preview frames on
  it, and the UI reads it only in `widgets::video` (the widget's draw and
  `redraw_subscription`). Files, dialogs and clipboard images: `flaxative-ui` defines
  `files::{SoundFileReader, Dialogs, ClipboardImages, LocalFiles}`, `flaxative-platform`
  implements the first three (`files::SoundFiles`, `dialogs::RfdDialogs`,
  `clipboard::ArboardClipboard`) and `apps/flaxative`'s `desktop_rt::Desktop` the last (it names
  dropped files and pasted images as `FileRef`s), `apps/flaxative` injects them, and the UI calls them only through `iced::Task::perform`; they answer with
  paths and PNG bytes, which reach `flaxative-core` only as `FileRef`s (text goes through iced's
  own clipboard; `ClipboardImages::clear_text_if` only reads it back to clear a copied
  secret, #1469). The window: `flaxative-ui` defines `shell::{WindowHost, WindowRef}`, `apps/flaxative`
  injects a host (`Services::window_host`), and the UI calls it only from the window lifecycle:
  `opened` with the window's raw handles (through `window::run`) when the window opens, `closed`
  before it closes, so `flaxative-platform` can put the badge on the window and activate it.
  Spellcheck (i18n spec §8.5): `flaxative-ui` defines `spell::Speller`, `apps/flaxative`
  implements it over `flaxative-spell` and the dictionary store and injects it
  (`Services::speller`), and the UI calls it only through `iced::Task::perform`
  (`Shell::follow_spelling`); its futures parse and suggest off the UI thread, never while
  polled on the executor, and the draft's text it is given never leaves the machine.
  Images and frames are view data and stay out of `flaxative-core`. Do not add
  another I/O path to `flaxative-ui`.
- `fluxer-api` / `fluxer-gateway`: transport only; they do not interpret data.
- `flaxative-i18n`: the interface language (i18n spec §5). No I/O: `msg!`, `t`/`tc`, the
  original's 44 locales and their rules, the catalogues compiled from `locales/*.po` by
  `build.rs` and embedded. The language is process-wide and **only `apps/flaxative` sets it**
  (`set_language`); `flaxative-core` and `flaxative-ui` only read it, so their output depends on
  the store and the language. Tests use the thread-scoped `with_language`/`with_catalogue` and
  never set the process value. Constants hold English source text; whoever displays one calls
  `t`. Never store translated text in settings or drafts.
- `flaxative-spell`: the spellcheck engine (i18n spec §8.2). No I/O: `Dictionary` (`spellbook`
  over a Hunspell pair the caller has read and verified), `Checker`, `words`, `detect`, the
  original's table of 39 dictionaries and the bundled English one. Parsing and suggesting take
  up to a second: call them off the UI thread only (in `flaxative-ui`, through
  `spell::Speller`). No word or text it is given ever leaves the machine.
- Every crate has a `README.md` answering: what it does, how to use it, what it depends on.
  Update it when the answer changes.

## Working style

- One plan task = one crate-scoped branch in its own git worktree. If a task must touch two
  crates, it is serialised and says so in the plan.
- Interfaces first: for cross-crate work, land types/traits with stubs and tests before the
  dependent tasks start.
- Fixtures over live servers. Add a fixture when you add an event or endpoint.
- Look and feel: clone the Electron app, do not reinterpret it. Theme tokens come from
  `cargo xtask gen-theme`, not hand-picked colours. Attach side-by-side screenshots to UI PRs.
- Parity: `docs/parity/settings.toml` lists every setting of the original client; keep its
  status current. `cargo xtask parity-check` fails CI on missing entries.
- New dependencies only via a task that names them; `cargo deny` must stay green.
- Server data must never panic the client.
- Strings: a text shown to the user is marked with `msg!` and displayed through `t`;
  `cargo xtask i18n check` fails on an unmarked one in a migrated file. A literal that is not
  shown (a key, a protocol word, a font name) goes in `tools/i18n/not-text.toml` with a
  one-word reason (`tools/i18n/README.md`).

## Issue tracking (Forgejo)

All work is tracked as issues on `https://git.forked.io/charles/fluxer-native`. Use
`tools/fj.sh` (reads the API token from `~/.git-credentials`; never echoes it) for every call.

- Every plan task has an issue (label `task`, milestone = sub-project, title `Task N: <name>`),
  created before implementation starts. Reference it in the branch name (`task/N-short-name`),
  in every commit body (`Refs #<issue>`), and in the PR title (`Task N: … (#<issue>)`).
- Found a bug you are not fixing in the current task? Open an issue with label `bug`, steps to
  reproduce, and the commit you saw it on. Do not fix it silently in an unrelated PR.
- Reviewer findings go as comments on the task's PR; anything deferred becomes its own issue
  (label `follow-up`) linked from the PR before merge.
- Design questions that need Charles get label `question` and block the task until answered.
- Closing: an issue is closed once its fix is in a published nightly, with a comment naming that
  nightly's version (`Fixed in nightly 2026.1205.634 (994edf90c).`); merged but unpublished is not
  fixed yet. Close an issue otherwise only when it is invalid or not planned (say why).
- Labels: `task`, `bug`, `follow-up`, `question`, `ci`, `parity`, `good-first-task`.

## Git

- Commits end with a `Co-Authored-By:` line naming the model that wrote them
  (`Co-Authored-By: Claude <Model> <noreply@anthropic.com>`).
- PR descriptions end with `🤖 Generated with [Claude Code](https://claude.com/claude-code)`.
- Branch model (since 2026-11): `main` (stable releases; only Charles merges into it) ←
  `textchat` (every push runs CI and, when green, builds and publishes the nightly) ←
  `settings` (the integration branch work is merged into) ← one short-lived branch per issue
  (`fix-<issue>-<slug>`, `feat-<slug>`), created from `origin/settings`. Older lines
  (`foundation`, `camera`, `dailyuse`, `voice`, ...) are history; do not base work on them.
- Agents commit on their own branch only: no push, no merge, no PR, no CI dispatch. The session
  that launched them reviews the branch, runs the gate, merges it into `settings`
  (`--no-ff`), pushes `settings`, then merges `settings` into `textchat` and pushes that when no
  CI run whose result matters is in flight (a push to `textchat` cancels the running one).
  Delete the branch, its worktree and its target dir once merged.
- Worktrees: `git -C ~/src/fluxer-native worktree add ~/src/fluxer-native-wt/<name> -b <branch> origin/settings`.
  Use one target dir per worktree, `CARGO_TARGET_DIR=~/src/fluxer-native-target/<name>` (a shared
  one serves stale binaries built from other worktrees), with `CARGO_BUILD_JOBS=6`,
  `CARGO_INCREMENTAL=0` and no debuginfo, and delete it when the task is done.
- The gate before merging: `cargo xtask ci` (without `FLUXER_SCREENSHOT_TESTS`) plus
  `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` for code
  compiled on Windows. Screenshot goldens are drawn only on lavapipe in the CI image
  (`fluxer-native-shots:u2204` locally; `UPDATE_GOLDEN=1` to redraw), never on a desktop GPU; a
  changed golden also needs its copy in `docs/screenshots/<kebab-name>.png`. The screenshot step
  also compiles `ignore` doctests, so mark illustrative snippets as `text`.
- Remote is Charles's Forgejo (`git.forked.io`, SSH). Never print or commit tokens.

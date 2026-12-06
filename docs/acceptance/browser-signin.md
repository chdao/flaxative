# Sign in with your browser acceptance

An account whose second factor is a passkey (or a security key, SMS, single sign-on: anything the
web app can do and this client cannot) signs in through the system browser: the client starts a
hand-off on its instance, opens the instance's own web app on its sign-in page with a code, the
person signs in and approves there, and the client collects its session by polling (#1534; spec
`docs/superpowers/specs/2026-12-02-fluxer-native-browser-signin-design.md`; Charles,
2026-12-02: "yeah do the browser thing"). The parity row is `docs/parity/shell.md`, Links (42).

**Result: not accepted yet.** Built and tested without any live instance. Nothing here was tried
against fluxer.com or fluxer.forked.io: the protocol is read from the server's and the web app's
source (upstream code in Charles's fork, synced to 2026-11-20), and the devserver answers as that
source does.

- **Client:** branch `feat-browser-signin` of `charles/fluxer-native`, from `settings`.
- **Server:** no change. The routes are upstream's (`/auth/handoff/*`, `return_method` `code`).

## What the automated suite covers

Everything runs against `fluxer-devserver` (scenario `browser_signin`) and checked-in fixtures;
no test contacts a real instance and no test opens a browser (the runtime's `LinkOpener` is a
fake that plays the web app).

- The wire (`crates/fluxer-proto/tests/browser_signin.rs`, `models_roundtrip.rs`,
  `spec_contract.rs`): the three models against the vendored OpenAPI schemas; the code's shape as
  the server reads it; no secret in `Debug`.
- The transport (`crates/fluxer-api/tests/browser_signin.rs`): initiate without a body or a
  token; the status poll posts the secret to the normalised code; a code of another shape is never
  put into a path; cancel; a 404 instance.
- The flow (`crates/flaxative-core/tests/browser_signin.rs`): the browser sent to the instance's own
  web app with the code, the API origin and the prefill, never the secret; a completed answer signs
  in as a login does; declined, expired, the client's own 5-minute deadline (and the code
  withdrawn), cancel and logout (withdrawn), three failed polls then "Try again", a rate limit's
  wait, refusals, an instance without the routes, start failures; unusable answers (no poll
  secret, an odd secret or code, `deep_link`), unsound completed answers (no token, a bad token,
  no user, a user id that does not match); a late, replayed, unsolicited or other-code answer
  changes nothing; only an `https` web app for an `https` instance; nothing starts while another
  attempt runs; the passkey error at both sites; under `Client`, the hand-off is the account's
  that started it, another user becomes its own account, the same user brings the listed account
  to the front, and `fluxer://handoff?…` / `flaxative://handoff?…` links from outside are ignored.
- The screen (`crates/flaxative-ui/tests/login_view.rs`, `browser_signin_view.rs`, headless): the
  button under the form sends the action (with the typed instance and login), does nothing while a
  login is on its way; the passkey error names the button; the waiting card shows the code, the web
  address, "Open browser again", "Cancel", and "Try again" once stopped; every failure has its own
  text; the form scrolls rather than losing the button in the 480 px window.
- The runtime (`apps/flaxative/tests/browser_signin_runtime.rs`, devserver): the passkey login's
  error, then the browser opened on the devserver's own `/login`, approved by the "web app" with
  its own session, the app signed in, the token filed under the user in the keyring, and neither
  the token nor the poll secret in the whole log (trace level); a cancelled code can no longer be
  approved.
- The recording (`apps/flaxative/src/record.rs`): the poll secret, the token and the code in the
  routes' paths are redacted.
- The devserver (`crates/fluxer-devserver/tests/browser_signin.rs`): the hand-off both sides.
- Goldens: `login` and `light_login` (the button), `login_browser_waiting`,
  `light_login_browser_waiting`, `login_passkey_error`.

## Review fixes

An independent review found that the link told the browser discovery's API address while the
requests go to the instance, which let a hostile instance have a sign-in approved on another
instance. Now the browser is told the instance's own origin, discovery's API must be that
instance (or the official instance's aliases), and a web app elsewhere must be confirmed by its
own discovery (spec §7.1, tests `an_api_on_another_origin_than_the_requests_is_refused`,
`a_web_app_on_another_origin_must_name_this_instance`,
`the_official_instances_aliases_are_one_instance`). Also (spec §7.2): start answers tied to
their request, codes withdrawn when an account is dropped or at quit, no withdrawal of a used
code, recordings without the code, bounded and wrapped texts, one browser sign-in at a time.

## What is accepted when the user types https://fluxer.com

For the owner's live check (the re-review's table). The instance is `https://fluxer.com`; the
hand-off requests go to `https://fluxer.com/api/v1/auth/handoff/*` and the browser is told
`api=https://fluxer.com`.

| Discovery's `endpoints.api` origin | Result |
| --- | --- |
| `https://fluxer.com` | accepted |
| `https://web.fluxer.app` | accepted (stable alias) |
| `https://api.fluxer.app` | refused, `ForeignApi` |
| `https://fluxer.app` | refused, `ForeignApi` |
| `https://canary.fluxer.com`, `https://web.canary.fluxer.app` | refused, `ForeignApi` (other channel) |
| `http://…` (any) | refused, `ForeignApi` |
| another port (`https://fluxer.com:8443`) | refused, `ForeignApi` |

| Discovery's `endpoints.webapp` | Result |
| --- | --- |
| `https://fluxer.com` or `https://web.fluxer.app` | used at once |
| another `https` host | used only after that host's own discovery names `fluxer.com` or `web.fluxer.app` as its API; else `UnconfirmedWebApp` |
| `http`, credentials, another scheme | refused, `NoWebApp` |

If the live check gets `ForeignApi`, the discovery document names a host outside this table;
widening the alias list is Charles's call.

## Try it offline

`cargo run -p flaxative -- --devserver browser_signin`, then either "Sign in with your browser", or
log in as `passkey` / `demo` first to see the error. The browser opens the devserver's bare
`/login?handoff=1&code=…` page; its "Sign in" approves as the demo user and the app signs in on its
own within two seconds. (Run it on a machine where opening a browser is fine.)

## Charles's checklist (live, by a person)

1. On a machine with Flaxative from this branch, add an account on an instance where the account
   has a passkey as its second factor (the forum reporter's case: fluxer.com).
2. Log in with the password: the error says to use "Sign in with your browser".
3. Press it: the browser opens the instance's web app on its sign-in page; the app shows
   "Continue in your browser" and a code.
4. Sign in there (the passkey prompt is the browser's), check that the page shows the same code,
   press "Sign in": the app signs in by itself within two seconds.
5. Also try: "Cancel" in the app (the page then says the request expired), "Deny" in the browser
   (the app says it was cancelled in the browser), waiting 5 minutes (expired), the official
   Fluxer desktop app installed at the same time (it does not matter: nothing comes back through
   `fluxer://`).

Unverified until then: that fluxer.com runs a server with the poll secret (2026-09-02) and the
`return_method` field (2026-10-08); that its web app's approval page accepts a hand-off started by
another client (nothing in the source checks the client); how the approval page names this app
(the server parses the `Flaxative/<version>` user agent).

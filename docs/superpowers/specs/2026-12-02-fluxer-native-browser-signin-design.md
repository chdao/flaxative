# Sign in with your browser — design

Date: 2026-12-02. Tracking issue #1534 (a user on the official instance whose second factor is a
passkey cannot sign in: "Login failed: this account's second factor is not supported yet (the
instance offers: webauthn)"). Charles, 2026-12-02: "yeah do the browser thing": sign in through
the browser, and a clearer error text meanwhile. **[Charles]**

Decisions are marked as in the earlier specs: **[Charles]** binding, **[our call]** chosen here;
Charles may overrule the latter.

References are to Charles's fork of the server and the web/desktop app (`~/src/fluxer-tagcast`,
`origin/main` at `76f585427`, synced with upstream to 2026-11-20). Every file this design relies
on is upstream code (authored by the Fluxer maintainers, no commit of the fork touches them:
`git log origin/main -- <path>`), so the official instance runs the same protocol, provided it is
at least as new as 2026-10-08 (the `return_method` field) and 2026-09-02 (the poll secret). Older
servers are handled (§6).

## 1. How the original does it

There are two browser hand-offs in the original. Only the first one signs an app in.

### 1.1 Desktop hand-off ("Sign in with your browser")

Started by the **desktop app** (Electron), never by the browser:

1. `POST /auth/handoff/initiate` (no auth, no captcha; rate limit `auth:handoff:initiate`
   10/min per IP), body `{return_uri?}` or none. `return_uri` must match
   `^fluxer(-canary|-development)?://handoff$` (`packages/schema/src/domains/auth/AuthSchemas.ts:340-356`).
   Answer: `{code, expires_at, poll_secret, return_method}`; `code` is 12 characters from
   `ABCDEFGHJKMNPQRSTUVWXYZ23456789`, shown as `XXXXXX-XXXXXX`
   (`packages/schema/src/domains/auth/DesktopHandoffCode.ts`); `poll_secret` is 32 random bytes,
   base64url, stored hashed; the hand-off lives **5 minutes**; `return_method` is `deep_link`
   when a `return_uri` was given, else `code`
   (`fluxer_api/src/api/auth/services/DesktopHandoffService.ts:84-115`).
   The desktop sends a `return_uri` only when it is the system's default handler of `fluxer://`
   (`fluxer_desktop/src/main/IpcHandlers.ts:657`:
   `app.isDefaultProtocolClient(APP_PROTOCOL) ? 'fluxer://handoff' : null`).
2. The desktop opens the system browser on
   `{webapp}/login?handoff=1&code=<code>&api=<API origin>[&email|login=<typed identifier>]`
   (`fluxer_app/src/features/auth/flow/browser_handoff/useBrowserLoginHandoff.ts:105-124`).
3. The **browser** (the web app) signs the user in the ordinary way, so every second factor the
   web app supports works there, passkeys included, or lets them pick an account already signed
   in (`fluxer_app/src/features/auth/flow/AuthLoginLayout.tsx`, `DesktopHandoffAccountSelector`,
   `DesktopHandoffMfaStep`). It refuses an account of another instance than the `api` parameter
   names (`fluxer_app/src/features/auth/flow/auth_login_core/useDesktopHandoffFlow.ts:162-176`).
   It looks the code up (`GET /auth/handoff/{code}/info`: the initiating device's platform, OS
   and approximate location) and shows an approval page; with `return_method` `code` it shows the
   code and asks the user to check that the app shows the same
   (`fluxer_app/src/features/auth/flow/HandoffApprovalFlow.tsx:236-257`). "Sign in" calls
   `POST /auth/handoff/complete` with the browser's session token and
   `{code, user_id, return_method}`; the server creates a **new, separate session** for the app
   (`AuthSession.createAdditionalAuthSessionFromToken`, with the initiating request's IP and user
   agent) and stores its token under the code until the hand-off's 5 minutes are up. "Deny" calls
   `POST /auth/handoff/{code}/deny`.
4. The desktop **polls** `POST /auth/handoff/{code}/status` with `{poll_secret[, grant]}` every
   2 s (`useBrowserLoginHandoff.ts:33`, rate limit `auth:handoff:status` 60/min). Answers:
   `pending`, `denied`, `expired`, or `completed` with `{token, user_id, user}`; the token is
   handed out **once** (deleted on read) and only to the matching poll secret
   (`DesktopHandoffService.ts:228-270`). With `deep_link`, the browser also navigates to
   `fluxer://handoff?code=…&grant=…` (`return_url` of the complete answer); the token is then
   released only when the poll carries that one-time **grant** as well as the poll secret, so a
   deep link caught by another program is useless without the poll secret, and a forged one is
   ignored (`fluxer_desktop/src/main/BrowserHandoff.ts:214-237`, `acceptReturnLink`: only for a
   code it is waiting on, at most 4 grants).
5. `DELETE /auth/handoff/{code}` with `{poll_secret}` cancels (the desktop's "Cancel").
   After 3 poll errors in a row the desktop stops and offers "Try again"
   (`useBrowserLoginHandoff.ts:36`, `MAX_HANDOFF_POLL_ERRORS`).

Abuse limits (`DesktopHandoffService.ts`): 5 failed attempts (unknown code, wrong poll secret,
wrong grant) per IP per 15 minutes, then `429 HANDOFF_ATTEMPTS_EXCEEDED`; at most 3 info lookups
per code; a used code answers `HANDOFF_CODE_ALREADY_USED` to the IP that used it. The old `GET
/auth/handoff/{code}/status` without a secret never returns the token any more.

What the vendored OpenAPI document says (`crates/fluxer-proto/spec/openapi.json`): the same seven
routes (`initiate_handoff`, `get_handoff_info`, `complete_handoff`, `deny_handoff`,
`get_handoff_status`, `get_handoff_status_with_secret`, `cancel_handoff`) and schemas
`HandoffInitiateRequest`, `HandoffInitiateResponse`, `HandoffStatusRequest`,
`HandoffStatusResponse`, `HandoffCancelRequest`, `DesktopHandoffReturnMethod`, matching the
source above. No re-vendoring is needed.

### 1.2 Other hand-offs (not used)

- `POST /auth/origin-handoff` (`OriginHandoffController.ts`, `OriginHandoffService.ts`): moves
  the web app's encrypted local state from an old domain to a new one (the fluxer.app →
  fluxer.com move). Browser to browser; no session.
- `POST /auth/register/handoff` (`AccountEntryController.ts`, `AccountHandoff*`): a browser
  creates an account and hands it to an app with a nonce whose hash was sent first. Registration
  only, with an escalating captcha; not a sign-in of an existing account.

## 2. Approaches

| | Approach | Needs | Verdict |
| --- | --- | --- | --- |
| A | Desktop hand-off, **`code` return method**: initiate without `return_uri`, open the browser, poll with the poll secret | nothing registered; the user checks a code on the approval page | **picked** |
| B | Desktop hand-off, `deep_link` return method | `return_uri` = `fluxer://handoff` (the server accepts no other scheme): Flaxative would have to own `fluxer://`, which the official desktop app also claims | not now (§3, Q1) |
| C | Loopback redirect (`http://127.0.0.1:port/…`) | a server that redirects to the app; the server has no such route | impossible without a server change |
| D | Native passkeys (WebAuthn in the client) | platform authenticators per OS, and an origin the server's `auth.passkeys` allow-list accepts | much larger; a later sub-project (parity row "Add passkey", 20) |
| E | The user pastes a token or code from the browser into the app | no server route hands a session token to a page for copying | impossible without a server change |

**Pick: A.** **[our call]** It works against an unmodified official instance, needs no URL scheme
on the machine, cannot be hijacked by whichever program owns `fluxer://`, and covers every second
factor the web app supports (passkeys, security keys, SMS, SSO). It is exactly what the official
desktop app does when it is not the default `fluxer://` handler, and what its "Signing in on
another device?" path does (the user types the code instead of it arriving in the link).

## 3. The questions

**Q1. Can a third-party client complete this against an unmodified official instance?** Yes, by
the source: initiate needs no credential, client header, origin or captcha; the approval page is
the official web app's; the poll needs only the poll secret. Nothing checks which app polls. The
`code` method needs no URL scheme, so whether the official desktop app owns `fluxer://` on the
same machine does not matter: nothing comes back through a scheme. (Had we used the deep link,
both apps would claim `fluxer://`; on Linux the last `xdg-mime default` wins, on Windows the last
writer of `HKCU\Software\Classes\fluxer`; Flaxative today registers `fluxer://` only when nothing
else holds it, `crates/fluxer-platform/src/desktop_entry/linux.rs:71`. A link caught by the wrong
app would carry a grant useless to it, and our poll would never complete: the user would have to
cancel. Approach A avoids the question entirely.) **Unverified live**: no agent may contact
fluxer.com, so this rests on the source. What could differ there: an older server (§6 handles
404/405 and a missing poll secret), a stricter edge (none in the source), and the approval page
names the app as "the Fluxer app" with the client info the server parses from our
`Flaxative/<version>` user agent.

**Q2. Multi-account, multi-instance.** The hand-off lives in the `Session` of the account whose
login screen started it (the account being added, or a signed-out listed one), and every request
goes through that account's own API client, built on its instance (`account_link.rs`
`api_client`). Its status answers carry the code they asked about, and a session drops an answer
for another code or one that arrives in any other state. The instance cannot change during the
hand-off (`SetInstance` is ignored outside the logged-out state). The completed answer goes
through the client's `divert_login` like a password login: the same user signed in already on
that origin comes to the front, another user than a listed record's becomes a new account. The
browser is told the instance (`api` = the account's API origin), so the web app refuses an account
of another instance; a typed login is passed as the prefill (`login` or `email`, by
`features.account_identity`), so the web app warns when another account is chosen.

**Q3. Platforms.** Nothing to register: the browser is opened with the existing `Effect::OpenUrl`
(the runtime's `LinkOpener`: `SystemLinkOpener` in the application, a fake in tests), on Linux
(xdg-open through the `open` path already used for links) and Windows alike; the AppImage's and
the installer's desktop entry and registry keys are unchanged. No `.desktop` `MimeType` and no
registry key is added, and nothing is registered on any machine by this work.

**Q4. Security.**
- Only the account's own instance is asked, over its client (same origin rules as a password
  login). The browser is opened only on the web app the instance's own discovery names
  (`endpoints.webapp`), and only an `http`/`https` URL; when the instance is `https`, the web app
  must be `https` too, else the sign-in is refused before anything is sent.
- The hand-off is bound to the request: the poll secret never leaves the session (kept as a
  `SecretString`, sent only in the poll and cancel bodies to the instance) and is never in a URL,
  a log line or a `Debug` output; the code only goes into the URL path after it was checked
  against the server's code alphabet and length.
- One-time and expiry are the server's (token deleted on read, 5 minutes); the client also stops
  at 5 minutes on its own timer and cancels the hand-off on the server (`DELETE`) when the user
  cancels or it times out.
- Nothing arrives unprompted: no scheme, no loopback port. A `fluxer://handoff?…` or
  `flaxative://handoff?…` link from another program or a web page is refused by the link parser
  (a link with a host never routes, `shell/links.rs`) and changes nothing; a status answer is
  only taken in the waiting state and for the code being waited on.
- A completed answer is checked: a token of sane length and printable ASCII, a user, and
  `user_id` equal to the user's id; anything else ends the attempt with "unexpected answer".
- The token goes into the keyring exactly as after a password login; `ApiResult` and every new
  type print `<redacted>` for it; `--record` redacts `token`, `poll_secret` and `grant` members and
  the code in the hand-off routes' paths.
- Login CSRF (someone approving the code with their own account first): the window is the code's
  5 minutes, the code shows only on the user's screen, and the account the app signs in to is
  shown at once.

## 4. The client

### 4.1 Core (`fluxer-core`)

- `UserAction::BrowserSignIn(BrowserAction)`: `Start { login }` (the typed login, a prefill
  only), `OpenAgain`, `Retry`, `Cancel`. `Logout` also cancels.
- `Auth::Browser`: the hand-off is starting or waiting; `Session::browser` (`BrowserSignIn`) holds
  the code as shown, the web address to type it into, why polling stopped (`stalled`), and,
  privately, the poll secret, the timers and the request on its way.
- Flow: `Start` → discovery if the endpoints are unknown (`Auth::Discovering`, then on) →
  `ApiRequest::StartBrowserSignIn` → answer checked (code shape, poll secret present, web app
  URL) → `Effect::OpenUrl(web address)` and `Auth::Browser`, first poll in 2 s, deadline in
  5 minutes → `ApiRequest::PollBrowserSignIn` every 2 s → `completed`: the same `finish_login` as
  a password login.
- Failures: `denied` ("The sign-in was declined in your browser."), `expired` and the deadline
  ("The sign-in request expired before your browser approved it. Start again."), 404/405 on
  initiate or poll ("This instance does not offer browser sign-in."), a missing poll secret or a
  malformed answer ("The instance's answer to the browser sign-in was not understood."),
  `HANDOFF_ATTEMPTS_EXCEEDED`/429 with its wait, and any other refusal with the server's message:
  the login form with that error. Three failed polls in a row (no network, a 5xx) stop polling with
  "stalled" and a "Try again" that resumes the same code while it is valid.
- Second factor this client cannot answer (both sites in `session.rs`): instead of "not supported
  yet", `AuthError::SecondFactorUnsupported { methods }`, whose text says what to do: "This
  account's second factor is a passkey or security key, which this app cannot use here. Sign in
  with your browser instead: select “Sign in with your browser” below." The recovery pages (a
  recovery kit answered with such a second factor) say to finish in the web app.

### 4.2 Transport and proto

- `fluxer-proto`: `HandoffInitiateResponse`, `HandoffStatusRequest`, `HandoffStatusResponse`,
  `HandoffCancelRequest` (token redacted in `Debug`), fixtures, contract rows.
- `fluxer-api`: `initiate_handoff` (no body, no token), `handoff_status`, `cancel_handoff`; the
  code is percent-checked before it reaches a path, and a transport error loses its URL.
- `apps/fluxer`: the three requests are sent without a token, as a login is.

### 4.3 UI (`fluxer-ui`, login screen)

- Credentials: "Sign in with your browser" (a secondary button, the original's label,
  `AuthMessageDescriptors.ts:26`) under the form, enabled while the form is not busy.
- Waiting card ("Continue in your browser", `AuthLoginBrowserStep.tsx`): "Sign in to <instance> in
  your browser and approve this app. Check that the page shows this code:", the code in large
  monospace, "If no browser opened, go to <web address> and enter the code.", "Open browser
  again", "Cancel"; when stalled, the reason and "Try again". The status line says "Waiting for
  your browser…".

### 4.4 Devserver

`POST /api/v1/auth/handoff/initiate`, `POST /api/v1/auth/handoff/{code}/status`,
`DELETE /api/v1/auth/handoff/{code}`, and the browser's side: `POST /api/v1/auth/handoff/complete`
(with a session token) and `POST /api/v1/auth/handoff/{code}/deny`, answering as
`DesktopHandoffService.ts` does (5 minutes, one-time token, poll secret, code shape). The login
`passkey` / `demo` answers a second-factor challenge with only `webauthn`. A tiny `GET /login`
page lets a person approve by hand with `--devserver`; tests approve through the same REST call
the web app makes.

## 5. What needs Charles

- Whether to also implement the deep-link method (B) when Flaxative holds `fluxer://` (faster
  return, no code check). Not built: it needs the scheme the official app claims.
- A live check against fluxer.com by a person with a passkey account (no agent may do it).
- Native passkeys (D) remain sub-project 20.

## 6. Older or different servers

- `initiate` or `status` answering 404/405: "This instance does not offer browser sign-in."
- An `initiate` answer without `poll_secret` (servers before 2026-09-02): refused, nothing is
  opened: the token of such a server is readable by anyone who knows the code.
- `return_method` other than `code`: we never send `return_uri`, so a server that answers
  `deep_link` is not following its own contract; the answer is refused.

## 7. Review fixes (2026-12-02)

### 7.1 The hand-off is bound to the origin its requests go to

The web app binds a hand-off to an instance only by the `api` parameter of the link
(`useDesktopHandoffFlow.ts` `isSameInstanceOrigin`). The first version put discovery's
`endpoints.api` there, while the requests go to `{instance}/api/v1` (`fluxer-api`
`ApiClient::api_url`). An instance whose discovery names another instance's API and web app
could then hand the browser a code it started on that other instance, and collect the session
the user approves there. Now (**[our call]**, fail safe):

- `api=` is the instance's own origin, the origin every hand-off request is sent to. The
  requests are never sent to `endpoints.api`.
- Discovery's `endpoints.api` must be that origin, or an alias of the same official instance
  (below); otherwise nothing is sent and the form says why (`BrowserFailure::ForeignApi`). A
  self-hosted layout that serves its API on a separate host is therefore refused for browser
  sign-in, and the text says so. Password and code sign-in are unchanged for it.
- A web app on another origin than the instance's (and not an official alias) is used only after
  that origin's own discovery names this instance's API (`ApiRequest::ConfirmWebApp`, the rule a
  reset link's web app already follows, review of #1468 M2); otherwise
  `BrowserFailure::UnconfirmedWebApp`.
- The waiting card names the web app's host the browser actually opens.

**Official aliases** (`same_instance`): mirrored from `OFFICIAL_CLIENT_API_HOST_CHANNELS` in
`packages/instance_bootstrap/src/OfficialInstance.ts`: `fluxer.com` and `web.fluxer.app` are the
stable instance, `canary.fluxer.com` and `web.canary.fluxer.app` the canary; `https`, default
port only; never across channels.

**What fluxer.com's discovery returns, as far as the source shows.** `endpoints.api` is the
deployment's `Config.endpoints.apiClient` (`fluxer_api/src/api/instance/InstanceController.ts`),
which is configuration, not source. The official clients hard-code the stable API endpoint as
`https://web.fluxer.app/api` (`OFFICIAL_CLIENT_API_ENDPOINTS`) with the transport
`https://fluxer.com/api`, and the web app treats both hosts as one instance. So the likely
answers are `api` = `https://web.fluxer.app/api` (or `https://fluxer.com/api`) and `webapp` =
`https://web.fluxer.app` (or `https://fluxer.com`). With the instance typed as `fluxer.com` or
`web.fluxer.app`, every one of these combinations is accepted, and the browser is told
`api=https://fluxer.com` (or `https://web.fluxer.app`), which the web app's
`isSameInstanceOrigin` accepts for an account on either. **Open risks** (cannot be told from
source): if the deployment names `https://api.fluxer.app` (the OpenAPI document's server URL,
the admin's default) as its API, or the user typed `fluxer.app` / `api.fluxer.app` as the
instance, the sign-in is refused with the `ForeignApi` text. That fails safe; widening the
alias list is a one-line change once Charles can see the live discovery document.

### 7.2 Other review fixes

- **A start answer is tied to its request.** `StartBrowserSignIn { serial }` and
  `BrowserSignInStarted { serial, answer }`: only the answer of the attempt on its way is taken.
  An earlier attempt's answer (cancelled, then started again) is withdrawn (`DELETE`) when its
  request went to the session's current instance, and dropped untouched when it went to another
  instance, whose poll secret must not be sent elsewhere.
- **A waiting code is withdrawn when its account is dropped:** "Back" / giving up an account
  being added (also by another add, the tray, a notification, or a login that becomes another
  account), "Remove this account", and, best effort, quitting (the request goes out with the
  account's link during shutdown; otherwise the code dies after its 5 minutes).
- **No withdrawal for a used code:** when the session goes to another account (`divert_login`),
  the account that started the hand-off forgets it.
- **Recordings** lose the code of a hand-off answer as well as its path and secrets.
- **Server texts on the card are bounded** (`TEXT_MAX` 200 characters, hosts `HOST_MAX` 80) and
  break inside a long word.
- **One browser sign-in at a time across accounts** **[our call]**: once one account's start
  is accepted (its answer taken, the browser sent), any other account's is withdrawn, whether it
  waits, confirms its web app or still discovers its instance, and its form says "Cancelled: a
  browser sign-in was started on another account." A start that is refused or ignored withdraws
  nothing. The server allows 60 status polls a minute per address
  (`auth:handoff:status`); one poller at 2 s is 30 a minute, leaving room for the browser's own
  calls and other clients behind the same address. Scaling the interval by the number of waiting
  accounts would slow every one of them, and a person approves one sign-in at a time anyway.

### 7.3 Final round

- Discovery answers are read with a cap: a web app's confirmation (`web_app_api`) at 64 KiB, the
  instance's own discovery (`ApiClient::discover`, which had none: `reqwest`'s `bytes()` read any
  size) at 1 MiB, larger because the instance's document carries its branding and limits.
  Streaming; a larger answer is a decode error. No other request changes.
- The waiting card adds the device-code phishing cue under its first line: "Approve only on
  <host>. If the page is on another address, cancel."
- `UnconfirmedWebApp` says what an administrator needs: the web app's host must serve the
  instance's discovery document naming this instance's API.
- Alias tests pin the normalisation: upper case and an explicit `:443` are accepted, a trailing-dot
  host and an IDN look-alike are refused (the rule already held).

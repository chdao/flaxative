# Forgot password parity

Where the native client stands on "Forgot your password?" (#1350): every part of the
original's recovery screens and flows, numbered, in the Area column. The original is the web
app's `/recover` page (`app/auth/components/pages/RecoverAccountPage.tsx`: the recovery kit),
its `/reset` page (`ResetPasswordPage.tsx`: a reset link, `state/ResetPasswordTokenCheck.ts`),
its `/forgot` page (`ForgotPasswordPage.tsx`, `flow/ForgotPasswordForm.tsx`: the email
request), the sign-in form's link (`flow/AuthLoginLayout.tsx` `renderCredentialStep`,
`AuthMessageDescriptors.ts` `FORGOT_YOUR_PASSWORD_DESCRIPTOR`), the redirects between them
(`flow/AccountRecoveryRedirects.ts`) and the new kit's modal
(`components/modals/RecoveryKitModal.tsx`, reason `recovered`). The server is
`api/auth/AuthController.ts` (`recover_account`, `validate_reset_password_token`,
`reset_password`, `forgot_password`), `api/auth/AuthRecoveryKit.ts`, `api/auth/AuthPassword.ts`
and the admin's `create_admin_user_password_reset_link` (`api/admin/controllers/UserAdminController.ts`,
`services/AdminUserSecurityService.ts` `createPasswordResetLink`: `{app base URL}/reset#token=`
and 64 letters and digits, one use, one hour).

Status is one of:

- `done`: built; the last column names the native module (and its screenshot test, where
  there is one), and after "Partial:" what of the original is still missing, with its
  `follow-up` issue.
- `later (20)`: left for the parity remainder (sub-project 20), with its `follow-up` issue.
- `not planned`: will not be built here; the last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) checks this table as it checks the other
lists.

Fork paths (`app/` = `fluxer_app/src/features/`, `api/` = `fluxer_api/src/api/`) at a654f1286.
Native paths: `proto` = `crates/fluxer-proto/src/models/auth.rs`, `api` =
`crates/fluxer-api/src/auth.rs`, `core` = `crates/flaxative-core/src/recovery.rs`, `session.rs`
and `client/{accounts,links}.rs`, `ui` = `crates/flaxative-ui/src/screens/login/forgot.rs` (and
`login.rs` for the sign-in form's link, `settings/recovery_kit_modal.rs` for the kit card),
`devserver` = `crates/fluxer-devserver/src/recovery.rs`. Screenshots are the golden images of
`crates/flaxative-ui/tests/screenshots.rs` (dark and `light_*`).

## The flows

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Link (1) | "Forgot your password?" under the sign-in form's password (`.formLinks`): to `/recover` on a username instance, to `/forgot` on an email instance that sends email, none on one that does not | done | `ui` `login.rs` `credentials_step`; `login.png`, `add_account_screen.png`, `account_rejected_login.png`. Deviation: shown on every instance, also on an email instance that sends no email, whose admins hand out reset links (`RequireUsernameIdentityOrNoEmailDelivery`): the native client cannot receive a link the web app would open, so it offers the paste page there; and shown before the instance is known (the page follows discovery, as the registration form does) |
| Kit (2) | "Recover your account" and "Enter your username and the recovery key from your recovery kit, then choose a new password." | done | `ui` `kit_page`; `forgot_recover.png` |
| Kit (3) | Username, Recovery key (placeholder `XXXX-XXXX-…`, monospace, formatted on paste and on blur by `formatRecoveryKeyInput`), New password, Confirm new password | done | `core` `format_recovery_key_input`, `ui`; `forgot_recover.png`. Deviation: formatted on paste and on submit (iced has no blur) |
| Kit (4) | "Passwords do not match" under the confirmation on submit | done | `ui` `KIT_PASSWORDS_DO_NOT_MATCH`; `forgot_view.rs`. The change-password modal's length rule (8 to 256, the server's "String length must be between 8 and 256 characters.") is also checked before sending, as the issue asks |
| Kit (5) | "Reset password", full width; `POST /auth/recover` with the captcha | done | `api` `recover_account` (the login's ALTCHA path), `core` `RecoveryAction::SubmitKit`; devserver `forgot_password` |
| Kit (6) | "No recovery kit? Ask an admin of this instance for a password reset link." and "Back to sign-in" | done | `ui`; `forgot_recover.png` |
| Kit (7) | (none: the web app opens an admin's link at `/reset`) | done | New: "I have a reset link from an admin" between the hint and "Back to sign-in", to the link's page |
| Kit (8) | A wrong key, a used key, an unknown username: the server's "Invalid username or recovery key." on `recovery_key` (the same answer for each) | done | `core` `RecoveryRefused`, `ui`; `forgot_recover_error.png`; devserver `an_unknown_user_is_answered_as_a_wrong_key` |
| Kit (9) | A refused password (`PASSWORD_IS_TOO_COMMON`, a length) under New password; other errors (a rate limit, `USERNAME_SIGN_IN_ONLY`, a pending or rejected account) above the form (`resolveAuthBannerError`) | done | `ui` `model`, `error_box`; `forgot_view.rs`. A rate limit reads "You're being rate limited. Wait … before trying again." as the registration's |
| Kit (10) | A second factor: the MFA screen, then the new kit after the code | done | `core` (`kit_after_code`: the key works only once the code is accepted, `applyPendingRecovery`); the TOTP step of the sign-in; `recovery.rs` `a_second_factor_comes_first_then_the_new_key`. As the native sign-in: TOTP only; a passkey as the only second factor says to recover in the web app, then sign in here with "Sign in with your browser" (#1534, `RECOVERY_SECOND_FACTOR`). A code step refused for another reason than a wrong code (`INVALID_RECOVERY_KEY` when the kit changed meanwhile, `SESSION_TIMEOUT` for a deleted ticket) goes back to the form with the server's message and drops the held key (review of #1468, S5); the devserver applies a two-factor recovery only with the code, as the server does |
| Kit (11) | After success: signed in, then "Your recovery kit" with "Your password is reset. Your old recovery kit no longer works. Store this new one somewhere safe.", the key, the warning, Copy, the tick, Done | done | `ui` `kit_view` (the Account page's card, `recovery_kit_modal::card`); `forgot_new_key.png`. The key shows first and the account signs in on Done, as the issue asks; "Download PDF" and "Print" are not offered (the kit never becomes a file, Settings spec §13.1) Added: a copied key or codes are cleared from the clipboard after 60 seconds if it still holds them, said beside "Copy" (#1469). |
| Kit (12) | `/recover#username=…&key=…` (the printed kit's QR code) fills the form | not planned | the native client has no route for the web app's pages; the kit's key is typed or pasted |
| Link (13) | The reset link opens `/reset#token=…`; a missing token redirects | done | `core` `parse_reset_link`: only pasted on a login screen's link page, whose instance the person picked (a reset link handed to the client from outside, a second launch or the command line, is not opened: review of #1468, M2). Read strictly: `http(s)`, no user name, password or query, the path `/reset` (or the web app's path then `/reset`), the fragment exactly `token=` and 64 letters and digits. Accepted when its origin is the screen's instance's; an origin that only the instance's discovered web app is, only when it is no other account's instance and its own `/api/.well-known/fluxer` (asked without credentials, same-origin redirects only) names this instance's API (`ApiRequest::ConfirmWebApp`). Otherwise "This reset link is for another instance ({host}). Open it on that instance's sign-in screen."; anything else: "This isn't a password reset link. Paste the whole link." (new strings); neither is sent |
| Link (14) | "Set new password" with "Verifying your reset link…" while `GET /auth/reset/{token}` is on its way | done | `api` `validate_reset_token` (a token of another shape is not sent; a transport error loses its URL), `ui` |
| Link (15) | "Reset link invalid or expired": on a username instance "This reset link has expired or was already used. Ask an admin for a new one, or use your recovery kit." and "Use your recovery kit"; else "This reset link has expired. Reset links last 1 hour. Please request a new one." | done | `ui`; `forgot_link_invalid.png`; devserver `forgot_password_expired`. On an email instance "Request a new reset link" goes to the email page (#1461); "Back to sign-in" too |
| Link (16) | "Set new password", "Set your new password.", New password, Confirm new password ("The passwords don't match."), "Reset password", "Back to sign-in" | done | `ui`; `forgot_link_password.png` |
| Link (17) | `POST /auth/reset`: signed in; a second factor: the MFA screen; a used or expired token: the server's error | done | `core` `PasswordReset`, `RecoveryRefused` (`token` turns the page into Link (15)); devserver `the_reset_link_works_once`, `a_reset_link_of_a_two_factor_account_asks_for_the_code`. A reset whose second factor this client cannot answer (a security key) says the password was changed and to finish signing in in the web app or where the key works (review of #1468, N4) |
| Link (18) | (none: the link is the web app's address) | done | New: "Reset password", "Paste the password reset link an admin of this instance gave you.", "Reset link", "Continue"; `forgot_link.png` |
| Email (19) | `/forgot`: "Forgot your password?", "Enter your email address and we'll send you a link to reset your password.", Email, "Send reset link"; "Check your email"; "Return to sign-in" (`POST /auth/forgot`) | done | #1461: `api` `forgot_password` (the login's ALTCHA path), `core` `RecoveryAction::RequestEmail`, `Page::Email`, `ResetEmailSent`, `ui` `email_page`; `forgot_email.png`, `forgot_email_sent.png`; devserver `forgot.rs` (`forgot_password_email`: a refused domain, the per-address rate limit). As the original: any failure is "Failed to send reset link. Try again." under the field (a refused address shows the server's message there), the button spins, "Back to sign-in" and "Don't have an account? Register" under the form. New: "I have a reset link" under the form and once sent, to the link's page, whose "Request a new reset link" comes back (the web app opens the emailed link itself); the link's page on such an instance says "If you already have a reset link, from the email or from an admin, paste it here."; `forgot_link_email.png` |
| Admin (20) | The admin panel creates the reset link (`create_admin_user_password_reset_link`) | later (20) | #1462: the native client has no instance-admin section |
| Sessions (21) | The server ends every session of the account | done | `core`: the new session replaces the account's saved login (`SaveToken`, then the per-account keyring rules); every other listed account of that user on that instance is signed out as a rejected token is (`Client::end_sessions_of`: gateway closed, token cleared, record kept, no request with the dead token); a recovery or reset of another user leaves them alone |
| Accounts (22) | (one account) | done | The flows run on the login screen of the account they were started on (the plain one, an account being added, a signed-out one) and on its instance, which every page names ("Instance: {host}", new string, review of #1468 S2); a success signs in by the login's rules (`Client::divert_login`: another user than the record's becomes a new account, and the account the answer left closes its recovery). The new key's card is never discarded before Done: an account being added that shows it is kept (`start_adding`, `cancel_adding`), and its store refuses `SetInstance` and every recovery action but the tick and Done; the endpoints it signs in with are kept with it |
| Deep link (23) | (the web app's `/reset` page) | not planned | a reset link is never opened from outside the client (review of #1468, M2): a second launch's or the command line's `https` reset link is dropped (`client/links.rs`), and the client's `fluxer://` links name no instance |

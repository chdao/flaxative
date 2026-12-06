# Registration parity

Where the native client stands on creating an account (#1349): every part of the original's
registration screen and flow, numbered, in the Area column. The original is the web app's
`/register` page: `app/auth/components/pages/RegisterPage.tsx`, its form
`app/auth/flow/AuthRegisterFormCore.tsx` with `credentialRegisterFields`
(`app/auth/flow/RegisterFormFields.ts`), the date of birth (`DateOfBirthField.tsx`,
`DateOfBirthRules.ts`), the legal notice (`RegistrationLegalNotice.tsx`), the bottom links
(`AuthBottomLink.tsx`) and the error handling of `app/auth/hooks/useAuthForm.ts`; the server
is `api/auth/AuthController.ts` `register_account` and `api/auth/AuthRegistration.ts`.

Status is one of:

- `done`: built; the last column names the native module (and its screenshot test, where
  there is one), and after "Partial:" what of the original is still missing, with its
  `follow-up` issue.
- `later (20)`: left for the parity remainder (sub-project 20), with its `follow-up` issue.
- `not planned`: will not be built here; the last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) checks this table as it checks the other
lists.

Fork paths (`app/` = `fluxer_app/src/features/`, `api/` = `fluxer_api/src/api/`, `pkg/` =
`packages/`) at ba98441b4. Native paths: `proto` = `crates/fluxer-proto/src/models/{auth,instance}.rs`,
`api` = `crates/fluxer-api/src/auth.rs`, `core` = `crates/flaxative-core/src/registration.rs` and
`session.rs`, `ui` = `crates/flaxative-ui/src/screens/login/register.rs` (and `login.rs` for the
sign-in form's link), `devserver` = `crates/fluxer-devserver/src/registration.rs`. Screenshots are
the golden images of `crates/flaxative-ui/tests/screenshots.rs` (dark and `light_*`).

## The screen

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Links (1) | Sign-in form: "Need an account?" + "Register" (`AuthBottomLink` `variant="register"`, `NEED_ACCOUNT_DESCRIPTOR`, `REGISTER_DESCRIPTOR`) | done | `ui` `login.rs` `bottom_link`; `login.png`. The current web app's sign-in starts with a method picker whose link reads "Register an account"; the native sign-in form has no method picker, so it carries the original's bottom link under the form |
| Links (2) | Registration form: "Already have an account?" + "Sign in" (`AuthBottomLink` `variant="login"`) | done | `ui` `bottom_link`, `UserAction::CloseRegistration`; `register.png` |
| Title (3) | "Create an account" (`RegisterPage.tsx`, `.title`) | done | `ui`; `register.png` |
| Instance (4) | The instance the account is created on (`AuthRuntimeTargetGate`, the instance selector) | done | `ui`: the sign-in form's instance field, shared with it; an edited instance is set (`SetInstance`) and its discovery document read before its form is shown: "Register" on the sign-in form opens the typed instance's form, and Enter or "Create account" after editing the field reads the new instance's settings (fields, date of birth, a closed notice) first, as `AuthRuntimeTargetGate` only shows a form for a known instance; the next press sends; `register_view.rs` |
| Fields (5) | Email, required, on e-mail instances (`showEmail = !usernameSignIn`) | done | `ui`; `register.png` |
| Fields (6) | "Display name (optional)", placeholder "What should people call you?" | done | `ui`; `register.png` |
| Fields (7) | "Username (optional)", placeholder "Leave blank for a random username" on e-mail instances; "Username", required, with "You sign in with this username. Pick one you will remember." on username instances | done | `ui` `username_field`; `register.png` |
| Fields (8) | Username format: "Username must be 32 characters or fewer", "Only letters, numbers, and underscores" (on the trimmed text, once typed; blocks the button only when the username is required) | done | `core` `username_error`, `ui`; `register_view.rs` |
| Fields (9) | Username suggestions ("How about: …") and availability ("This username is already taken" / "is available", unique-username instances) | done | #1351: `api` `username_suggestions`, `username_availability`; `core` `registration::UsernameHelpers` (300 ms after the display name changes while the username is empty, 350 ms after a well-formed username changes on an instance with unique usernames; an answer for a name no longer typed is dropped, a failure says nothing), `ui` `username_field` (the original's order: format error, taken, available, "How about:" with the one suggestion as a link that fills the field, the sign-in hint), "Create account" disabled while taken; `register_view.rs`; `register_suggestion.png`, `register_username_taken.png`; devserver `registration_usernames` |
| Fields (10) | Password and "Confirm password"; "The passwords don't match." under the confirmation on submit | done | `ui`; `register_filled.png`, `register_view.rs` |
| Fields (11) | "Date of birth" (Month, Day, Year) only when the instance collects it (`asksDateOfBirthAtSignUp`: `app_public.registration.collect_date_of_birth` and not `features.date_of_birth_step`); "Enter your real date of birth." for an impossible date, today or later, or more than 120 years back | done | `proto` `WellKnown::registration`, `core` `date_of_birth`, `ui` `date_of_birth_field`; `register_filled.png`. Partial: three number fields in the en-US order instead of the original's comboboxes (a typed date is checked as the original checks the picked one) |
| Fields (12) | The button disabled while a required field is empty (`SubmitTooltip`, `shouldDisableSubmit`) | done | `ui` `RegisterForm::can_submit`. Partial: the tooltip naming the missing fields is not drawn |
| Consent (13) | Legal notice above the button when the instance publishes terms or a privacy policy ("By creating an account, you agree to the terms of service. The privacy policy explains how we handle your data.", and the terms-only and privacy-only variants), links opening in the browser; `consent: true` sent | done | `proto` (`app_public.legal`), `ui` `legal_notice`, `core` `RegistrationForm::request`; `register_view.rs`. An instance that is not self-hosted (`features.self_hosted`) and names no page links its marketing site's `{endpoints.marketing}/terms` and `/privacy` (`getRegistrationLegalConsentConfig`; `proto` `WellKnown::registration`, `well_known_registration_policy`, #1352) |
| Submit (14) | "Create account", full width (`Button fitContainer`) | done | `ui`; `register_filled.png` |
| Errors (15) | The server's field errors under their fields, several for one field joined by a space (`collectFieldErrors`) | done | `api` `RegisterOutcome::Refused`, `core` `collect_field_errors`, `ui`; `register_errors.png`; devserver `registration_refused` |
| Errors (16) | Any other refusal (closed registration, blocked address, server error) under the first field (`getAuthErrorMessage`); a rate limit above the form: "You're being rate limited. Wait … before trying again." | done | `core` `RegistrationError`, `ui` `model`; `register_view.rs`. A field error for a field the form does not show (`consent`) goes above the form instead of being dropped |
| Mode (17) | `open`: the form; the account signed in | done | `core` (`ApiResult::Registered`, `finish_login`: token saved and gateway connected as after a login); devserver `registration` |
| Mode (18) | `closed` without a registration link: the form replaced by "Registration is currently closed. Use a registration link from an admin to create an account." (`admin_registration_urls_enabled`) or "Registration is currently closed." | done | `core` `Registration::closed`, `ui`; `register_closed.png`; devserver `registration_closed` |
| Mode (19) | `approval`: the form sent, then "Your account request is pending approval. You can sign in after an admin approves it." | done | `proto` `RegisterResponse::PendingApproval`, `ui`; devserver `registration_approval` |
| Mode (20) | Admin registration links (`registration_url`, `registration_url_code`) opening the form on a closed instance | done | #1550: the admin's link (`https://<web app>/register?registration_url=<code>`, opened with `--url` or from a second launch) reaches the account on, or being added for, that instance; `fluxer://register?registration_url=<code>` the account shown. `core` `DeepLink::Register`, `UserAction::OpenRegistrationLink`, `Registration::{link, closed}`, `RegistrationForm::request` (`registration_url_code`); devserver `registration_closed` takes `devserver-admin-link` |
| Captcha (21) | The registration captcha (`EscalatingCaptchaMiddleware`), solved by the app's interceptor | done | `api`: the same ALTCHA path as the login (`captcha.rs`, `register_solves_the_captcha_too`); an unsolvable one shows the login's captcha message under the first field |
| Verification (22) | E-mail verification after sign-up: the account is signed in, the address waits for confirmation | done | the account is signed in as after a login; the verification itself is the account's (Settings), not the form's |
| After (23) | Recovery kit offered after signing up on a username instance (`offerRecoveryKit={usernameSignIn}`, `createRecoveryKitWithPasswordAndOpen`) | done | #1352: `core` `Registration::take_signup_kit`, `settings::account::offer_signup_kit` (`POST /users/@me/recovery-kit` with the password just typed, sent with the new session's token), `ui` `recovery_kit_modal::over_screen` ("Your recovery kit" over the screen the account opens on, the Account page's modal, main-screen layer `Modal::RecoveryKit`); a failure says "Couldn't create your recovery kit. You can create one later in your account settings." (`SIGNUP_KIT_ERROR`, put in the store's `admin.toast`, which no view draws yet, as for the Account page's own kit errors); `registration.rs` `a_sign_up_on_a_username_instance_shows_the_new_accounts_recovery_kit`, `register_view.rs`. Partial: "Download PDF" and "Print" are not offered, as on the Account page (Settings spec §13.1) |
| After (24) | The device blocked after an under-age date of birth (`isAgeBlocked`, `markAgeBlocked`: a day, `fluxer.age_block_until`): "You need to be a little older to have an account." above the form (`AGE_BLOCKED_BODY_DESCRIPTOR`), which cannot be sent | done | #1352: `core` `registration::age_refusal` (`date_of_birth` refused with `MUST_BE_MINIMUM_AGE`), `App::registration_age_blocked`, `LocalSettings::age_block_until` (`settings.toml` `age_block_until`, so it outlasts a restart), `ui` `RegisterModel::age_blocked`; `register_age_blocked.png`; devserver `registration_under_age`. Changed: the original marks the device from its later date-of-birth step (`DateOfBirthGate`, `features.date_of_birth_step`), which the native client does not have; it marks it when the sign-up form's date of birth is refused as under the minimum age, the moment this client learns it. The start page's "You can't use Fluxer yet" has no native counterpart (no start page) |
| After (25) | An invite's community opened after sign-up (`entry`) | not planned | the native form sends no invite code; invites are joined after signing in |
| Intro (26) | The desktop app's preference and permission steps before the form (`useDesktopClientIntroFlow`) | not planned | the native client has its own first run (Charles, #1352) |
| SSO (27) | An SSO-enforced instance shows its SSO panel instead of the form | not planned | SSO is out of scope of #1349 |
| Forgot (28) | "Forgot your password?" | later (20) | #1350 |
| Draft (29) | What was typed kept across navigation and restarts (`AuthRegisterDraftContext`) | not planned | the form keeps what was typed while the app runs, not across restarts (Charles, #1352) |

## Strings

Every string of the form is the original's English text, cited in `ui`
(`crates/flaxative-ui/src/screens/login/register.rs`): "Need an account?", "Register",
"Already have an account?", "Sign in", "Create an account", "Email",
"Display name (optional)", "What should people call you?", "Username (optional)",
"Username", "Leave blank for a random username",
"You sign in with this username. Pick one you will remember.",
"Username must be 32 characters or fewer", "Only letters, numbers, and underscores",
"This username is already taken", "This username is available", "How about:",
"Password", "Confirm password", "The passwords don't match.", "Date of birth", "Month",
"Day", "Year", "Enter your real date of birth.", "Create account", the legal notice, the two
closed notices, the pending-approval notice, the rate-limit message and "You need to be a
little older to have an account."; the kit offered after sign-up is the Account page's modal,
and its failure is "Couldn't create your recovery kit. You can create one later in your
account settings." (`settings::account::SIGNUP_KIT_ERROR`). The native additions
are the status line while a request is on its way ("Contacting the instance…",
"Creating the account…") and the login screen's captcha and network messages, reused.

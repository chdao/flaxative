# Profile parity

Where the native client stands on editing one's own profile, at the end of the Profile plan
(a slice of User settings, sub-project 7, delivered early): every row of the Profile spec's inventory (§3
"What the original does", numbered as there, in the Area column), what spec §12 defers, the
deliberate deviations (§13) and the screenshots.

Status is one of:

- `done`: built; the last column names the native module (and its screenshot test, where
  there is one), and after "Partial:" what of the original is still missing, with its
  `follow-up` issue.
- `later (N)`: built by sub-project N of the program overview (13–20 = the follow-ups of User settings, Settings spec §4.2, with 20 = the parity remainder), with
  spec §12's reason and its `follow-up` issue.
- `not planned`: will not be built; the last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) checks the inventory as it checks the
other lists: every row has a status, a `later` names its sub-project, a `not planned` gives a
reason. User settings (7), of which this was the profile slice, has built its UI (Settings plan
Task 23), so no row is `later (7)`: what it left names a follow-up of Settings spec §4.2. `crates/flaxative-ui/tests/screenshot_suite.rs` checks that every profile
screenshot (`PROFILE_SCREENS`) is named here.

Fork paths as in the spec (`app/` = `fluxer_app/src/features/`, `MP/` =
`app/user/components/modals/tabs/` (`MyProfileTab.tsx` and `my_profile_tab/`), `api/` =
`fluxer_api/src/api/`, `pkg/` = `packages/`), at ba98441b4. Native paths: `core/` =
`crates/flaxative-core/src/profile_edit/`, `sel/` = `crates/flaxative-core/src/selectors/profile_edit.rs`,
`ui/` = `crates/flaxative-ui/src/screens/settings/`, `profile_rt` = `apps/flaxative/src/profile_rt.rs`,
`devserver` = `crates/fluxer-devserver/src/profile_edit.rs`. Numbers in brackets are the
Profile plan's tasks. Screenshots are the golden images of
`crates/flaxative-ui/tests/screenshots.rs`, with a reference copy in `docs/screenshots/`; every
picture in them is a generated pattern. The settings of the tab are in `settings.toml`
(`profile-*`).

## The tab and the username

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Tab (1) | Tab "Profile" (`my_profile`), section "Profile customization", "Edit your profile appearance and see a live preview" (`MP/MyProfileTab.tsx:798-806`, `app/user/utils/UserMessageDescriptors.ts:236`) | done | `ui/profile.rs`, the `profile-customization` panel (9); screenshot `settings_profile`. The tab's other section, `profile-badges`, is row 22 |
| Form (2) | "Profile type" combobox: "Global profile" or one community; disabled while there are unsaved changes (`MP/my_profile_tab/ProfileTypeSelector.tsx`) | later (20) | per-community profiles: the selector, a second endpoint, the per-guild limit (spec §12, §17 Q1; #1092); the parity remainder (Settings spec §4.2, #1243) |
| Username (3) | "Username" row with "Change username"; disabled with a tooltip when the sign-in provider sets usernames or the account tier forbids (`MP/my_profile_tab/MyProfileTabUsernameSection.tsx`) | done | `ui/profile.rs` (9), `core/username.rs` (6); offered on every instance (with tags too, #1093), blocked while the form is dirty (the guard flashes). disabled with the rest of the form while the account tier forbids (#1099). Partial: a provider-set username is not known beforehand; the server's refusal shows in the modal (D7) |
| Username (4) | "Change your username" modal: one field with unique usernames, username `#` tag otherwise; the two live rules; availability check and reroll with tags (`app/user/components/modals/FluxerTagChangeModal.tsx`, `app/ui/components/form/UsernameValidationRules.tsx:42-47`) | done | `ui/username_modal.rs` (10), `core/username.rs` (6) behind the identity check (`admin::sudo`, its second owner), "Username updated"; screenshots `username_modal`, `username_modal_error`. With tags (#1093): `#` and the four-digit tag beside the name, read-only with the original's tooltip ("Custom discriminators are not available on this instance", or the Plutonium one where premium shows) unless `feature_custom_discriminator` (`core/limits.rs` `custom_discriminator`), then typed (digits, four; `#0000` refused where premium shows unless already the account's); without custom tags "Continue" asks `GET /users/check-tag` first and a taken `name#tag` opens "Username already taken", whose "Continue" sends the change and the server rerolls; the patch carries `discriminator`; the Plutonium upsell line under the rules where premium shows; screenshot `username_modal_reroll`. Partial: the premium tag warning ("your tag will reroll randomly when your Plutonium expires") is not drawn (the client does not model the premium subscription), and the Visionary `#0000` rule counts the account's current tag as its Visionary status |

## The form

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Form (5) | "Display name": text, max 32, placeholder the username (`MyProfileTab.tsx:863-876`) | done | `core/form.rs` (5, cut at 32 UTF-16 units), `ui/profile.rs` (9) |
| Form (6) | "Community nickname" (per-community only), max 32, needs `CHANGE_NICKNAME` (`MyProfileTab.tsx:840-862`) | later (20) | with the per-community profile (#1092); "Change nickname" for oneself is in the member menu today (`serveradmin.md`, Members); the parity remainder (Settings spec §4.2, #1243) |
| Form (7) | "Pronouns": text, max 40 (`MyProfileTab.tsx:877-887`) | done | `core/form.rs` (5), `ui/profile.rs` (9) |
| Form (8) | Time zone and who may see it (`MP/my_profile_tab/TimezoneProfileSettings.tsx`) | done | `core/time_zones.rs`, `core/form.rs`, `ui/profile.rs` `local_time_modal` (#1094): "Profile local time" with its line and "Edit profile local time" under Pronouns; the modal's privacy note, the searchable "Time zone" list ("Not set" first, the original's `@vvo/tzdb` list and labels, found by identifier, country and city too) and the three switches ("Everyone" on keeps the other two on and disabled; all off and disabled with no zone; the first zone chosen turns "Everyone" on); changes go into the form and are saved with the bar (`timezone`, `timezone_privacy_flags`), a zone saved under another identifier of its group shows as its group's entry. Changed: a zone's label gives its standard UTC offset, where the web app gives today's (this client carries no time zone rules; the server computes the offset others see). Screenshot `settings_profile_local_time` |
| Avatar (9) | "Avatar": "Change avatar", "Remove avatar" only when there is one (`MP/my_profile_tab/AvatarUploader.tsx:422-452`) | done | `ui/profile.rs` (9), `core/images.rs` (5); a removed avatar is sent as `null` (`profile_rt`, 8) |
| Avatar (10) | Source modal: upload a file or choose a GIF from the GIF provider, with the format, size and recommended-size hint (`AvatarUploader.tsx:283-315`) | done | "Change avatar" / "Change banner" open the source picker (`widgets::asset_source`, #1097): "Upload a file" (the file dialog through the injected `Dialogs` and `LocalFiles`, 9) with the original's hint (the formats, animated ones where granted, the size limit, "Recommended: 512×512px"; the banner's "Minimum: 680×240px (17:6)"), and the GIF provider's card where the instance has GIFs: "Choose a GIF" (the expression picker's GIF picker in a modal, as the community's images have, #1568); the chosen GIF is downloaded from the media host (`ImageLoader::download`), kept as a file and read as a picked one (its crop step follows; without the animated grant the store refuses it); a GIF that cannot be had says "Couldn't upload avatar" / "Couldn't upload banner" with "That image is invalid. Try another one."; screenshot `profile_avatar_source` |
| Avatar (11) | Checks before anything is sent: size against `avatar_max_size`; decodable image; animated needs `feature_animated_avatar`; animated AVIF refused (`AvatarUploader.tsx:135-223`) | done | `core/images.rs` `check` (5) with the account's limits and traits (`core/limits.rs`, 3), the original's alerts "Couldn't upload avatar", "Animated avatars not available"; screenshot `settings_profile_image_refused`. Partial: animated WebP and AVIF cannot be told from still ones by media type; the server judges them after the upload (spec §15) |
| Avatar (12) | Crop step: round, 1:1, at most 1024 px, "Skip" sends the file as picked; offered for animated images too (`app/expressions/components/modals/AssetCropModal.tsx:155-162`, `AvatarUploader.tsx:224-253`) | done | `dms::group_settings::Crop` reused (9), "Crop avatar", "Save avatar", "Skip cropping"; a GIF, APNG or animated WebP (told by its bytes, even when named `.png`) where `feature_animated_avatar` is granted opens the crop step too: "Skip cropping" sends it byte for byte (`profile_rt`, 8), "Save avatar" crops every frame on a thread of its own (`dms::animated_crop`, #1096) with "Preparing" / "Cropping N%" on the button and "Couldn't crop image" for a failure (the original's budgets and size limit); screenshot `profile_avatar_crop`. Changed: the cropped animation is always a GIF (D3) |
| Banner (13) | "Banner": "Change banner", "Remove banner"; the upload hidden and "Profile banners are not enabled on this instance." without `feature_animated_banner`; 17:6 crop, at most 2048×723 (`MP/my_profile_tab/BannerUploader.tsx:120-131, 286`, `AssetCropModal.tsx:189-196`) | done | `ui/profile.rs` (9), `core/images.rs` (5); "Crop profile banner" (`CropShape::PROFILE_BANNER`: 17:6, at most 2048 × 723, "Save banner"; an untouched 17:6 picture within the limits goes as picked), animated banners cropped frame by frame as avatars are (#1096); screenshots `settings_profile_no_banner`, `profile_banner_crop` |
| Form (14) | Per-community avatar and banner modes: "Use global profile", "Use custom image", "Don't show" (`AvatarUploader.tsx:327-415`, `MP/my_profile_tab/ProfileAssetCustomizationStateMachine.ts`) | later (20) | with the per-community profile (#1092); the parity remainder (Settings spec §4.2, #1243) |
| Form (15) | "Accent color": colour field, default `0x4641D9`, reset to default (`null`), "Customizes the border and banner color on your profile" (`MP/my_profile_tab/AccentColorPicker.tsx`) | done | `widgets::color_field` with its reset (9), `core/form.rs` (5, 24 bits, `None` the default) |
| Form (16) | Bio: rich composer (Markdown, custom emoji, mentions, emoji picker), counter against `max_bio_length` (320), placeholder (`MP/my_profile_tab/BioEditor.tsx`, `MyProfileTab.tsx:950-974`, `app/user/models/User.ts:587`) | done | `ui/profile.rs` "About me" (9): the counter in UTF-16 units, red under 50, the original's placeholder; the preview card renders the Markdown. Partial: a plain text field, no emoji picker or mention completion (D4; #1098) |

## Preview, unsaved changes, save

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Preview (17) | Live preview card to the right of the form (below it under 1024 px): the profile card with the draft's name, pronouns, bio, colour, avatar and banner (`app/user/components/profile/ProfilePreview.tsx`, `MP/MyProfileTab.module.css:11-50`) | done | `profile_popout::card_with` over `sel/` `preview` (9), the page's pictures of picked files, its buttons inert; screenshots `settings_profile`, `settings_profile_dirty`, `settings_profile_narrow`. Partial: the bio renderer's known gap (#295) |
| Unsaved (18) | The bar with "Reset" and "Save changes", the red flash when navigation is blocked (`MyProfileTab.tsx:688-711`, `app/ui/state/UnsavedChanges.ts`) | done | `entity_settings::bar` in the user settings header (7), the guard in `core/` (5): tab switch, close and Escape flash and do nothing; screenshots `settings_unsaved_bar`, `settings_unsaved_flash`, `settings_unsaved_error`, `settings_profile_flash`. Its fades as the community settings' (#777) |
| Unsaved (19) | A change arriving from elsewhere re-fills a clean form and never overwrites a dirty one (`app/../lib/forms/RemoteFormReset.ts`, `MyProfileTab.tsx:383-405`) | done | `Form::resync` on `USER_UPDATE` and on another save's answer; fields edited after "Save changes" keep the user's value (`Form::saved`) (5) |
| Save (20) | One `PATCH /users/@me`; toast "Profile updated"; own cached profiles dropped (`MyProfileTab.tsx:541-609`) | done | `ApiRequest::UpdateProfile` answered by `ApiResult::ProfileSaved`, never `Me` (3); only the changed members (D1); `profile_rt` sends pictures as `data:` URIs, bytes untouched (8); "Profile updated"; `Profiles` forgets the own user (3, D8); a refusal naming fields shows under them, the rest in the bar (#1560) |
| Gates (21) | Unclaimed account, email not confirmed, account limited: the form is disabled with a notice (`MyProfileTab.tsx:262-265, 742-755`) | done | `core/selectors/profile_edit.rs` `gates`, `ui/profile.rs` (#1099): from the user's `account_tier`, `verification_need` and `account_limited` and the instance's `interaction_tier`, the section's line becomes the original's reason and every control is disabled; an unclaimed account gets the "Unclaimed account" alert. Partial: the alert has no "Claim account" / "Add email" button (the client has no claim flow) and a server that sends no `account_tier` gates nothing (the original derives it) |
| Badges (22) | "Badges" section: hide badges, premium and Operator Pass variants (`MP/my_profile_tab/ProfileBadgeSettings.tsx`) | done | `profile_edit::badges` (#1095): `POST /users/@me/profile-badges/preview` with the form's badge settings when the tab opens and after each switch (one at a time), "Your badges couldn't be loaded." with "Try again", "You don't have any badges yet."; a row per badge (art or caption, label, switch), the Visionary, premium and Operator Pass variants under a shown badge, the Visionary number's switch off with its note while Visionary is hidden or masked; `hidden_profile_badges` and the variants saved with the bar, only when changed. The preview card draws the last answered preview's `profile_badges` (`previewProfileBadges ?? cachedProfileBadges`, #1569); the devserver answers the preview from the own profile fixture |
| Operator Pass (23) | Operator Pass wall and holdings (`MP/my_profile_tab/OperatorPassWallSettings.tsx`) | not planned | this instance sells no Operator Pass (spec §3 row 23: n/a on this instance) |
| Entry points (24) | "Edit profile" on the own popout, the own profile modal and the user area popout (`app/user/components/popouts/UserProfilePopout.tsx:387`, `UserProfileModal.tsx:550`) | done | `profile_popout.rs`, `status_popout.rs`, the profile modal (Daily use 23, 32, 38); they now open the real page |
| Account (25) | Account tab: email, password, recovery kit, 2FA, passkeys, devices, disable, delete (`settings.toml` ids `account-*`, `devices-*`) | done | Settings → Account, Security, Devices and Authorized apps (Settings 13–16), row by row in `docs/parity/usersettings.md` rows 24–39; #1101 is closed by the Settings acceptance task |

## Deferred beyond the inventory (spec §12)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Limits | Every feature limit resolved with the account's traits | done | `core/limits.rs` (3) for the profile's keys; every other caller (chat, DMs, reactions, expressions, invites, voice) resolves with `Session::traits` too (#1100) |
| Errors | A server refusal shown under the field it concerns | done | `update_profile` keeps the field paths (`ApiError::Invalid`), `ProfileEdit::errors` places them under Display name, Pronouns, Profile local time, Avatar, Banner, Accent color and About me; a field's message goes when it is edited; other refusals in the bar's error line (5, 7) (#1560) |

## Deviations from the original (spec §13)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| D1 | The original sends six members with every save | done | only the changed members are sent; an emptied text and a removed picture are `null` (`core/form.rs`, 5; the property test of `crates/flaxative-core/tests/profile_form.rs`) |
| D2 | The avatar's source is a modal offering upload or a GIF | done | as in the original (#1097) |
| D3 | Banners are cropped 17:6, animated images are offered the crop | done | both, as in the original (#1096); a cropped animation is written as a GIF, where the original writes an animated WebP from an APNG or a WebP (this client has no animated WebP encoder) |
| D4 | The bio is the rich composer | done | plain text with the rendered preview (#1098) |
| D5 | The guard covers the settings modal, which cannot be left another way | done | the guard covers the settings screen's own navigation (tabs, close, Escape); a dirty draft survives leaving the screen by another route, and quitting discards it without asking (spec §17 Q8) |
| D6 | The form is disabled for unclaimed, unconfirmed or limited accounts | done | disabled with the original's reason from the server's `account_tier` (#1099); the "Unclaimed account" alert has no button |
| D7 | A username set by the sign-in provider disables "Change username" with a tooltip | done | not detected beforehand (the client does not read the instance's SSO settings); the server's refusal shows in the modal |
| D8 | The original drops its own cached profiles after a save | done | also on `USER_UPDATE`, so a change made on another device shows in the own popout at once (`crates/flaxative-core/src/profiles.rs`, 3) |

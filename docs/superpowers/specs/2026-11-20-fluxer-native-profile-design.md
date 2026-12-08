# Fluxer Native — Editing your own profile (a slice of sub-project 7)

Date: 2026-11-20
Status: written by an orchestrator sub-agent under Charles's standing instruction to keep going
until the native client has parity with the original. **Not yet reviewed by Charles.** Choices
he may want to overrule are listed in §17; none of them blocks the build.

Inputs: the program overview (sub-project 7, "remaining settings panels"), the Daily use and
Server administration designs (the settings pages and the unsaved-changes form this reuses),
the Camera design and plan (the model for this document), the code on `origin/textchat`
(ef5bcbade), `docs/parity/settings.toml` (tab `my_profile`, tab `account_security`),
`docs/parity/{dailyuse,serveradmin}.md`, issues #216, #218, #749, #777, and the original at
**`~/src/fluxer-soundboard` (branch `main`, ba98441b4, read-only)**. `~/src/fluxer` is a stale
checkout and was not used.

Fork paths: `app/` = `fluxer_app/src/features/`, `MP/` =
`app/user/components/modals/tabs/` (`MyProfileTab.tsx` and `my_profile_tab/`), `api/` =
`fluxer_api/src/api/`, `pkg/` = `packages/`, `gw/` = `fluxer_gateway/src/`. Line numbers are
at ba98441b4 and approximate (±2); an implementer re-reads the file before relying on a value.
Strings quoted here are the original's English source text; where a string is not quoted, the
task copies it from the file named. A fact marked *(unverified)* could not be confirmed in a
source and is repeated in §15.

Nothing was built or run to write this document, and the live instance was not contacted.

## 1. Goal

A user of the native client can change how they appear to others without opening the
Electron or web client: display name, avatar, banner, bio, pronouns, accent colour and
username, on Settings → Profile, with the original's live preview card and its "You have
unsaved changes." bar. Today that tab is a placeholder, and the "Edit profile" buttons of the
own profile popout and modal lead to it (`selectors/profile.rs:209`, `screens/main/mod.rs:403`).
Friends of the owner hit this on 2026-11-20: a member could neither set a display name nor an
avatar from the native client.

Built here, in priority order:

1. **The global profile form**: display name, pronouns, avatar (change, remove), banner
   (change, remove, where the account is entitled), accent colour, bio.
2. **Save, reset and the unsaved-changes guard** in the user settings screen (it has none
   today; the community and channel settings have one, which is reused).
3. **The live preview**: the profile card, drawn from the draft.
4. **"Change username"**, in the form this instance uses (unique usernames, no tag), behind
   the identity check the client already has.
5. **The fake server** accepting all of it and sending the events, for the tests.

### Non-goals (each has a row in §12 and a reason in §13)

- Per-community profiles (the "Profile type" selector, per-community avatar, banner, bio,
  pronouns, accent colour). "Change nickname" for oneself already exists in the member menu
  (Server admin 13, 27; `docs/parity/serveradmin.md` rows 63 and 157) and stays where it is.
- Password, email, two-factor, passkeys, sessions, account deletion: the "Account" tab, a
  later "account and security" sub-project. This instance has no email.
- The profile time zone, the badge visibility switches, the Operator Pass sections.
- An image editor for banners (17:6 crop), a GIF picker as an image source, the rich bio
  editor (emoji picker, mention completion).
- Username changes on an instance with four-digit tags (availability check, tag reroll,
  custom tags).
- Any change on the server.

## 2. Acceptance

Charles's checklist (`docs/acceptance/profile.md`, written by the last task) in short, on the
real instance, with an Electron or web client open on a second account:

1. Settings → Profile shows the form with his current values and the preview card; nothing
   is sent while he types; the bar appears on the first change and "Reset" restores every
   field.
2. He sets a display name, pronouns, a bio and an accent colour and saves: the bar goes,
   "Profile updated" shows, the other client sees the new name in the member list and in
   chat without reloading, and the profile popout there shows the bio, pronouns and colour.
3. He picks a PNG or JPEG as avatar, crops it, saves: both clients show it. He picks a GIF:
   it is sent untouched and animates on hover in both clients if the instance grants
   animated avatars, and is refused with the original's message if not. "Remove avatar"
   brings the default avatar back.
4. Banner: the same, or the sentence "Profile banners are not enabled on this instance."
   with no button when the instance does not grant them.
5. With unsaved changes, another settings tab, the close button and Escape flash the bar red
   and do nothing else.
6. "Change username": the modal, the identity check (his password), "Username updated"; the
   other client shows the new username; signing out and in with the new name works.
7. A change made in the Electron client while the native Profile tab is open and clean
   appears in the form; while it is dirty, the fields he touched keep his text.
8. A file over the size limit, a text file renamed `.png`, and a sixth username change
   within three hours each show the message of §9 and leave the draft intact.
9. The log (`--debug-info`, the log file) contains neither the bio, nor a path of a picked
   file, nor base64.

The automated acceptance test (§11) covers 1–8 against the devserver and asserts 9.

## 3. What the original does (inventory)

`MP/MyProfileTab.tsx` (1041 lines) with its `my_profile_tab/` parts. "v1" says what this
sub-project does with the row: **built**, **simplified** (how is in the section named),
**later** (§12) or **n/a**.

| # | Item | Where | v1 |
|---|---|---|---|
| 1 | Tab "Profile" (`my_profile`), section "Profile customization", description "Edit your profile appearance and see a live preview" | `MP/MyProfileTab.tsx:798-806`, `app/user/utils/UserMessageDescriptors.ts:236` | built |
| 2 | "Profile type" combobox: "Global profile" or one community; disabled while there are unsaved changes | `MP/my_profile_tab/ProfileTypeSelector.tsx`, `MyProfileTab.tsx:792-797` | later |
| 3 | "Username" row with "Change username"; disabled with a tooltip when the sign-in provider sets usernames or the account tier forbids | `MP/my_profile_tab/MyProfileTabUsernameSection.tsx` | built (§8) |
| 4 | "Change your username" modal: one field on an instance with unique usernames, username `#` tag otherwise; the two live rules; availability check and reroll confirmation with tags | `app/user/components/modals/FluxerTagChangeModal.tsx`, `app/ui/components/form/UsernameValidationRules.tsx:42-47` | built for unique usernames; tags later |
| 5 | "Display name": text, max 32, placeholder the username | `MyProfileTab.tsx:863-876` | built |
| 6 | "Community nickname" (per-community only), max 32, needs `CHANGE_NICKNAME` | `MyProfileTab.tsx:840-862` | later (the member menu has it) |
| 7 | "Pronouns": text, max 40 | `MyProfileTab.tsx:877-887` | built |
| 8 | Time zone and who may see it | `MP/my_profile_tab/TimezoneProfileSettings.tsx` | later |
| 9 | "Avatar": "Change avatar", "Remove avatar" (only when there is one) | `MP/my_profile_tab/AvatarUploader.tsx:422-452` | built |
| 10 | Avatar source modal: upload a file or choose a GIF from the GIF provider, with the format, size and recommended-size hint | `AvatarUploader.tsx:283-315` | simplified: the file dialog only (§7) |
| 11 | Avatar checks before anything is sent: size against `avatar_max_size`; decodable image; animated needs `feature_animated_avatar`; animated AVIF refused | `AvatarUploader.tsx:135-223` | built for what the store can know (§7) |
| 12 | Crop step: round, 1:1, at most 1024 px, recommended minimum 256 px, "Skip" sends the file as picked (no "Skip" for an animated AVIF); offered for animated images too | `app/expressions/components/modals/AssetCropModal.tsx:155-162`, `AvatarUploader.tsx:224-253` | simplified: still images only (§7) |
| 13 | "Banner": "Change banner", "Remove banner"; the upload action hidden and "Profile banners are not enabled on this instance." (self-hosted wording) when `feature_animated_banner` is not granted; 17:6 crop, at most 2048×723 | `MP/my_profile_tab/BannerUploader.tsx:120-131, 286`, `AssetCropModal.tsx:189-196` | built; the crop simplified (§7) |
| 14 | Per-community avatar and banner modes: "Use global profile", "Use custom image", "Don't show" | `AvatarUploader.tsx:327-415`, `MP/my_profile_tab/ProfileAssetCustomizationStateMachine.ts` | later |
| 15 | "Accent color": colour field, default `0x4641D9`, reset to default (`null`), "Customizes the border and banner color on your profile" | `MP/my_profile_tab/AccentColorPicker.tsx` | built |
| 16 | Bio: rich composer (Markdown, custom emoji, mentions, emoji picker), counter against `max_bio_length` (320), placeholder | `MP/my_profile_tab/BioEditor.tsx`, `MyProfileTab.tsx:950-974`, `app/user/models/User.ts:587` | simplified: plain text (§6.3) |
| 17 | Live preview card to the right of the form (below it under 1024 px): the profile card with the draft's name, pronouns, bio, colour, avatar and banner | `app/user/components/profile/ProfilePreview.tsx`, `MP/MyProfileTab.module.css:11-50` | built (§8) |
| 18 | Unsaved changes: the bar with "Reset" and "Save changes", the red flash when navigation is blocked | `MyProfileTab.tsx:688-711`, `app/ui/state/UnsavedChanges.ts` | built (§6.2, §8) |
| 19 | A change arriving from elsewhere re-fills a clean form and never overwrites a dirty one | `app/../lib/forms/RemoteFormReset.ts`, `MyProfileTab.tsx:383-405` | built (§6.2) |
| 20 | Save: one `PATCH /users/@me`; toast "Profile updated"; own cached profiles dropped | `MyProfileTab.tsx:541-609` | built (§5, §6) |
| 21 | Gates: unclaimed account, email not confirmed, account limited: the form is disabled with a notice | `MyProfileTab.tsx:262-265, 742-755` | simplified: the server's refusal is shown (§13 D6) |
| 22 | "Badges" section: hide badges, premium and Operator Pass variants | `MP/my_profile_tab/ProfileBadgeSettings.tsx` | later |
| 23 | Operator Pass wall and holdings | `MP/my_profile_tab/OperatorPassWallSettings.tsx` | later (n/a on this instance) |
| 24 | "Edit profile" on the own popout, the own profile modal and the user area popout | `app/user/components/popouts/UserProfilePopout.tsx:387`, `UserProfileModal.tsx:550` | exists; now leads to a real page |
| 25 | Account tab: email, password, recovery kit, 2FA, passkeys, devices, disable, delete | `docs/parity/settings.toml` ids `account-*`, `devices-*` | later |

## 4. Architecture

No new crate and no new dependency. Every piece has a working precedent in the tree: the
community Overview tab already edits a name, an icon and a banner behind the same bar, with
the same crop step, the same file services and the same `data:` upload
(`fluxer-core/src/admin/{form,guild}.rs`, `fluxer-ui/src/screens/entity_settings/{bar.rs,guild/overview.rs}`,
`fluxer-ui/src/screens/main/dms/group_settings.rs`, `apps/fluxer/src/{admin_rt,dailyuse_rt}.rs`).
This sub-project is the same machine pointed at the user.

| Crate | Gains | I/O |
|---|---|---|
| `fluxer-proto` | the profile fields of `UserPrivate`; the profile fields of `UserPatch`; limit keys and their defaults; validation code constants; fixtures | none |
| `fluxer-api` | `update_profile` (the patch plus the identity check's answer) | HTTP |
| `fluxer-core` | `profile_edit` (state, form, image checks, username change, limits), `selectors::profile_edit`; `UserAction::Profile`, `ApiRequest::UpdateProfile`, `ApiResult::ProfileSaved`; the identity check learns a second owner | none |
| `fluxer-ui` | `screens/settings/profile.rs` (the page), `screens/settings/username_modal.rs`, the bar and the guard in the user settings screen, goldens | only the sanctioned file services, as the Overview tab |
| `apps/fluxer` | `profile_rt.rs`: carries out `UpdateProfile` (reads the picked files, builds the body, calls the API) | files, HTTP |
| `fluxer-devserver` | `PATCH /users/@me` for the profile fields and the username, the events, the pictures, the `profile` scenario | — |

`fluxer-core` still never sees file content: a picked image is a `FileRef`
(`chat/port.rs:24`), whose `Debug` hides the path. Pictures for the preview are view data and
stay in `fluxer-ui`.

## 5. Protocol

### 5.1 `PATCH /users/@me`

`api/user/controllers/UserAccountController.ts:134-169`; body
`UserUpdateWithVerificationRequest` (`pkg/schema/src/domains/user/UserRequestSchemas.ts:63-129`).
Every member is optional. **Absent means unchanged; `null` means remove** for the members
that allow it.

| Member | Type and limits | `null` | Server rules |
|---|---|---|---|
| `global_name` | string, 1–32 after sanitising; not `everyone` / `here`; not containing `system message` (`pkg/schema/src/primitives/UserValidators.ts:93-114`) | clears the display name | substring blocklist → `CONTENT_BLOCKED` |
| `pronouns` | string, 1–40 | clears | 25 changes per 30 min → `PRONOUNS_CHANGED_TOO_MANY_TIMES` |
| `bio` | string, 1–320 in the schema; `max_bio_length` for the account (JavaScript string length, so UTF-16 units) | clears | 25 changes per 30 min → `BIO_CHANGED_TOO_MANY_TIMES`; custom emoji the account may not use are rewritten; blocklist |
| `accent_color` | integer `0x000000`–`0xFFFFFF` | back to the default | 25 per 30 min → `ACCENT_COLOR_CHANGED_TOO_MANY_TIMES` |
| `avatar` | base64, bare or as a `data:` URI (the server keeps what follows the first comma, `pkg/schema/src/primitives/FileValidators.ts:81-113`) | removes the avatar | below |
| `banner` | as `avatar` | removes the banner | below |
| `username` | 1–32 of `[a-zA-Z0-9_]`; not `everyone` / `here`; not containing `fluxer` or `system message` (`UserValidators.ts:77-92`) | not allowed | identity check; 5 changes per 3 h → `USERNAME_CHANGED_TOO_MANY_TIMES` (`api/user/FluxerTagChangeRateLimit.ts`); `USERNAME_ALREADY_TAKEN`; refused when the sign-in provider sets usernames |
| `password`, `mfa_method`, `mfa_code`, … | the identity check's answer (`SudoVerificationSchema`) | — | only with `username` here |

Not sent by this sub-project: `discriminator`, `new_password`, `email_token`, `timezone`,
`timezone_privacy_flags`, the badge members, `mention_flags` (that one keeps its own request,
`ApiRequest::PatchMe`).

An empty string is refused by the schema (minimum 1): **a field the user emptied goes out as
`null`.**

Images (`api/user/services/UserAccountProfileService.ts:252-360`,
`api/infrastructure/{EntityAssetService,ImageUploadValidation}.ts`,
`pkg/constants/src/AssetFormatPolicy.ts`):

- The decoded size is checked against `avatar_max_size` for the account (default 10 MiB),
  for avatars and banners alike → `IMAGE_SIZE_EXCEEDS_LIMIT`. The route's body limit is that
  of one avatar plus one banner in base64.
- The media service identifies the image; a format outside png, jpeg, webp, gif, apng, avif,
  heic, heif, jxl, svg, or an animated AVIF → `INVALID_IMAGE_FORMAT`.
- An animated avatar without `feature_animated_avatar` → `ANIMATED_AVATARS_REQUIRE_PREMIUM`.
- **Any** banner without `feature_animated_banner` → `BANNERS_REQUIRE_PREMIUM`; and the
  server then also hides the stored banner hash from everybody
  (`api/infrastructure/AssetEntitlementUtils.ts`, `stripBannerForUser`).
- 25 avatar changes and 25 banner changes per 30 min → `AVATAR_CHANGED_TOO_MANY_TIMES`,
  `BANNER_CHANGED_TOO_MANY_TIMES`.
- The stored hash is the first 8 hex digits of the MD5 of the bytes sent, with the prefix
  `a_` when animated. Metadata is stripped on the server (a JPEG is re-encoded at quality
  100, other formats pass through the media service); the client need not.
- The route itself: 20 requests per minute (`USER_UPDATE_SELF`), answered 429.

The answer is the whole private user (`UserUpdateResponse`), 200.

The original sends `bio`, `global_name`, `pronouns`, `accent_color`, `timezone` and
`timezone_privacy_flags` with every save, changed or not (`MyProfileTab.tsx:542-551`). The
native client sends **only what changed** (§13 D1): the server compares before it counts a
change, so the effect is the same, and a field this client does not model can never be
overwritten.

### 5.2 Validation failures

A refusal is a 400 `INVALID_FORM_BODY` with `errors: [{path, code, message}]`; the message is
the server's, already in the account's language. `fluxer-api` joins the messages of such a
body into the error's message (`fluxer-api/src/error.rs`, "any other validation refusal reads
as its fields' messages"), and that text is what the form shows (§9). `CONTENT_BLOCKED` and
`ACCOUNT_LIMITED` are top-level codes with their own message. The identity check's refusals
(`SUDO_MODE_REQUIRED`, a wrong password) are already classified.

### 5.3 Events after a change

- **`USER_UPDATE`** to every session of the account, with the private user
  (`api/user/UserMappers.ts:481-486`).
- When a public field changed (username, display name, avatar, avatar colour, flags):
  **`GUILD_MEMBER_UPDATE`** in every community the user is in, with the member and its full
  user (`api/user/services/PartialUserChangePropagation.ts`), and the member list rows
  follow as `GUILD_MEMBER_LIST_UPDATE` (`gw/guild/guild_presence.erl:33-41`).
- For friends and DM partners, while the user's presence is visible: **`PRESENCE_UPDATE`**
  with the cached presence and the new `user` (`gw/presence/presence_broadcast.erl:100-110,
  197-209`). An invisible or offline user's change reaches them with the next thing that
  carries the user.
- Bio, pronouns, banner and accent colour travel only in `USER_UPDATE` (to oneself) and in
  `GET /users/{id}/profile`; other people see them when they next fetch the profile.

### 5.4 What the client already does with them, and the gaps

Read at ef5bcbade:

| Event | Store | State |
|---|---|---|
| `USER_UPDATE` | `Session` replaces its user (`session.rs:410-414`); `Users` takes the public part (`users.rs:86`) | works; the own avatar and name everywhere follow |
| `GUILD_MEMBER_UPDATE`, `GUILD_MEMBER_LIST_UPDATE`, `PRESENCE_UPDATE`, `MESSAGE_CREATE` | `Users` takes the full user they carry (`users.rs:67-84`) | works; other people's avatars and names follow live |
| answer of `PATCH /users/@me` | `ApiResult::Me` → `Session`, `Users` | works, but see gap 2 |

Gaps this sub-project closes:

1. **`UserPrivate` has no profile fields** (`fluxer-proto/src/models/user.rs:43-81`: "Profile,
   premium and staff fields are not modelled yet"). The form cannot be filled from
   `USER_UPDATE` without `bio`, `pronouns`, `banner`, `banner_color`, `accent_color`; the
   entitlements cannot be resolved for the account without `traits`.
2. **`ApiResult::Me` carries no request identity, and `shell::notif_prefs` treats every `Me`
   as the answer to its oldest mention-preference write** (`notif_prefs.rs:467-472`). A
   profile save answered with `Me` would settle a pending mention write, and a mention write's
   answer would settle the profile form. The profile save gets its own result,
   `ApiResult::ProfileSaved`.
3. **The profile cache keeps the own profile for 60 s** (`profiles.rs`, `PROFILE_TTL`) and
   nothing forgets it when the own user changes: after a save, the own popout would show the
   old bio, banner and colour for up to a minute. The original drops its own cached profiles
   after a save (`UserProfileCommands.clearCurrentUserProfiles()`, `MyProfileTab.tsx:578`).
   `Profiles` forgets every entry of the own user on `ProfileSaved` and on `USER_UPDATE`.
4. **Limits are resolved with no traits** everywhere (`Traits::new()` in `chat/dms.rs:218`,
   `voice/stream/entitlement.rs:79`, and six more). On an instance whose rules grant a
   feature by trait, the account's own traits are needed. This sub-project resolves its three
   keys with the account's traits; the other callers are left alone and get a `follow-up`
   issue.
5. **The user settings screen has no unsaved-changes bar and no guard**
   (`fluxer-ui/src/screens/settings/mod.rs`; `fluxer-core/src/ui.rs:283-288` opens and closes
   unconditionally). Built in §6.2 and §8.

Not a gap, checked: nothing else keys off `ApiResult::Me` while logged in; `FileRef` and
`FileSource` hide paths in `Debug`; `--record` replaces the content of `data:` URIs
(`apps/fluxer/src/record.rs`, `without_data`).

### 5.5 Types (`fluxer-proto`)

- `UserPrivate` gains `banner: Option<String>`, `banner_color: Option<u32>`,
  `bio: Option<String>`, `pronouns: Option<String>`, `accent_color: Option<u32>`,
  `traits: Vec<String>`; all lenient (`null`, absent or unreadable is the empty value), as
  the rest of the type.
- `UserPatch` gains `username: Option<String>` and, as `Option<Option<_>>` with the `present`
  reader and `skip_serializing_if = "Option::is_none"` exactly as `MemberUpdateRequest::nick`
  (`models/moderation.rs:28-35`): `global_name`, `pronouns`, `bio`, `avatar`, `banner`
  (strings) and `accent_color` (`u32`). `None` is absent, `Some(None)` is `null`.
- **`Debug` of both types shows lengths, never content, for `bio`, `pronouns`, `avatar` and
  `banner`** (the pattern of `models/soundboard.rs:289`).
- Constants: `GLOBAL_NAME_MAX = 32`, `PRONOUNS_MAX = 40`, `BIO_MAX = 320`,
  `USERNAME_MAX = 32`, `DEFAULT_PROFILE_ACCENT_COLOR = 0x4641D9`.
- `limits`: keys `feature_animated_avatar`, `feature_animated_banner`, `max_bio_length` with
  the defaults of the fork's `DEFAULT_RESTRICTED_LIMITS` (0, 0, 320;
  `pkg/limits/src/LimitDefaults.ts:45-61`), next to the existing ones in `default_limit`.
- `errors::validation`: the codes named in §5.1 and `USERNAME_LENGTH_INVALID`,
  `USERNAME_INVALID_CHARACTERS`, `USERNAME_RESERVED_VALUE`,
  `USERNAME_CANNOT_CONTAIN_RESERVED_TERMS`, `GLOBAL_NAME_LENGTH_INVALID`,
  `CONTENT_EXCEEDS_MAX_LENGTH`.
- Fixtures, **written from the server's source, not recorded** (no agent has an account):
  `fixtures/rest/user_me_profile.json` (a private user with every profile field),
  `fixtures/rest/user_patch_profile_request.json`, one error body per code under
  `fixtures/errors/profile_*.json`, `fixtures/gateway/user_update_profile.json`. The task's PR
  and the `fluxer-proto` README say so; §15 lists it.

## 6. Core (`fluxer-core::profile_edit`)

### 6.1 State

```text
App.profile_edit: ProfileEdit {
    form:     Option<Form<ProfileDraft>>,   // admin::form::Form, reused as is
    flash:    u32,                          // the bar's flash counter
    write:    Option<EffectId>,             // the save that is out
    username: Option<UsernameChange>,       // the modal, while open
    notice:   Option<ImageNotice>,          // a picked image that was refused (§9)
}
ProfileDraft {
    global_name: String, pronouns: String, bio: String,
    accent_color: Option<u32>,              // None: the default
    avatar: ImageValue, banner: ImageValue, // admin::form::ImageValue: Server(hash) | Picked(FileRef)
}
UsernameChange { draft: String, saving: bool, error: Option<String> }
```

`UserAction::Profile(ProfileAction)` with `Edit(ProfileField)`, `Reset`, `Save`,
`DismissNotice`, `Username(UsernameAction::{Open, Edit(String), Submit, Close})`.
`ApiRequest::UpdateProfile { patch: Box<UserPatch>, avatar: Option<FileRef>, banner:
Option<FileRef>, sudo: Option<SudoAnswer> }`, answered with
`ApiResult::ProfileSaved(Box<UserPrivate>)`. All appended to their enums.

### 6.2 Rules (each is a reducer or selector test)

**The form's life.** It exists while the settings screen shows the Profile tab, and for as
long as it is dirty. Opening the tab with no form builds one from `Session::user()`; leaving
the tab or the settings with a clean form drops it. Logging out or a session that expires
drops it and the username modal, whatever their state.

**Filling.** `global_name`, `pronouns`, `bio` from the user (empty when `null`),
`accent_color` as sent, `avatar` and `banner` as `Server(hash)`.

**Editing.** Text is kept as typed, cut at the field's maximum (32, 40, the bio's limit in
UTF-16 units). The form is dirty when the draft differs from the server's value after
trimming the three texts (the original compares the trimmed bio, `MyProfileTab.tsx:438`).

**Images.** A picked file is checked in the original's order (`AvatarUploader.tsx:135-223`),
with what the store knows (size and media type): larger than the account's
`avatar_max_size` → refused; `image/gif` or `image/apng` without `feature_animated_avatar`
→ refused; a media type outside the format list → refused; otherwise the draft holds
`Picked(file)`. A banner pick is accepted only when `feature_animated_banner` is granted
(the page does not offer the button otherwise). "Remove" sets `Server(None)`. A refusal sets
`notice` and leaves the draft alone. The store cannot tell an animated WebP from a still
one; that file is the server's to refuse (§9).

**Reset.** The draft becomes the server's value; the notice and the save error go.

**Save.** Nothing while a save is out or the form is clean. The patch holds only the changed
fields: a text trimmed, `Some(None)` when empty; `accent_color` as `Some(value)`; a removed
image as `Some(None)`; a picked image as the `avatar` / `banner` file of the request (the
runtime fills the member). The request goes out through the identity check's `send` only
for a username change (§6.4), plainly otherwise.

**Saved.** `ProfileSaved(user)`: `Session` takes the user, `Users` its public part,
`Profiles` forgets the own entries, the form settles (`Form::saved`: fields edited since
"Save changes" keep the user's value), the toast "Profile updated" shows.

**Failed.** The form keeps the draft and shows the message of §9 in the bar. A picked image
that the server refused stays picked; the user removes or replaces it.

**Changes from elsewhere.** `USER_UPDATE` while the form is open: `Form::resync` (a clean
form follows; a dirty one keeps the touched fields and follows on the others). The
`ProfileSaved` of this client's own save and the `USER_UPDATE` that follows it carry the
same user; the second is a no-op.

**The guard.** While the form is dirty, `OpenSettings(Some(other tab))`, `CloseSettings` and
the username modal's `Open` raise `flash` by one and do nothing else (`admin::form::guard`).
The reducer applies the guard before `UiState` sees the action. `OpenSettings(None)` and
`OpenSettings(Some(MyProfile))` always pass. Nothing else is guarded (§13 D5): if the
settings screen is left by another route (a notification click, a shortcut), the dirty draft
waits and is shown again, with the bar, when the Profile tab next opens.

### 6.3 The bio

A plain multi-line text of at most `max_bio_length` UTF-16 units (the server counts
JavaScript string length), with the counter the original shows. What the user types is what
is sent: Markdown and `<:name:id>` are written by hand. The preview card renders the draft
with the renderer the profile popout already uses for bios, so the user sees what others
will see. No emoji picker, no mention completion (§12).

### 6.4 Username change

Only when `Session::unique_usernames` (this instance: `features.account_identity ==
"username"`, `fluxer-proto/src/models/instance.rs:59-68`). On an instance with tags the row
shows the tag and no button (§12).

The modal holds one draft, starting as the current username. Two rules are computed as the
user types and shown with their state (`UsernameValidationRules.tsx`): "Between 1 and 32
characters" and "Letters (a-z, A-Z), numbers (0-9), and underscores (_) only". "Continue"
is refused while a rule fails or the trimmed draft equals the current username. Submitting
sends `UpdateProfile { patch: { username }, .. }` through `admin::sudo::send`:
`ApiRequest::is_sudo_capable` includes it, the server's `SUDO_MODE_REQUIRED` opens the
existing "Verify it's you" prompt, and the answer resends it
(`fluxer-core/src/admin/sudo.rs`). The identity check today reports back only to
`admin::guild` (`resume_held`, `release_held`, `sudo.rs:372-410`); it learns a second owner
so that a held username change is resumed, failed or abandoned in `profile_edit`.

Success: the modal closes, the toast "Username updated" shows, `Session` and `Users` take
the user. A refusal shows its message in the modal and keeps the draft; a cancelled
identity check closes nothing and shows nothing. The username modal can be opened only while
the form is clean (the guard), so the two requests never overlap.

### 6.5 Limits (`profile_edit::limits`)

`ProfileLimits { avatar_max: u64, animated_avatar: bool, banner: bool, bio_max: usize }`,
resolved from `Session::limits` with the account's `traits` and no guild features, by
`LimitResolver.resolve`'s rule (not finite or negative → the fallback; floored): fallbacks 10
MiB, 0, 0, 320. Without a limit document: the fallbacks. `banner` is `feature_animated_banner
> 0`: the original uses that one key for "may have a banner at all"
(`BannerUploader.tsx:128-131`), and so does the server.

## 7. Images

- **Picking**: "Change avatar" and "Change banner" open the file dialog through the injected
  `Dialogs` and name the file through `LocalFiles` (`fluxer-ui/src/files.rs:130-172`), the
  path the Overview tab uses (`guild/overview.rs`, `take_pick_request`). No source modal and
  no GIF picker (row 10).
- **Avatar, still image within the limit**: read through the injected reader and shown in
  the existing crop step (`dms/group_settings.rs`, `Crop`, `crop_view_titled`): round, 1:1,
  exported as PNG of at most 1024 px, with the original's title and description for
  `AssetType.AVATAR` (copied from `AssetCropModal.tsx`). "Skip" (offered as the existing step
  offers it, `can_skip`) puts the file as picked into the draft.
- **Avatar, GIF or APNG, when entitled**: no crop step; the file goes into the draft as
  picked and is sent **byte for byte**, as `data:image/gif;base64,…`. Nothing in the client
  decodes and re-encodes an animated image. (The original offers its crop step for animated
  images as well; what that does to their frames was not read, and no such editor is built,
  §12, §15.)
- **Banner**: no crop step; sent as picked, as the community banner is and as the original's
  "Skip" does. The preview card shows it cropped to the card's banner box (centre, cover),
  which is how every client will show it.
- **SVG and everything the store cannot judge** go as picked; the server decides.
- **Preview**: the picture of a picked or cropped file is kept by the page
  (`LocalFiles::preview`, the crop's export) and given to the preview card; it never enters
  the store.
- **Sending**: the runtime reads the file through its `UploadReader` and builds
  `data:<type>;base64,…` with the existing `image_data_uri`
  (`apps/fluxer/src/dailyuse_rt.rs:150-185`), always in the `data:` form so that `--record`
  redacts it.

## 8. UI (`fluxer-ui`)

**The settings screen.** While `profile_edit` is dirty, the header of the user settings
screen is the unsaved-changes bar of the community settings
(`screens/entity_settings/bar.rs`: "You have unsaved changes.", "Reset", "Save changes",
Save spinning while the save is out, the save error under the text, the 300 ms red flash on
a new flash count). Tab clicks, the close button and Escape go to the store as before and
are answered by the guard. The identity check's modal and the toasts are drawn above the
settings screen (today the modal is a layer of the main screen, `screens/main/mod.rs:1667`;
the task checks what the settings screen already shows above itself).

**The page** (`screens/settings/profile.rs`), the panel of section `profile-customization`:

```text
Profile customization
Edit your profile appearance and see a live preview

 Username                                  +--------------------------+
   ada                  [Change username]  | banner / accent colour   |
 Display name                              | (avatar)                 |
   [ Ada Lovelace                      ]   | Ada Lovelace             |
 Pronouns                                  | ada · she/her            |
   [ she/her                           ]   | bio …                    |
 Avatar                                    +--------------------------+
   [Change avatar] [Remove avatar]
 Banner
   [Change banner] [Remove banner]     or: Profile banners are not enabled on this instance.
 Accent color
   [#4641D9 ▾]  Customizes the border and banner color on your profile
 Bio                                                               212
   [ multi-line                        ]
```

The form column and the preview column are 2:1 with the preview at the right edge when the
page is at least 1024 px wide, stacked (form, then the preview centred) below that
(`MP/MyProfileTab.module.css:11-50`; gaps and sizes copied from it and from the uploaders'
CSS). Fields are `widgets::form` rows and `widgets::text_input`; the colour is
`widgets::color_field`, whose picker has the reset button (here: back to the default,
`null`). "Remove avatar" and
"Remove banner" show only when the draft has one. A refused image shows the original's
"Couldn't upload avatar" / "Couldn't upload banner" alert with the message of §9.

The section `profile-badges` stays a placeholder.

**The preview** is the profile popout's card (`screens/main/profile_popout.rs`, `card`) drawn
from `selectors::profile_edit::preview(app)`: the popout's model for the own user without a
guild, with the draft's name, pronouns, bio and accent colour over it, and the page's picture
of a picked avatar or banner in place of the server's. The own profile is fetched when the
tab opens (the existing fetch and cache) for what the user object does not carry (badges);
until it arrives the card shows what the user object has. Its buttons do nothing.

**The username modal** (`screens/settings/username_modal.rs`): title "Change your username",
the description "Usernames can only contain letters (a-z, A-Z), numbers (0-9), and
underscores. Usernames are case-insensitive.", the field, the two rules with their state, the
error line, "Cancel" and the original's primary button (copied from
`FluxerTagChangeModal.tsx`).

Goldens: `settings_profile` (clean), `settings_profile_dirty` (the bar, a picked avatar in
the preview), `settings_profile_narrow` (stacked), `settings_profile_no_banner` (the
sentence), `settings_profile_image_refused`, `settings_profile_flash`,
`profile_avatar_crop`, `username_modal`, `username_modal_error`. Pictures in goldens are
generated patterns.

## 9. Errors

| Situation | Where it shows | Text |
|---|---|---|
| picked avatar over the size limit | alert "Couldn't upload avatar" | "Avatar file is too large. Choose a file smaller than {size}." |
| picked banner over the size limit | alert "Couldn't upload banner" | "Banner file is too large. Choose a file smaller than {size}." |
| picked GIF or APNG avatar, not entitled | alert | the original's self-hosted wording, title "Animated avatars not available" (`AvatarUploader.tsx:160-215`, the branch without premium features) |
| picked file is not an image the client knows | alert | the original's `INVALID_IMAGE_TRY_ANOTHER` text |
| a picked file cannot be read when saving | the bar | the runtime's existing image failure (`image_data_uri`), as the Overview tab |
| the server refuses a field (too long, reserved name, blocked content, not entitled, wrong format, too large, changed too many times) | the bar's error line | the server's message, as joined by `fluxer-api` |
| 429 on the route | the bar | the client's existing rate-limit sentence (`admin::guild`'s `refusal_text`), with the wait |
| no network, 5xx | the bar | the existing sentences of the Overview form |
| username refused (taken, invalid, too many changes, set by the sign-in provider) | the modal's error line | the server's message |
| identity check wrong or cancelled | the identity check's modal | as today |

Per-field placement of server refusals (under the field instead of in the bar) is what #749
asks for the Overview form; the profile form joins it when that is built.

## 10. Privacy and safety

1. **No content in logs.** No `tracing` call takes the bio, the pronouns, the display name
   draft, a `data:` URI, base64, image bytes or a path. `UserPatch` and `UserPrivate` hide
   those members in `Debug` (§5.5); `FileRef` already hides its path. A test formats every
   new action, effect and state type with `{:?}` over a marked bio and path and asserts the
   marks are absent.
2. **Nothing leaves before "Save changes".** Picking, cropping and typing change the draft
   and the page's pictures only. One test asserts that no request is made between opening
   the tab and Save.
3. **The password** of the identity check passes through as it does today and is dropped;
   this sub-project adds no place that holds it.
4. **`--record`**: image members are recorded as `data:<type>,<redacted>`; the bio and the
   other texts are recorded as any text the server sends is (a recording is read before it
   becomes a fixture, `record.rs`). `--debug-info` gains nothing.
5. **Files** are read only by the runtime's reader and the UI's sanctioned services, only
   after the user picked them, and are not copied anywhere.
6. Server data never panics the client: a private user without the new members, with wrong
   types or with a hash of any shape reads as empty values.

## 11. Testing

- **`fluxer-proto`**: round trips of the fixtures; `null` versus absent for every patch
  member; `Debug` redaction.
- **`fluxer-api`** (wiremock): the body of `update_profile` for a text change, a removal, an
  image, a username with the identity check's answer; each error fixture classified.
- **`fluxer-devserver`** (driven with `fluxer-api`): every rule of §5.1 it mirrors, the
  events of §5.3, the pictures served.
- **`fluxer-core`**: one test per rule of §6.2 and §6.4; a property test that a sequence of
  edits, resets, saves, failures and `USER_UPDATE`s never sends a member the user did not
  change and never loses a field the user edited after pressing Save; the limits table; the
  guard table (action × dirty).
- **`fluxer-ui`**: model tests (what each message does, which rows show for which limits,
  the crop routing by file type) and the goldens of §8.
- **`apps/fluxer`**: the runtime carrying out `UpdateProfile` against the devserver (files
  read, body built, sudo merged), and the acceptance test of §2 end to end, in-process.
- **Only Charles**: `docs/acceptance/profile.md` on the real instance.

No test needs credentials, a display or the live instance.

## 12. Deferred

| Item | To | What it would need |
|---|---|---|
| Per-community profile (rows 2, 6, 14) | 7 | the selector, `GET /users/@me/profile?guild_id`, `PATCH /guilds/{g}/members/@me` with `avatar`, `banner`, `bio`, `pronouns`, `accent_color`, `profile_flags` (`pkg/schema/src/domains/guild/GuildRequestSchemas.ts:132-171`; `MemberUpdateRequest` has only `nick` today), the three image modes, `feature_per_guild_profiles`. The form, the page and the preview of this sub-project are written so that a guild key can be added. Built: see the community profiles spec (`2026-12-06-flaxative-community-profiles-design.md`, #1092). |
| Username with tags (row 4) | 7 | the tag field, `checkFluxerTagAvailability`, the reroll confirmation, `feature_custom_discriminator` |
| Time zone (row 8) | 7 | a time zone list and the privacy flags |
| Badge visibility (row 22) | 7 | the badge preview endpoint |
| Banner crop 17:6, cropping animated images (rows 12, 13) | 7 | a rectangular mode of `Crop`; a frame-preserving export |
| GIF picker as image source (row 10) | 7 | the picker in a modal, a download through the media proxy |
| Rich bio editor (row 16) | 7 | the composer in a form field |
| Account gates shown before the server refuses (row 21) | 7 | the account tier in `UserPrivate` |
| Per-field server errors | #749 | the field path in the API error |
| Limits with traits for the other callers (§5.4 gap 4) | follow-up | one helper, eight call sites |
| Account tab (row 25) | later sub-project | password change replaces the session token; its own design |

## 13. Deviations from the original (deliberate)

- **D1 — Only changed members are sent**, where the original sends six with every save.
- **D2 — The avatar's source is the file dialog**, not a modal offering upload or a GIF.
- **D3 — The banner is not cropped** and animated images are never cropped.
- **D4 — The bio is plain text** with a rendered preview. Superseded 2026-12-06 by the bio
  editor design (`2026-12-06-flaxative-bio-editor-design.md`, #1098).
- **D5 — The guard covers the settings screen's own navigation** (tabs, close, Escape), as
  the original's does, and a dirty draft survives leaving the screen by another route; the
  original's modal cannot be left another way.
- **D6 — The form is not disabled for unclaimed, unconfirmed or limited accounts**; the
  server's refusal is shown. This instance has no email and no such tiers in use
  *(unverified)*.
- **D7 — A username set by the sign-in provider** is not detected beforehand (the client
  does not read the instance's SSO settings); the server's refusal shows in the modal.
- **D8 — The own cached profile is also dropped on `USER_UPDATE`**, so a change made on
  another device shows in the own popout at once.

## 14. Parity plan

- New `docs/parity/profile.md`: every row of §3 with done / later (7) / not planned and its
  reason, the deviations of §13, the screenshots.
- `docs/parity/settings.toml`: `profile-avatar`, `profile-banner`, `profile-username`,
  `profile-display-name`, `profile-bio`, `profile-accent-color`, `profile-pronouns` → `done`,
  owner unchanged (`"7"`: this is a slice of sub-project 7, delivered early), with a note
  naming the page, the tests and any "Partial:" with its issue. `profile-type` and
  `profile-community-nickname` stay `planned` with a note (the nickname note says where
  "Change nickname" is today). The `account-*` entries are untouched.
- `fluxer-core/src/settings_tabs.rs`: no owner changes; the `settings_nav` test keeps
  agreeing with the list.
- `docs/parity/dailyuse.md` and `serveradmin.md`: the "Edit profile" rows lose any note that
  the tab is a placeholder.
- `xtask parity-check`: `profile.md` in `FEATURE_LISTS`; `"7"` is **not** added to
  `FINISHED`.

## 15. Risks and what could not be verified

- **No request was made to any server.** Everything in §5 is from reading the fork's source
  at ba98441b4. The fixtures are written by hand from it.
- **What `fluxer.forked.io` grants** (`feature_animated_avatar`, `feature_animated_banner`,
  `avatar_max_size`, `max_bio_length`, and whether by a rule without filters or by trait) is
  not known; the client follows whatever the instance's limit document says. If banners are
  not granted, the banner row is the sentence and nothing else (§17 Q7).
- **Whether the running server is at ba98441b4** for these routes was not checked.
- **What the original's crop step does with an animated image** (whether the result stays
  animated) was not read; the native client never crops one.
- **Animated WebP and AVIF** cannot be told apart from still ones by media type; the server
  refuses them when not entitled, after the upload.
- **The media type of a picked file** comes from `LocalFiles::describe` (extension or
  content); a GIF named `.png` may reach the crop step as a still image and lose its
  animation. Task 9 reads how `describe` decides and tests that case.
- **Whether the client remembers the sign-in name** anywhere (the login screen's last
  username, the keyring entry's label) was not traced; Task 6 does, and updates it on a
  username change if so.
- **The preview's fidelity** depends on the popout card's bio renderer handling everything a
  bio may contain; known gaps are #295 and #1003.
- **`UserPrivate.banner`** is `null` for an account without the entitlement even when a
  banner is stored; "Remove banner" is then not offered, which matches the original.
- **The user settings screen's layering** (whether it can show a modal and a toast above
  itself today) was not read; Task 7 owns it.
- **Unclaimed and limited accounts** (D6) were not exercised by anyone.
- **The 429 of the route** (20 per minute) was not exercised; the runtime's existing handling
  is assumed.

## 16. Issues

None is closed by this sub-project; no issue asks for it yet. Task 11 opens the `follow-up`
issues of §12. Related and left open: #216, #218 (profile surfaces), #749 (per-field errors),
#777 (the bar's small gaps).

## 17. Open questions for the owner (non-blocking; the recommended answer is what gets built)

- **Q1 — Per-community profiles in this pass.** Recommended: no. "Change nickname" for
  oneself is already in the member menu; a per-community avatar, banner and bio is about
  four more tasks (selector, three image modes, a second endpoint, the per-guild limit) and
  nobody has asked for it. Alternative: add them as a second phase of this plan.
- **Q2 — Username change in this pass.** Recommended: yes, in the form this instance uses
  (one field, your password to confirm). It costs two small tasks because the identity check
  exists. Alternative: leave it to "account and security" with the password.
- **Q3 — Password change.** Recommended: not here. It replaces the session token and
  belongs with the rest of the Account tab, designed as one piece.
- **Q4 — Cropping.** Recommended: the existing round crop for still avatars, with "Skip";
  banners and animated images sent as picked. Alternative: build the 17:6 banner crop now
  (one more task).
- **Q5 — The bio field.** Recommended: plain text with the rendered preview beside it.
  Alternative: wait for the composer to be usable inside a form. Superseded 2026-12-06 by
  the bio editor design (`2026-12-06-flaxative-bio-editor-design.md`, #1098).
- **Q6 — Time zone and badge switches.** Recommended: later; the profile works without
  them. Say so if you want your local time shown to others from the native client now (one
  more task).
- **Q7 — GIF avatars and banners on your instance.** The client only follows what the
  instance grants, and nothing in this work changes the server. Recommended: the first item
  of your checklist tells you what your instance grants; if banners or GIF avatars are off
  and you want them, that is a setting in the instance's admin panel, outside this repo.
- **Q8 — Leaving the settings with unsaved changes.** Recommended: as the original — the bar
  flashes and you stay; quitting the application discards the draft without asking.
  Alternative: ask before quitting.
- **Q9 — Your run.** Recommended: you run `docs/acceptance/profile.md` once on the real
  instance with a second client open (about fifteen minutes). Nothing in the build signs in
  anywhere.

## 18. Sources

The fork at ba98441b4: `MP/MyProfileTab.tsx` and `MP/my_profile_tab/*`,
`app/user/components/modals/FluxerTagChangeModal.tsx`,
`app/user/components/profile/ProfilePreview.tsx`,
`app/expressions/components/modals/AssetCropModal.tsx`,
`app/user/components/settings_utils/search_index/MyProfileIndex.ts`,
`api/user/controllers/UserAccountController.ts`,
`api/user/services/{UserAccountRequestService,UserAccountProfileService,UserAccountSecurityService,PartialUserChangePropagation}.ts`,
`api/user/{UserMappers,FluxerTagChangeRateLimit,UniqueUsernames}.ts`,
`api/infrastructure/{EntityAssetService,ImageUploadValidation,AssetEntitlementUtils}.ts`,
`api/guild/controllers/GuildMemberController.ts`,
`pkg/schema/src/domains/user/{UserRequestSchemas,UserResponseSchemas}.ts`,
`pkg/schema/src/primitives/{UserValidators,FileValidators}.ts`,
`pkg/constants/src/{AssetFormatPolicy,LimitConstants}.ts`, `pkg/limits/src/LimitDefaults.ts`,
`gw/presence/{presence,presence_update,presence_broadcast}.erl`, `gw/guild/guild_presence.erl`.

The native tree at ef5bcbade: `crates/fluxer-proto/src/{models/user.rs,models/moderation.rs,models/instance.rs,limits.rs}`,
`crates/fluxer-api/src/{users.rs,moderation.rs,error.rs}`,
`crates/fluxer-core/src/{users.rs,session.rs,profiles.rs,ui.rs,settings_tabs.rs,effect.rs}`,
`crates/fluxer-core/src/admin/{form.rs,guild.rs,sudo.rs}`, `crates/fluxer-core/src/chat/{port.rs,dms.rs}`,
`crates/fluxer-core/src/shell/notif_prefs.rs`,
`crates/fluxer-ui/src/{files.rs,screens/settings/mod.rs,screens/settings/account.rs}`,
`crates/fluxer-ui/src/screens/entity_settings/{bar.rs,guild/overview.rs}`,
`crates/fluxer-ui/src/screens/main/{profile_popout.rs,dms/group_settings.rs}`,
`apps/fluxer/src/{admin_rt.rs,dailyuse_rt.rs,record.rs}`,
`crates/fluxer-devserver/src/{shell.rs,http.rs,admin.rs,moderation.rs,sudo.rs}`,
`xtask/src/parity_check.rs`.

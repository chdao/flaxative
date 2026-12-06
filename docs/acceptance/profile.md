# Profile editing acceptance (a slice of sub-project 7)

The acceptance list of the Profile spec §2
(`docs/superpowers/specs/2026-11-20-fluxer-native-profile-design.md`, items 1–9): what the
automated suite covers, the checklist only Charles can run on the real instance with a second
client open, the known gaps (spec §15) and the open issues. Written by Profile 12 of
`docs/superpowers/plans/2026-11-20-profile.md` (issue #1077).

**Result: not accepted yet.** Everything an agent can check without an account is covered by
tests against fixtures and the devserver and is green locally. Every item still needs the
checklist below on `fluxer.forked.io`. Nothing here was run against the live instance, an
Electron client, or on Windows.

## What was tested

- **Commit:** `origin/profile` at `02cd2485` (Profile tasks 1–11 merged) plus this task.
- **By an agent, without credentials:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci` on Linux,
  which runs the tests below. Not set: `FLUXER_DESKTOP_TESTS` and `FLUXER_LIVEKIT_TESTS` (no
  test of this slice needs a display or a media server).

### The end-to-end tests

`apps/flaxative/tests/profile_edit_acceptance.rs` runs the whole client (the runtime, the store,
the gateway and REST over loopback, `profile_rt`) against the in-process devserver playing
`fixtures/scenarios/profile.toml`. The settings screen is driven as the window drives it: each
click is a `screens::settings::Message` through `apply_local` and `update_with`, and what the
screen asks of the shell is carried out as `flaxative_ui::app` does it, with a fake open dialog
and real files in a temporary directory (`LocalFiles::describe` names them, the picked file is
read, the cropped PNG is named with `LocalFiles::keep_pasted` and read back by the runtime).
The window's other views are read through their models (`screens::main::model`,
`screens::main::messages::model`, the popout's and the page's selectors). What the server took
is read from the devserver's own routes (`GET /users/@me`, the media routes) and from the
session's `--record` output.

| Test | What is asserted |
| --- | --- |
| `profile_editing_end_to_end` | The own popout offers "Edit profile", which opens Settings → Profile: the form holds the scenario's values, the tab asked for the own profile once (one `GET /users/{id}/profile` with the popout's), nothing sent. Display name, pronouns and bio typed: the bar shows, nothing sent. Another tab, the close button and Escape: each refused, the flash counter up by three, the draft untouched. Reset: clean; the tab switch works; back. Edit again, "Change avatar" through the fake dialog, the crop step (zoomed, "Save avatar"), an accent colour: the preview model shows the name, pronouns, bio, colour and the cropped picture; still nothing sent. Save: one `PATCH /users/@me` whose body holds exactly `accent_color`, `avatar` (a `data:` URI), `bio`, `global_name`, `pronouns`; `ProfileSaved` (the form settles); "Profile updated"; the session's user has the values; the devserver serves the cropped PNG byte for byte; the user area's avatar has the new hash; the member list row has the new name (from `GUILD_MEMBER_UPDATE`); the own popout opened again shows the new bio, name and pronouns. A GIF: no crop step, the served bytes equal the file, the hash starts with `a_`, the body is only the avatar. "Remove avatar": `{"avatar": null}`. A JPEG banner: served as picked. The step `other-device` while clean: the form follows (name, bio, colour, pronouns cleared); again while dirty (after saving another name): the touched bio keeps the user's text, the name follows, the bar stays. The step `ada-new-look`: her new name and avatar reach the store and her name the member list and message rows, with no request. A file over 10 MB: "Avatar file is too large…", the draft intact, nothing sent. A text file named `.png`: the server's refusal in the bar (400), the draft intact, no file name in the message. Avatars saved until `avatar_changes_allowed` (25 in 30 minutes) is spent: the server's message in the bar, the draft intact. "Change username" while dirty: the bar flashes, no modal. Clean: the modal; `taken_name`: the identity check (right password), then "This username is already taken."; `charlie_d`: the identity check again, a wrong password refused, the right one; "Username updated", the page, the session and the devserver agree. A mention-preference write and a pronouns save in flight together: two requests, each with only its own member, each settled by its own answer. Log out with a dirty draft: the draft is gone, never sent; log in again: a clean form with the session's values. |
| `without_the_grants` | On `profile_restricted.toml`: the page's limits grant no banner and no animated avatar (the banner row is "Profile banners are not enabled on this instance."), "Change banner" opens no dialog; a GIF avatar (under the 64 KiB limit) skips the crop and is refused with "Animated avatars not available" and the original's message before any request. |

Both run tests capture the log of the whole process (every level, one subscriber for the test
binary) and read their recording: the log holds no bio, no display-name draft, no picked file's
name or path, no `data:` URI, no base64 run and no password (a marked wrong password stands for
any typed one); the recording (`rest.jsonl`, `gateway.jsonl`) holds no picked file's name or
path, no image body, and no `password` that is not `<redacted>`. Saved texts are recorded as any
text the server sends is (spec §10.4), so the recording is not checked for the bio.

Deviations from the plan's wording, all in the test's header too:

- The username step runs the identity check before the taken name's refusal: the server (and
  the devserver) asks for it first, and a refusal hands no token back, so the free name asks
  again. So: taken name → right password → its message; free name → wrong, then right
  password → "Username updated".
- "The devserver's `GUILD_MEMBER_UPDATE` changed the member list row" is checked for the name.
  The rows' avatars do not follow (#1103, below); once it is fixed, the `ada-new-look` step
  should also check the rows' avatar hash (`5ad1c0de`). Ada's name in
  Forked is her nickname "ada", which wins over her display name; the test checks that the
  rows show what the store calls her and that her new display name is in the store.
- The own popout "shows the new bio at once" is checked by opening it again after the save: the
  save made the store forget the cached own profile, and the reopened popout has the new one.
- Log in again: the test checks that the new form is clean and equals the new session's user,
  whose `READY` has the profile saved before (the pronouns; #1104, fixed in the devserver).
- The `avatar_changes_allowed` step is reached on the main scenario (25 saves), not by a
  smaller limit.
- The runtime gained one accessor for the tests, `Handle::profile_script` (the devserver's
  `[[profile.remote]]` steps), beside `admin_script` and `chat_script`.

## Charles's checklist (the real instance)

Run it once with Flaxative and a second client (the Electron or web client) open, the second one
signed in as a friend who shares a community with you. About fifteen minutes. Keep the log
(`--debug-info` and the log file) for item 10.

1. **What the instance grants.** Open Settings → Profile. Note whether the "Banner" row has
   "Change banner" or the sentence "Profile banners are not enabled on this instance.", and
   whether a GIF avatar is accepted (item 4). Both come from the instance's limit document
   (`feature_animated_banner`, `feature_animated_avatar`, `avatar_max_size`, `max_bio_length`),
   set in the instance's admin panel; the client only follows them (spec §17 Q7).
2. **The form.** The page shows your current username, display name, pronouns, accent colour
   and bio, and the preview card beside it (below it in a narrow window). Type in each field:
   nothing is sent (the other client shows nothing), the bar "You have unsaved changes" appears
   on the first change, and "Reset" restores every field.
3. **Texts and colour.** Set a display name, pronouns, a bio with a link and some Markdown, and
   an accent colour; "Save changes": the bar goes, "Profile updated" shows. In the other
   client, without reloading: the new name in the member list and in chat; the profile popout
   shows the bio, the pronouns and the colour (it may need the popout reopened: other people
   fetch the profile when they open it).
4. **Avatar.** "Change avatar", pick a PNG or JPEG, crop it, "Save avatar", "Save changes":
   both clients show it, round, framed as you cropped it. Pick a GIF: the crop step opens;
   "Skip cropping" sends it as it is, a zoom and "Save avatar" shows "Cropping N%" and sends a
   cropped GIF that still animates (#1096); either animates on hover in the other client when
   the instance grants animated avatars; when it does not, the alert "Animated avatars not
   available" shows and nothing is sent. "Remove avatar", save: the default avatar comes back in both clients.
5. **Banner.** When the row has buttons: "Change banner", save; the other client's popout shows
   it, framed as cropped in "Crop profile banner" (17:6, #1096). "Remove banner" brings the colour back.
   When the row is the sentence, there is nothing to press.
6. **The guard.** With unsaved changes: another settings tab, the close button and Escape each
   flash the bar red and do nothing else. Quitting the application drops the draft without
   asking (spec §17 Q8).
7. **Username.** Save or reset first ("Change username" only flashes the bar while there are
   unsaved changes). "Change username": the modal with its two rules; enter a new name,
   "Continue", your password in "Verify it's you", "Username updated". The other client shows
   the new username. Sign out and sign in with the new username. The server allows five
   changes in three hours; spend a sixth only if you want to see its refusal.
8. **Another device.** With the Profile tab open and clean, change your bio in the other
   client (signed in as you, or on the web): the form follows. Then type in the display name
   field and change the bio again elsewhere: your display name text stays, the bio follows.
9. **Refusals.** A picture over the size limit ("Avatar file is too large…"), a text file
   renamed `.png` (the server's message in the bar), and, if you spend it, the sixth username
   change: each shows its message and leaves the draft as it was. Note the exact wording of
   each server refusal.
10. **Privacy.** Search the log (`--debug-info` output and the log file) for your bio, for the
    path or name of a picked file, and for long base64 runs: none should be there.
11. **Someone outside your communities.** Ask a friend who shares no community with you to
    keep your profile or your DM open: with you online, your new name and avatar reach them
    with your presence; with you invisible, only when something next carries your user (spec
    §5.3). Note what you see.
12. **Another member's change.** Ask the friend to change their avatar: in Flaxative, the
    member list row and their old messages keep the old picture until a restart (#1103); their
    name follows at once.

## Known gaps (spec §15)

- No request was made to any server: every exchange is from reading the fork's source at
  ba98441b4, and the devserver mirrors it. Whether the running instance is at that version for
  these routes was not checked.
- What the instance grants is not known; item 1 above tells.
- Animated WebP and AVIF are not told from still ones by the store; the server refuses them
  when not entitled, after the upload. A GIF named `.png` is told by its bytes on the page and
  skips the crop.
- `UserPrivate.banner` is `null` for an account without the entitlement even when a banner is
  stored; "Remove banner" is then not offered, as in the original.
- Unclaimed, unconfirmed and limited accounts (D6, #1099) were not exercised; the form stays
  enabled and the server's refusal shows.
- The route's 429 (20 per minute) was not exercised; the runtime's existing handling and the
  original's "You're being rate limited…" sentence are assumed.
- The rows of the member list and of old messages keep another member's old avatar (#1103).

## Open issues

- **Bugs found here:** #1103 (rows keep the old avatar), #1104 (devserver `READY`; fixed).
- **Follow-ups (spec §12, opened by Profile 11):** per-community profiles #1092, the tag form
  of the username #1093, time zone #1094, badge switches #1095, banner and animated crop #1096,
  the GIF picker as an avatar source #1097, the rich bio editor #1098, account gates #1099,
  limits with traits for the other callers #1100, the Account tab #1101; per-field errors #749;
  the bar's small gaps #777; related profile surfaces #216, #218; the bio renderer's gaps #295,
  #1003.
- **Questions (spec §17):** none is open as an issue; the recommended answers were built
  (Q1 no per-community profiles, Q2 username change in, Q3 no password change, Q4 the round
  crop with "Skip", Q5 plain-text bio, Q6 time zone and badges later, Q7 the instance's grants
  decide, Q8 leaving with unsaved changes is refused and quitting drops the draft, Q9 this
  checklist).

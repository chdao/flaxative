# Bio editor acceptance

"About me" in Settings → Profile is a rich field built from the message composer's parts:
Markdown highlighted as typed, custom emoji, friends and channels of the saved bio shown by
name, `:name` completion in a popup above the field, an emoji button that opens the emoji
picker's emoji tab, the counter inside the field, and the original's "About me is too long"
alert. A community's "About me" (Settings → Profile with a community chosen in "Profile type")
is the same field with the community's rules. Spec
`docs/superpowers/specs/2026-12-06-flaxative-bio-editor-design.md` (§2 is this list in short,
§17 what was built), plan `docs/superpowers/plans/2026-12-06-flaxative-bio-editor.md`, issue
#1098. The parity rows are in `docs/parity/profile.md` (Form (16), D4, Community (3), CP D5)
and `docs/parity/settings.toml` (`profile-bio`). Written by Bio editor Task 13.

**Result: not accepted yet.** Built and tested without the live instance on the branch
`feat-bio-editor` (Tasks 1–13). No server change: the bio is still one string in
`PATCH /users/@me` and `PATCH /guilds/{g}/members/@me`.

## What the automated suite covers

Everything runs against checked-in fixtures and `fluxer-devserver`; no test contacts an
instance.

- **The rich field's text** (`flaxative-core`, Task 1, `tests/rich_field.rs`): wire text to
  display text (`hydrate_table`: `<@id>` → `@tag`, `<#id>` → `#name`, `<:name:id>` →
  `:name:`; unknown ids, role mentions and tokens inside code left as written), the way back
  (`hydrate_then_wire_is_identity`), spans after any edit (`spans_survive_any_edit_sequence`,
  `an_edit_inside_a_span_drops_it`), `convert_raw` untrimmed, nothing panics on any input
  (`hydrate_never_panics`).
- **Completion outside any channel** (Task 2): the `:` trigger only, Unicode emoji, and custom
  emoji only with `feature_global_expressions`, at most ten.
- **The devserver** (Task 3, `crates/fluxer-devserver/tests/profile_bio.rs` and
  `profile_edit.rs`'s `rewriting_table`): the server's rewriting of the global bio's custom
  emoji to `:name:` (unknown emoji, or no grant), code untouched, after the length check; the
  member bio stored as sent. Scenarios `profile_bio` (granted) and `profile_bio_plain`.
- **The editor** (Tasks 4, 5, 11, `tests/bio_editor.rs`): filling never touches the draft
  (`filling_never_touches_the_draft`; the property test `editor_wire_equals_draft_bio`), an
  edit writes the wire text, a change from outside refills, the limit in wire units
  (`typing_at_the_limit_changes_nothing`, `a_paste_is_cut_in_wire_units`,
  `a_pick_that_does_not_fit_raises_the_alert`; the property test
  `no_sequence_passes_the_limit`), the revision of a refused edit
  (`a_refused_or_cut_edit_bumps_the_revision`), the popup, picks, the community scope
  (`owner_follows_the_scope`, `a_community_edit_writes_the_community_draft_only`,
  `community_limit_is_320`, `no_edit_while_the_community_loads`,
  `no_edit_without_per_guild_profiles`).
- **The selector** (Tasks 6, 11, `tests/bio_editor_selector.rs`): the counter, the
  placeholders (`community_placeholder_is_the_global_bio_by_name`), disabled and dimmed.
- **The text area for a form** (Task 7, `crates/flaxative-ui/tests/composer.rs`):
  `form_keys`, `bio_flavor_formats`, `form_metrics`, `form_placeholder_wraps_in_the_form_metrics`;
  the composer's own tests and goldens unchanged.
- **The picker's owner** (Task 8, `tests/expression_picker.rs`):
  `bio_pick_is_taken_with_its_owner`, `bio_pick_with_shift_keeps_the_picker_open`,
  `a_locked_cell_picks_nothing`, `pick_one_shows_the_emoji_tab_only`,
  `bio_picker_is_shown_only_on_the_profile_tab`.
- **The field** (Task 9, `tests/rich_field.rs`): the layout (`layout`), the counter's colour
  at 50 and 49, the keys, a new revision putting the store's text back
  (`a_new_revision_puts_the_stores_text_back`), disabled, dimmed, the error, the placeholder.
- **The page** (Tasks 10, 12, `tests/settings_profile_bio.rs`,
  `tests/settings_profile_community.rs`): typing sends `BioAction::Edited` and nothing else,
  the picker over the settings and the focus coming back, the picker closing with its page
  (`bio_picker_closes_with_its_page`, `a_scope_change_closes_the_bio_picker`), the Escape
  order (`escape_order_on_the_profile_page`), the alert, the popup above the field, Reset,
  the community field (`community_bio_is_the_rich_field`, `not_enabled_greys_the_field`,
  `the_placeholder_is_the_global_bio`); the search (`about_me_is_found_by_bio_and_about`).
  Goldens (lavapipe): `settings_profile_bio` (and `light_`), `settings_profile_bio_autocomplete`,
  `settings_profile_bio_picker` (and `light_`), `settings_profile_bio_picker_locked`,
  `settings_profile_bio_too_long`, `settings_profile_bio_near_limit`,
  `settings_profile_bio_error`, `settings_profile_community_bio`,
  `settings_profile_community_bio_placeholder`.
- **End to end** (`apps/flaxative/tests/bio_editor_acceptance.rs`, Task 13): the whole client
  against the devserver, "About me" typed into key by key, the picker played as the shell
  plays it: `markdown_and_emoji_round_trip`,
  `without_global_expressions_custom_emoji_are_rewritten`,
  `a_bio_from_elsewhere_keeps_its_mentions`, `another_field_saved_leaves_the_bio_alone`,
  `the_limit_holds_end_to_end`, `the_community_bio`, `the_log_holds_no_bio_text`.

## Charles's checklist

With Flaxative built from `settings` after the merge (or `feat-bio-editor`) on his instance,
and the web app open on the same account for "another client". About ten minutes. Each item
names the tests that cover it offline, or "Charles only".

1. **The field.** Settings → Profile: "About me" is a bordered field with a smiley button at
   its top right and the characters left under it; "You can use links, emoji, and
   Markdown." below. Click into it: the border lights. Covered: `layout`,
   `focus_lights_the_border`, `the_row_is_where_the_plain_field_was`; goldens
   `settings_profile_bio`, `light_settings_profile_bio`. **Charles only:** the look on his
   real profile, Dark and Light, and that a long bio scrolls inside the 100 px box with the
   cursor kept in view (spec §14: iced's editor at a fixed height was not seen on a real
   window).
2. **Markdown.** Type `**bold** and *italic*`: the words show bold and italic in the field
   with their markers; the preview card shows them rendered. Covered:
   `markdown_and_emoji_round_trip`, `bio_flavor_formats`. **Charles only:** the typing feel
   (no lag, the cursor where expected).
3. **Completion.** Type `:sm`: a popup above the field, as wide as it, lists emoji. Down,
   then Enter, inserts the highlighted one. Type `:sm` again and press Escape: the popup
   closes and the settings stay open; a second Escape closes the settings. Covered:
   `markdown_and_emoji_round_trip` (`:wa` → `:wav` → Studio's `wave`, Escape),
   `keys_with_the_popup`, `the_popup_is_above_the_field_with_its_width`,
   `escape_order_on_the_profile_page`; golden `settings_profile_bio_autocomplete`.
4. **The emoji button.** It opens the emoji picker with the emoji tab only. A click inserts
   the emoji at the cursor and closes the picker, and typing goes on in the field without
   clicking it again; with Shift held the picker stays open. Covered:
   `markdown_and_emoji_round_trip` (inserted at the cursor, the focus back),
   `a_pick_inserts_and_returns_focus`, `shift_pick_keeps_the_picker`,
   `pick_one_shows_the_emoji_tab_only`; golden `settings_profile_bio_picker`. **Charles
   only:** the picker over the settings on a real window (placed above the button, inside
   the window; its search field takes the keys; the focus really back in "About me").
5. **Custom emoji.** First tell which kind of instance his is: open the bio's emoji picker.
   If his communities' emoji are listed and can be clicked, the account has
   `feature_global_expressions` (granted); if the picker shows only Unicode emoji with a
   banner counting locked ones, it has not.
   - **Granted:** pick a community's emoji into the bio: it shows as `:name:` in the link
     colour in the field and as its picture in the preview; after "Save changes" the web app
     shows the picture in his profile. Covered: `markdown_and_emoji_round_trip` (the
     devserver keeps `<:wave:…>`; the field shows `:wave:` after the answer).
   - **Not granted:** custom emoji are locked in the picker and absent from the popup. A
     custom emoji typed raw (`<:name:id>`) and saved comes back as `:name:` text. Covered:
     `without_global_expressions_custom_emoji_are_rewritten` (the devserver rewrites as the
     server does), golden `settings_profile_bio_picker_locked`.
   - **Charles only:** the real server's rewriting on fluxer.forked.io, and other clients
     showing the picture.
6. **A bio from elsewhere.** In the web app, save a bio that mentions a friend (`@name`) and
   a channel (`#channel`). Flaxative's field shows `@name` and `#channel` (by name, link
   colour). Add a word in Flaxative and save: in the web app both still work. Covered:
   `a_bio_from_elsewhere_keeps_its_mentions` (a second client's save, `USER_UPDATE`, the
   tokens kept), `hydrate_table`, `hydrate_then_wire_is_identity`. **Charles only:** with the
   real web app.
7. **The limit.** Paste a long text: it is cut where the counter reaches 0 (a custom emoji
   counts as its whole `<:name:id>`). Typing more changes nothing, and the refused letters do
   not stay in the box. Picking an emoji then shows "About me is too long" / "Shorten your
   about me and try again." and inserts nothing; its button or Escape closes it. Save: the
   server takes it. Covered: `the_limit_holds_end_to_end`, `typing_at_the_limit_changes_nothing`,
   `a_paste_is_cut_in_wire_units`, `a_pick_that_does_not_fit_raises_the_alert`,
   `no_sequence_passes_the_limit`, `too_long_alert_texts_and_dismissal`; goldens
   `settings_profile_bio_too_long`, `settings_profile_bio_near_limit`.
   - **Refused letters taken back out of the box** (the store's revision: found while the
     field was built (Task 9) and fixed by Tasks 5 and 10; a refused key at the limit stayed
     in the box because the text box took the store's unchanged text for a late echo): `the_limit_holds_end_to_end`,
     `typing_past_the_limit_leaves_the_cut_text_in_the_box`,
     `a_new_revision_puts_the_stores_text_back`, `a_refused_or_cut_edit_bumps_the_revision`.
8. **Reset.** Change the bio, then "Reset": the saved bio is back, mentions and emoji by name
   again. Covered: `a_bio_from_elsewhere_keeps_its_mentions`, `reset_refills_the_field`,
   `refilled_when_the_draft_changes_from_outside`.
9. **Keys.** Select a word and press Ctrl+B: it is wrapped in `**`. Ctrl+I (`*`), Ctrl+U
   (`__`) and Ctrl+Shift+S (`~~`) likewise. Enter is a new line. Covered:
   `markdown_and_emoji_round_trip` (Ctrl+B), `form_keys`, `wrap_keys_change_the_text`.
   **Charles only:** on his keyboard layout.
10. **A community's bio.** Choose a community in "Profile type": "About me" is the same field
    over that community's bio, its counter against 320, its placeholder his global bio (by
    name); saving changes only that community's profile. On an instance without
    per-community profiles the field is greyed at half opacity and takes nothing. Covered:
    `the_community_bio`, `owner_follows_the_scope`, `community_limit_is_320`,
    `community_placeholder_is_the_global_bio_by_name`,
    `disabled_and_dimmed_without_per_guild_profiles`, `community_bio_is_the_rich_field`,
    `not_enabled_greys_the_field`, `the_placeholder_is_the_global_bio`,
    `a_scope_change_closes_the_bio_picker`; goldens `settings_profile_community_bio`,
    `settings_profile_community_bio_placeholder`. **Charles only:** that other members of
    that community see the new bio in his profile there.
11. **Nothing in the log.** After all of the above, Flaxative's log file holds none of the
    bio's words. Covered: `the_log_holds_no_bio_text` (and every test of
    `bio_editor_acceptance.rs` checks the whole log so far), `debug_hides_the_texts` (core
    and UI), `debug_hides_the_bio`.

Covered offline and worth a glance:

- **Saving another field leaves the bio alone.** Change only the pronouns and save: the bio,
  with its mentions and emoji, is not sent and stays as it was (`another_field_saved_leaves_the_bio_alone`,
  `filling_never_touches_the_draft`; Review Focus 1).
- **The server's refusal** under "About me" turns the border red and goes with the next edit
  (`the_bio_error_shows_under_the_field`, `error_border_and_text`,
  `the_bio_error_clears_on_an_edit`; golden `settings_profile_bio_error`).
- **Settings search:** "Bio", "About", "About me", "Description" and "Biography" find the row
  (`about_me_is_found_by_bio_and_about`).

## Known differences from the web app (spec §13)

Typing stops at the limit (the web app lets the counter go negative); emoji are `:name:` text
in the field (pictures in the preview); the picker opens above its button; a role mention
stays as written; a literal `:name:` of a saved bio becomes its emoji at the next edit; the
counter is monospace; a press on the label or on the empty part of the field does not focus
the text box.

## Follow-ups (to be opened as issues)

- **The inline message edit shows mentions by name** with `hydrate` (spec Q13; §1 non-goals).
- **The devserver's `READY` user lacks the profile fixture's bio, pronouns and accent colour**
  while `PATCH /users/@me` takes them as the current values (found by Task 13; spec §17).
- **A press on "About me" or on the field's empty part focuses the text box**, as in the
  original (spec §13 item 7).

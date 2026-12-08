# Flaxative — Bio editor design (a slice of sub-project 20, the parity remainder)

Date: 2026-12-06. Status: **built (Tasks 1–13, branch `feat-bio-editor`; §17 "As built"),
not yet accepted by Charles** (`docs/acceptance/bio-editor.md`). Written for Charles, who asked
for this sub-project; not reviewed by him before the build. Implementation starts without asking him again, so every open question has
a recommended answer that the plan builds on. They are listed in §15 so that he can overrule
any of them later.
Tracking issue #1098 ("Profile: rich bio editor (Markdown, emoji picker, mentions)"). Deferred
by the Profile spec (`2026-11-20-fluxer-native-profile-design.md` §3 row 16, §6.3, §12, §13 D4,
§17 Q5) and recorded as "Partial" in `docs/parity/profile.md` (rows 16 and D4) and in
`docs/parity/settings.toml` (`profile-bio`). The community profiles design
(`2026-12-06-flaxative-community-profiles-design.md`, #1092, §15 Q12) keeps the community bio
plain "until #1098 gives the global one an editor; both then change together". This design is
that editor, for both.

Decisions are marked like this:
- **[Charles]**: Charles decided it, and it is binding.
- **[our call]**: this design chose it. Charles may overrule it; §15 lists them all.

Paths:
- "Original" means the web client of the fork Charles runs, at `ba98441b4`, read only. Its
  paths are written `fork:` from the fork's root; `MP/` =
  `fork:fluxer_app/src/features/user/components/modals/tabs/`, `app/` =
  `fork:fluxer_app/src/features/`, `api/` = `fork:fluxer_api/src/api/`.
- "Upstream" is the upstream checkout at `652da9098`, read only, written `upstream:`. Its bio
  editor is a different component (§3.7). It was compared, not used: the fork is what the
  instance runs.
- Client paths are relative to `origin/settings` at `fc44a419e`.

Evidence: every claim about the original or the client was read in the source at those
commits. Line numbers are approximate (±2); an implementer re-reads the file before relying
on a value. Things nobody could verify without a machine or a server are marked
*(unverified)* and listed again in §14. Nothing was built or run to write this document, and
no instance was contacted.

---

## 0. Decided

Charles, 2026-12-06 **[Charles]**: the sub-project is to be done. Nothing else is decided by
him; everything below is **[our call]**.

In one paragraph: "About me" on Settings → Profile stops being a plain text box. It becomes a
field built from the message composer's parts: live Markdown highlighting, custom emoji and
mentions shown by name, `:name` completion, an emoji button that opens the emoji picker, the
character counter inside the field, and the original's "About me is too long" alert. The
preview card beside the form keeps rendering the result. The same field edits the community
bio once community profiles (#1092) have landed.

### Six findings that change the picture (read before §5)

1. **The original's bio editor completes emoji only.** The issue's title says "mentions",
   but the bio's input is created without a channel, and without a channel only the emoji
   trigger is allowed (`app/lexical/composer/LexicalRichInput.tsx:58-59, 136`;
   `useLexicalAutocomplete.ts:260`). Typing `@` or `#` opens nothing. Upstream says the same
   in other words (`allowedTriggers: ['emoji']`, `upstream:…/MyProfileTab.tsx:292`).
   - What "mentions" means in the original: a bio that already contains `<@id>`, `<#id>` or
     `<:name:id>` shows them by name in the field (`@tag`, `#channel`, `:name:`) and sends
     them back unchanged (`app/messaging/utils/MarkdownToSegmentUtils.ts:10-86`,
     `MP/MyProfileTab.tsx:282-297`). The rendered bio draws user and channel mentions
     (`RESTRICTED_USER_BIO_FLAGS` keeps both, `MarkdownParserFlags.ts:37-47`).
   - This design builds exactly that: no `@` or `#` completion (§15 Q1).
2. **Custom emoji in a bio need "global expressions".**
   - The client offers a custom emoji in the bio only when the account has the
     `feature_global_expressions` limit; otherwise the picker shows it locked and the
     completion leaves it out (`app/expressions/utils/ExpressionPermissionUtils.ts:68-106`,
     with no channel and no guild).
   - The server rewrites a custom emoji of the **global** bio to `:name:` when the emoji does
     not exist or the account lacks that limit
     (`api/user/services/UserAccountProfileService.ts:151-162`, `api/utils/EmojiUtils.ts:43-74,
     186-196`). It does not touch the **community** bio
     (`api/guild/services/member/GuildMemberOperationsService.ts:798-811`).
   - Flaxative already has the rule: `chat::expressions::usable(app, emoji, None)`
     (`crates/flaxative-core/src/chat/expressions.rs:1452-1503`).
3. **Flaxative's composer is not a widget one can drop into a form.** Its text and mention
   spans live in the store per channel (`chat::composer::Draft`, `composer.rs:84-100`), its
   view state (`Mirror`) is private to the composer screen
   (`crates/flaxative-ui/src/screens/main/composer/mod.rs:339-478`), its text area has the
   chat's size and keys built in (`widgets/composer.rs:234-262`), and its completion reads the
   channel's guild (`chat/autocomplete.rs:503-530`). "The composer usable inside a form field"
   (the issue's words) is therefore four small extractions, not one move (§8).
4. **The emoji picker already has a mode that picks one emoji for somebody else.** The custom
   status modal uses it (`expressions/mod.rs:423-444, 879-883`): the emoji tab alone, usability
   judged outside any channel, the pick handed back instead of going to the store. It has one
   owner today. The bio becomes the second (§5.5).
5. **The settings screen is not the main screen.** The picker is drawn by the main screen's
   layers (`screens/main/mod.rs:2762-2775, 3060-3080`); while the settings show, the shell
   draws only the settings (`crates/flaxative-ui/src/app.rs:834-848`). The picker needs a
   layer over the settings (§8.3).
6. **Nothing changes on the wire, and no runtime work is needed.** The bio is still one string
   in `PATCH /users/@me` (and, after #1092, in `PATCH /guilds/{g}/members/@me`). The devserver
   gains the server's emoji rewriting, which it leaves out today
   (`crates/fluxer-devserver/src/profile_edit.rs:43`).

## 1. Goal

On Settings → Profile, "About me" is a rich field:

- **Markdown is highlighted as typed**, as in the message composer: bold, italic, code, links,
  with the markers kept.
- **Custom emoji, user mentions and channel mentions of the saved bio show by name**
  (`:name:`, `@tag`, `#channel`) in the link colour, and go back to the server as they came.
- **`:na` completes emoji** in a popup above the field (Up, Down, Enter or Tab, Escape).
- **An emoji button** inside the field opens the emoji picker's emoji tab; a pick is inserted
  at the cursor; Shift keeps the picker open.
- **The counter** is inside the field, under the emoji button, and counts what will be sent.
- **A pick that would not fit** shows "About me is too long".
- **Ctrl+B, Ctrl+I, Ctrl+U and Ctrl+Shift+S** wrap the selection.
- The preview card renders the draft as before.

The same field edits the community bio (#1092) with the community's rules.

### Non-goals

- **`@` and `#` completion in the bio.** The original has none (finding 1; §15 Q1).
- **Emoji drawn as pictures inside the field.** The original's input draws emoji nodes as
  images; Flaxative's composer shows `:name:` in the link colour and Unicode emoji in the
  text font, because iced's editor holds no images (Text chat spec §15). The field does what
  the composer does. The preview card beside it shows the pictures.
- **The original's selection toolbar, link paste and blockquote helpers**
  (`SelectionFormattingToolbar.tsx`, `ComposerLinkPaste.ts`, `blockquoteLines.ts`). What
  Flaxative's composer text area does not do, the field does not do.
- **Showing mentions by name in the inline message edit.** It shows the wire text today
  (`composer.rs:702-714`). The conversion written here (§5.2) would serve it; that is a
  follow-up issue, not this work.
- **Stickers, saved media, GIFs or slash commands** in the bio. The original offers none
  (`allowMediaOptions: false`, `visibleTabs={['emojis']}`).
- **A new setting.** Nothing is added to the settings list.

## 2. Acceptance

Charles's checklist is `docs/acceptance/bio-editor.md`, written by the last task. In short:

1. Settings → Profile shows "About me" as a bordered field with a smiley button at its top
   right and the characters left under it, "You can use links, emoji, and Markdown." below.
2. Typing `**bold** and *italic*` shows the words bold and italic in the field, with their
   markers; the preview card shows them rendered.
3. Typing `:sm` opens a popup above the field with emoji. Down, then Enter, inserts the
   highlighted one. Escape closes the popup and does not close the settings.
4. The smiley button opens the emoji picker with the emoji tab only. A click inserts the
   emoji at the cursor and closes the picker; with Shift held the picker stays open. The
   cursor is back in the field afterwards.
5. On his instance (which grants or does not grant global expressions, §14): where granted,
   a community's emoji picked into the bio shows as `:name:` in the link colour and as its
   picture in the preview, and after "Save changes" other clients show the picture. Where
   not granted, custom emoji are locked in the picker and absent from the popup.
6. A bio saved from the web client with a mention of a friend and a channel shows `@name`
   and `#channel` in the field; saving another change keeps both working in the web client.
7. With the counter near zero, typing stops at 0 (the refused characters do not stay in the
   box), and picking an emoji shows "About me is too long" / "Shorten your about me and try
   again."; nothing is inserted.
8. "Reset" puts the saved bio back, and the field shows it by name again.
9. Ctrl+B with a word selected wraps it in `**`.
10. After #1092: with a community selected, the same field edits the community's bio, cut at
    320, greyed where the instance has no per-community profiles, its placeholder the global
    bio.
11. The log holds no bio text after all of the above.

## 3. The original, pinned down

### 3.1 The component (`MP/my_profile_tab/BioEditor.tsx`, `BioEditor.module.css`)

| Part | Value | Where |
|---|---|---|
| Label | "About me" (`ABOUT_ME_DESCRIPTOR`); a press on it focuses the field | `:194-212`, `app/user/utils/UserMessageDescriptors.ts:678` |
| Wrapper | `.textareaWrapper`: radius 0.5rem, border 1 px `--background-modifier-accent`; `:focus-within` → `--background-modifier-accent-focus`; with an error → `--status-danger`; a press on its empty part focuses the input | `app/ui/components/form/FormInput.module.css:159-176`, `BioEditor.tsx:222-240` |
| Input | `LexicalRichInput` with `channel={null}`, `markdown`, the bio's parser flags, `singleLine={false}`, `size="form"`, `maxLength={max}` | `:241-266` |
| Input metrics | 0.875rem text on 1.25rem lines (`.formSize`); `padding-inline-start: 1rem`; 0.625rem above and below; height fixed at 6.25rem (min = max), the text scrolls inside | `LexicalMessageComposer.module.css:26-30`, `BioEditor.module.css:28-43` |
| Placeholder | wraps (`--composer-placeholder-white-space: normal`), at 0.625rem / 1rem | the same |
| Actions column | right of the input, inside the border: `min-width: 3rem`, column, `space-between`, padding 0.625rem 0.75rem; the emoji button on top, the counter at the bottom | `FormInput.module.css:187-194`, `BioEditor.tsx:267-279` |
| Emoji button | 2rem square, radius 0.25rem, `SmileyIcon` 20 px `fill`, `--text-tertiary`, `--text-primary` on hover and while the picker is open; label "Open emoji picker" | `BioEditor.module.css:3-20`, `BioEditor.tsx:27, 163-176` |
| Picker | a popout at `bottom-end`, 8 px away, no animation, the emoji tab only; a pick inserts and closes unless Shift is held; focus returns to the input | `:140-162` |
| Counter | `max − length`, 0.75rem, `--text-tertiary`, `--status-danger` under 50 left; tooltip "{n} characters left" ("1 character left") | `app/ui/character_counter/CharacterCounter.tsx:28-48`, `CharacterCountMessages.ts:5-8` |
| Error | the form's `bio` message under the field, the border red | `:280-285` |
| Description | "You can use links, emoji, and Markdown.", 0.875rem, `--text-primary-muted`, 0.5rem above | `:288-290`, `BioEditor.module.css:22-26` |
| Keys | Ctrl+B `**`, Ctrl+I `*`, Ctrl+U `__`, Ctrl+Shift+S `~~`, while the field has focus | `app/messaging/hooks/useMarkdownKeybinds.ts:20-25`, `BioEditor.tsx:76` |
| Too long | an emoji insert that would pass the limit shows the generic error modal "About me is too long" / "Shorten your about me and try again." and inserts nothing | `:29-36, 106-112`, `app/lexical/composer/ComposerInsertion.ts:146-166` |

### 3.2 What the tab does with it (`MP/MyProfileTab.tsx`)

- **Two texts.** The tab keeps the display text with its segments and the wire text
  (`bioValue`, `bioSegments`, `bioActualValue`, `:251-253`). The form's `bio`, the dirty
  check, the counter and the preview all read the wire text
  (`:432-446, 961-962, 987`). Dirty compares trimmed texts (`:438`).
- **Hydration.** When the form is filled, reset or saved, the wire text is converted to
  display text and segments, and the input is rebuilt (`updateBioFromMarkdown`,
  `hydrationKey`, `:282-297, 385-390`).
- **Placeholder.** The original's long placeholder; in a community scope the global bio's
  display text when there is one (`:956-960`).
- **Limit.** `user.maxBioLength` (`:433`), the account's `max_bio_length`.

### 3.3 Wire to display (`app/messaging/utils/MarkdownToSegmentUtils.ts:10-86`)

One pattern, `<(@|#|@&)(id)>` or `<(a)?:(name):(id)>`, left to right:

| Wire | Shown as | Only when |
|---|---|---|
| `<@id>` | `@` + the user's tag | the user is known |
| `<#id>` | `#` + the channel's name | the channel is known and named |
| `<@&id>` | `@` + the role's name | a guild was given and has the role |
| `<:name:id>`, `<a:name:id>` | `:` + the emoji's current name + `:` | the emoji is known (any guild the user is in) |

Anything not known stays as written. Each replacement is a segment that remembers its wire
text.

### 3.4 Completion without a channel

- Only the emoji trigger (finding 1). Flaxative's trigger is the same pattern the composer
  uses: `:` and two or more of `[a-z0-9_+~-]` at the start of a word
  (`crates/flaxative-core/src/chat/autocomplete.rs:185-190`).
- Results: Unicode emoji and custom emoji, each kind switched by the two "expression
  autocomplete" preferences; no stickers, no saved media
  (`useLexicalAutocomplete.ts:453-465`,
  `app/messaging/utils/AutocompleteOptionBuilders.ts:309-347`).
- Custom emoji pass `filterEmojisForAutocomplete` with no channel: usable only with global
  expressions (finding 2).
- A typed `:name:` becomes the emoji when it names a usable one
  (`LexicalRichInput.tsx:99-102`).
- The popup is placed `top-start` of the field's wrapper and takes its width
  (`app/channel/components/Autocomplete.tsx:199-212`, `BioEditor.tsx:254`).

### 3.5 The limit

The original counts the wire text in JavaScript string length (UTF-16 units). The fork's
input does **not** stop typing at the limit: the counter goes negative and red, and the
server refuses the save with `CONTENT_EXCEEDS_MAX_LENGTH` under `bio`
(`UserAccountProfileService.ts:146-150`). Only emoji inserts are checked first (§3.1 "Too
long"). Upstream's textarea has a `maxLength`.

### 3.6 The server

- Global bio: 1–`max_bio_length` units, 25 changes per 30 minutes, custom emoji rewritten
  (finding 2), blocklist. Community bio: 1–320, the same rate limit per guild, blocklist, no
  rewriting, dropped silently without per-community profiles (community profiles spec §3.5).
- The answer carries the bio as stored. A rewritten emoji therefore comes back as `:name:`.

### 3.7 Upstream, for comparison

Upstream's `BioEditor.tsx` is a `<textarea>` (`Textarea` with `minRows={4}`, `maxRows={4}`,
`showCharacterCount`) with the legacy textarea completion and segment manager wired by the
tab (`useTextareaAutocomplete`, `useTextareaPaste`, `useTextareaEmojiPicker`,
`upstream:…/MyProfileTab.tsx:284-303`). Same triggers, same picker, same strings. It has no
Markdown highlighting. Nothing in this design depends on it.

### 3.8 How it differs from the message composer

| | Message composer | Bio field |
|---|---|---|
| Channel | the channel's | none |
| Triggers | emoji, mention, channel, commands, media | emoji |
| Enter | sends | new line |
| Up in an empty text | edits the last message | moves the cursor |
| Parser flags | standard | no headings, code blocks, role or everyone mentions, subtext, tables, alerts |
| Size | 1rem | 0.875rem on 1.25rem |
| Height | grows | fixed, scrolls |
| Limit | counter near the limit, too long becomes a file | counter always, inserts refused |
| Picker | four tabs, above the buttons | emoji tab, beside its own button |
| Attachments, reply, typing, slowmode, drafts kept on disk | yes | none |

## 4. What Flaxative has (inventory)

| Area | What is there | Where |
|---|---|---|
| Bio row | a label with the counter beside it, `text_input::multiline` (plain, four rows), the description | `crates/flaxative-ui/src/screens/settings/profile.rs:1773-1806` |
| Bio in the store | `ProfileDraft.bio: String` (what is sent), `ProfileField::Bio(String)` cut with `cut_utf16(text, limits.bio_max)`; dirty and the request trim it | `crates/flaxative-core/src/profile_edit/{mod.rs:147-170, 318, form.rs:38-75, 84-97, 295}` |
| Page selector | `ProfilePage.{bio, bio_length, limits, locked, errors}`; `preview` puts the trimmed draft bio on the card | `crates/flaxative-core/src/selectors/profile_edit.rs:22-58, 406-510` |
| Bio rendering | `rich_text::parse_bio` with the original's bio flags; `profile_popout::bio_view` resolves users and channels, draws emoji as images | `crates/flaxative-ui/src/widgets/rich_text/mod.rs:77-99`, `screens/main/profile_popout.rs:1057-1113` |
| Draft model | display text, cursor, `MentionSpan`s (`User`, `Role`, `Channel`, `Everyone`, `Here`, `Emoji`) | `crates/flaxative-core/src/chat/composer.rs:82-126` |
| Span upkeep | `replace`, `adjust_spans`, `clamp_boundary`, private to the composer | `composer.rs:1435-1514` |
| Display to wire | `content::convert(text, spans, rules)`: spans to wire, typed `:name:` to emoji, emoticons when the rule says so, code and links untouched, **trimmed** | `crates/flaxative-core/src/chat/content.rs:86-145` |
| Wire to display | none (the inline edit shows the wire text) | `composer.rs:702-714` |
| Completion | `detect`, `build`, `emoji` (the channel's guild only), `insertion`, `AutocompleteState`, `AutocompleteAction` | `crates/flaxative-core/src/chat/autocomplete.rs`, `chat/port.rs:221-228` |
| Usability | `usable(app, emoji, channel: Option<Snowflake>)`; `emoji_picker(app, query, &PickerFilter { channel_id })` | `chat/expressions.rs:1452-1503, 1653` |
| Text area | `widgets::composer::{text_area, binding, KeyContext, Key, Wrap, with_placeholder, cursor_offset, position_of}`; size 16, the message line height | `crates/flaxative-ui/src/widgets/composer.rs` |
| View state of a text box | `Mirror` (the editor, the store's text, the echoes), private | `screens/main/composer/mod.rs:337-478` |
| Highlighting | `composer::highlighter` (Markdown formats, mention spans in `--text-link`) | `screens/main/composer/highlighter.rs` |
| Popup | `composer::autocomplete::view(app, model, guild, media, on_select)` | `screens/main/composer/autocomplete.rs` |
| Picker | `expressions::State::{open_pick_one, pick_one, take_picked}`, one owner; `place` puts it above its anchor, inside the window | `screens/main/expressions/mod.rs:209-227, 423-444` |
| Shell | the settings branch of the view; the picker's scroll, focus and Escape housekeeping | `crates/flaxative-ui/src/app.rs:834-848, 2394-2399, 2755-2768, 3122` |
| Alert on the page | the refused-picture alert drawn by `profile::over` | `screens/settings/profile.rs:1077-1170` |
| Icon | `IconName::Smiley` (`smiley-fill`) | `crates/flaxative-ui/src/theme/icons.rs:83` |
| Search | the row "About me" with its description; keywords "Description", "Biography" | `screens/settings/search.rs:295`, `search_keywords.rs:149-150` |
| Devserver | the profile rules; "emoji rewriting of the bio … not served" | `crates/fluxer-devserver/src/profile_edit.rs:1-45` |
| Goldens showing the row | `settings_profile`, `_dirty`, `_flash`, `_image_refused`, `_narrow`, `_no_banner`, `_unclaimed`, `_local_time`, `light_settings_profile` (and the name-style and community-tag scenes if the row is in their frame) | `fixtures/golden/` |

## 5. The design

### 5.1 Two texts, one of them the draft

The form's `bio` stays what it is: **the wire text**, the string that is sent and that the
server answers with. The dirty check, the request, the rebase on `USER_UPDATE`, the preview
and `ProfileField::Bio` do not change.

Beside it the store keeps a **bio editor**: the display text, the cursor, the spans, the
popup's state and the "too long" flag. One editor serves the form of the profile scope
(`Global`, or a community after #1092).

One invariant ties them **[our call]**:

> After every event, the editor's remembered wire text equals the bio of its form's draft
> (the account's bio when there is no form). When it does not, the editor is filled again
> from that bio.

- An edit through the field converts the display text and writes the result into the draft.
  The two agree, so nothing is refilled.
- "Reset", a save's answer, a `USER_UPDATE` that changes a clean form, a change of scope, a
  logout, and a plain `ProfileField::Bio` (tests, other callers) change the draft from
  outside. The editor is refilled: by name, the cursor at the end, the popup closed. This is
  the original's `hydrationKey`. It is also refilled afresh each time the Profile tab opens
  (`bio::refill` on `OpenSettings`), so names learnt since (a friend, a channel) show.
- Every refill, and every edit the store answers with a text other than the one typed (an
  edit refused or cut at the limit), bumps the editor's **revision**; the text box takes the
  store's text whenever the revision changes (§5.4).
- A bio the server rewrote (finding 2) comes back through the save's answer and shows as the
  server stored it.

### 5.2 Filling: wire to display

`rich_field::hydrate(wire, names)` is §3.3:

- `<@id>` → `@tag` with a `User` span, when the user is known. The tag is what "Mention"
  puts in the composer (`selectors::profile::user_tag`).
- `<#id>` → `#name` with a `Channel` span, when the channel is known and named.
- `<:name:id>` / `<a:name:id>` → `:current name:` with an `Emoji` span, when the emoji is
  known (`Expressions::emoji_guild`), usable or not.
- Everything else stays as written, including `<@&id>` **[our call]**: a bio does not render
  role mentions, so showing a role by name in the field would promise what the profile does
  not show.
- Nothing inside inline code or a code fence is touched (the rule `content::convert` has for
  the way back, `content.rs:167-208`).

Filling then converting back gives the same wire text for every span. Text between spans is
converted as typed text is (§5.3), so a literal `:smile:` in a saved bio becomes the emoji
with the user's next edit. That is what typing `:smile:` means in this client; the saved bio
is not changed until the user edits (§14).

### 5.3 Editing: display to wire

The wire text is `content::convert` without its final trim (a new `convert_raw`; `convert`
becomes `convert_raw(..).trim()`), with these rules:

- spans become their wire form;
- a typed `:name:` becomes a Unicode emoji, or a custom emoji **usable outside any channel**
  (`usable(app, emoji, None)`: all the user's guilds' emoji with global expressions, none
  without);
- **no emoticon conversion**: the original converts emoticons only when it builds a message
  request (`app/messaging/utils/MessageRequestUtils.ts` is the one caller of
  `EmoticonConversionUtils`); the profile tab does not.

Untrimmed, so that the counter and the cut behave for plain text exactly as today
(`counter_counts_utf16` keeps passing). Trimming stays where it is: the dirty check and the
request.

### 5.4 The limit **[our call]** (§15 Q3)

The limit is `limits.bio_max` UTF-16 units of **wire** text (in a community scope
`min(bio_max, 320)`, community profiles spec §5.3).

- **Typing and pasting never pass it.** When an edit's wire text is too long, the inserted
  run is shortened from its end, one character at a time, until the wire text fits; when
  nothing fits, the edit is dropped. The store's revision goes up and the field shows the
  store's text again on the next frame, whatever the box showed. (The text box's echo rule
  alone, `Mirror::sync`, is not enough: a refused edit leaves the store's text equal to one
  the box saw before, which the rule takes for a late echo, and the refused characters
  stayed in the box. Found while the field was built; §17.) This is today's behaviour of the
  plain field (`cut_utf16`), kept. The fork lets the text run over and leaves the refusal to
  the server.
- **A pick that does not fit inserts nothing and raises the alert** "About me is too long" /
  "Shorten your about me and try again.", from the popup or the picker, as the original.
  The alert is the page's existing alert (`profile::over`), dismissed by its button or
  Escape.
- The counter is `max − wire length`, never negative. Under 50 left it is in the danger
  colour. Its tooltip is "{n} characters left" / "1 character left".

### 5.5 The emoji button and the picker

- The button reports its bounds; the shell opens the picker in its pick-one mode **for the
  bio**: the emoji tab alone, the grid of `emoji_picker(app, query, &PickerFilter {
  channel_id: None })`, locked cells and the premium banner as that model gives them.
- A click on a usable emoji sends `BioAction::Emoji`. Without Shift the picker closes and the
  field takes the keyboard focus back; with Shift it stays open.
- The picker is placed by the existing `place` (above its anchor, right edges aligned, kept
  inside the window) **[our call]**. The original opens it below the button; the bio row is
  near the bottom of the page and the picker is 690 px high, so "below" would be pushed back
  up by the window on most screens anyway.
- It closes when the tab or the settings are left, when the profile scope changes, at a
  logout and an account switch, and on Escape (before anything else of the page).
- The pick-one mode gets an owner: `PickOwner::{CustomStatus, Bio}`. The custom status modal
  keeps its behaviour (no Shift, the modal's close closes the picker).
- A pick into the bio does **not** count towards emoji frecency, as a custom status pick does
  not **[our call]**.

An inserted emoji goes in at the cursor the way the composer's `PickEmoji` inserts it
(`composer.rs:435-456`): a Unicode emoji as its characters, a custom one as `:name:` with its
span.

### 5.6 Completion

- Trigger: `autocomplete::detect` restricted to `Trigger::Emoji`. `@`, `#`, `/` and `+:` do
  nothing.
- Results: `autocomplete::emoji` for "outside any channel": Unicode emoji when
  `autocomplete_default_emojis`, custom emoji usable outside any channel when
  `autocomplete_custom_emojis`, frecency first, at most ten.
- Up and Down wrap, Enter or Tab picks, Escape dismisses until the trigger text changes: the
  composer's rules (`composer.rs:587-632`).
- The popup is the composer's (`composer::autocomplete::view`), above the field, as wide as
  the field, `composer::POPUP_OFFSET` away.

### 5.7 Keys

`KeyContext` gains `form` **[our call]**. In a form field:

| Key | Does |
|---|---|
| Enter | a new line (the popup's pick while it is open) |
| Tab | the popup's pick while it is open, else the editor's |
| Up, Down | the popup's while it is open, else the cursor's; never "edit last message" |
| Escape | dismisses the popup; with none open it is the window's (§5.8) |
| Ctrl+B, Ctrl+I, Ctrl+Shift+S | wrap, as in the composer; Ctrl+I also in a blank field |
| Ctrl+U | wraps in `__` (the composer leaves Ctrl+U to the member list, which the settings do not have) |
| Ctrl+V, Shift+Insert | paste text (never an image) |
| Ctrl+Backspace, Ctrl+Delete | delete by words, as in the composer |

### 5.8 Escape, in order

On Settings → Profile: the bio's popup, the bio's picker, the "too long" alert, then what the
page has today (the crop step, the refused-picture alert, the settings).

### 5.9 Highlighting

`composer::highlighter` with a bio flavour **[our call]**: bold, italic, inline code, links
and the spans; no heading, no subtext and no code-fence look, because a bio renders none of
them (§3.8). Underline, strikethrough and spoilers keep their markers and the plain look, as
in the composer.

### 5.10 Disabled and errors

- A locked form (`ProfilePage.locked`: unclaimed, unconfirmed, messaging paused) disables the
  field: no input, no focus border, the emoji button inert, the counter shown.
- In a community scope without per-community profiles the field is disabled and drawn at
  half opacity, its placeholder too (community profiles spec §5.5). It is also disabled
  while the community's profile loads.
- The server's refusal under `bio` shows under the field and turns the border to the danger
  colour; it goes with the next edit of the bio, as today (`FieldErrors::clear`).

### 5.11 The community bio (after #1092)

The editor's owner follows the profile scope. In a community scope:

- it fills from the community draft's bio and writes it into the community draft (as
  `CommunityField::Bio(wire)` would, dropping the community form's refusal under `bio`),
  never the global draft; it edits nothing while the community's profile loads or without
  per-community profiles (the server would drop the bio);
- the limit is `min(bio_max, 320)`;
- usability is still "outside any channel" **[our call]** (§15 Q2): the original passes no
  channel and no guild here either, so a community's own emoji are locked in its own bio
  without global expressions;
- the placeholder is the global bio's **display** text when there is one, else the long
  placeholder (§3.2);
- role mentions stay as written (§5.2).

#1092 had merged before this work started (`c92467cdd`), so Tasks 11 and 12 landed on the
same branch.

## 6. Protocol

Nothing new. `UserPatch.bio` and (after #1092) `MemberProfilePatch.bio` carry the wire text.

The devserver gains the server's rewriting for the **global** bio (finding 2): outside inline
code and code fences, `<:name:id>` and `<a:name:id>` become `:name:` when the emoji is in no
guild of the scenario or the account has no `feature_global_expressions`. The answer and the
`USER_UPDATE` carry the rewritten bio. The member bio is stored as sent.

## 7. Privacy

- No bio text, display or wire, in a log or a `Debug` output. `RichField`,
  `BioEditor`, `BioAction` and `BioEditorModel` print lengths (`profile_edit::TextLen`).
- `--record` is unchanged: it records what the server sends, the bio among it, and a
  recording is read before it becomes a fixture (Profile spec §10 item 4).
- A picked emoji is recorded by id or name; that is not private.

## 8. Architecture

```
flaxative-core      chat::rich_field: RichField, the span upkeep (moved from the composer),
                    hydrate
                    chat::content: convert_raw
                    chat::autocomplete: emoji results outside any channel, emoji_trigger
                    profile_edit::bio: BioEditor, BioAction, the invariant, the limit
                    selectors::profile_edit: bio_editor
flaxative-ui        widgets::composer: Mirror (moved, public), text metrics, KeyContext.form
                    composer::highlighter: the bio flavour
                    expressions: PickOwner
                    widgets::rich_field: the form field
                    screens/settings/profile.rs: the bio row; app.rs: the picker over the settings
fluxer-devserver    the bio's emoji rewriting
```

No new crate, no new dependency, no new effect, no runtime change.

### 8.1 Core types

```rust
// chat/rich_field.rs
pub struct RichField { pub text: String, pub cursor: usize, pub mentions: Vec<MentionSpan> }  // Debug: lengths
impl RichField {
    pub fn edited(&mut self, text: &str, cursor: usize);          // spans follow the change
    pub fn insert(&mut self, range: Range<usize>, insert: &str, kind: Option<MentionKind>);
    pub fn wire(&self, rules: &ConvertRules) -> String;           // content::convert_raw
}
pub struct Names<'a> { /* users, channels, expressions */ }
pub fn hydrate(wire: &str, names: &Names<'_>) -> RichField;       // cursor at the end

// profile_edit/bio.rs
pub enum BioOwner { Global, Community(Snowflake) }                // Default: Global
pub struct BioEditor {                                            // Debug: lengths
    pub owner: BioOwner,
    pub field: RichField,
    wire: String,                                                 // the invariant's side; wire()
    pub autocomplete: AutocompleteState,
    pub too_long: bool,
    pub revision: u64,                                            // refills, refused or cut edits
}
pub enum BioAction {                                              // Debug: lengths
    Edited { text: String, cursor: usize },
    Autocomplete(AutocompleteAction),
    Emoji(EmojiRef),
    DismissTooLong,
}
// appended: ProfileAction::Bio(BioAction); ProfileEdit gains `pub bio: BioEditor`
```

`profile_edit::reduce` gains one input, `bio::Env` (the users, channels, guilds, expressions
and chat settings the store already holds), for filling, for the conversion rules and for the popup's
results. After its match it calls `bio::sync`, which keeps the invariant of §5.1.

### 8.2 The selector

```rust
// selectors/profile_edit.rs
pub struct BioEditorModel {                                       // Debug: lengths
    pub text: String, pub cursor: usize,
    pub spans: Vec<Range<usize>>,                                 // for the highlighter
    pub length: usize, pub max: usize,                            // UTF-16 units of wire text
    pub placeholder: String,
    pub disabled: bool, pub dimmed: bool,
    pub error: Option<String>,
    pub autocomplete: Option<AutocompleteModel>,
    pub too_long: bool,
    pub revision: u64,                                            // BioEditor::revision
}
pub fn bio_editor(app: &App) -> BioEditorModel;
```

`ProfilePage.bio` and `bio_length` stay (the wire text and its length) for the callers that
read them.

### 8.3 UI

- `widgets::rich_field` draws §3.1 from a `BioEditorModel` and its own `State` (a `Mirror`
  and the last revision it took in), and answers with messages: an edit, a key, a popup
  pick, the emoji button's bounds. It knows nothing of profiles; its texts (label,
  description) are arguments, the placeholder is the model's. `with_popup` floats the popup
  above the field's box.
- Escape in the field with no popup open is the window's (`profile::Outcome::Escape`).
- `screens/settings/profile.rs` owns the state, turns the messages into
  `ProfileAction::Bio(..)`, and asks the shell for the picker (`Outcome::BioPicker(bounds)`).
- The shell (`app.rs`) draws `expressions::over` above the settings while the picker's owner
  is the bio, routes its messages through the main screen's existing update, turns a taken
  pick into `ProfileAction::Bio(BioAction::Emoji(..))`, and gives the focus back to the
  field. The picker's and the popup's emoji pictures are in the wanted set while the page
  shows.

## 9. The pieces, one by one

### 9.1 Strings, word for word

"About me"; "You can use links, emoji, and Markdown."; "Open emoji picker"; "About me is too
long"; "Shorten your about me and try again."; "{n} characters left"; "1 character left";
the placeholder "Doc, I'm from the future. I came here in a time machine that you invented.
Now, I need your help to get back to the year 1985." (existing `profile::BIO_PLACEHOLDER`).

### 9.2 Measures

Wrapper: radius 8, border 1 px. Input: 14 px text on 20 px lines, 16 px left, 10 px above
and below, 100 px high. Actions column: at least 48 px wide, padding 10 × 12. Emoji button:
32 px square, radius 4, icon 20 px. Counter: 12 px on 16 px lines, monospace as today,
danger under 50. Description: 14 px, 8 px above. Colours are the theme tokens named in §3.1.

### 9.3 The devserver

`profile_edit.rs` gains `rewrite_bio_emoji(bio, known: &dyn Fn(u64) -> bool,
global_expressions: bool)` and the `[profile] global_expressions` key; scenarios
`profile_bio.toml` (global expressions granted; the community "Studio" with `wave` and the
animated `party` beside Forked's emoji; a saved bio with Markdown, a mention of ada,
`<:wave:…>` and #general in the user's profile fixture) and `profile_bio_plain.toml` (not
granted). The devserver's `READY` user does not carry that saved bio (§17).

## 10. Testing

Every test uses the devserver or fixtures. No instance is contacted.

| Layer | How |
|---|---|
| `flaxative-core`, `rich_field` | `hydrate` table: each row of §3.3, unknown ids left alone, the role left alone, tokens inside code left alone, two tokens in a row, multi-byte text around them. Property tests: `hydrate` never panics on any string; for any wire text made only of known tokens and text without `:`, `hydrate(w).wire(rules) == w`; spans stay in order, inside the text and on character boundaries after any sequence of `edited` and `insert`. The composer's existing tests pass unchanged after the span helpers move. |
| `flaxative-core`, `content` | `convert_raw` keeps leading and trailing white space; `convert == convert_raw.trim()` on the existing fixtures. |
| `flaxative-core`, completion | `emoji_trigger` accepts `:sm`, refuses `@a`, `#a`, `/a`, `+:sm`; results outside a channel: Unicode only without global expressions, every guild's emoji with them, each preference switch, at most ten. |
| `flaxative-core`, the editor | The invariant after every action and event of the profile reducer (property test over sequences of edits, picks, Reset, Save and its answer, `USER_UPDATE`, tab changes: `editor.wire == draft bio`). An edit writes the wire text into the draft and makes the form dirty; an edit back makes it clean. The limit: typing at the limit changes nothing; a paste is cut to what fits, measured in wire units with a custom emoji in the text; a pick that does not fit sets `too_long` and changes nothing; `DismissTooLong`. The popup: opens on `:sm`, Up and Down wrap, Select inserts and closes, Dismiss holds until the text changes. A picked custom emoji is `:name:` with a span and `<:name:id>` in the draft. The refusal under `bio` clears on an edit. Debug shows no text. |
| `flaxative-core`, selector | `bio_editor`: length and max, the spans, the placeholder, disabled when locked, the popup's sections, `too_long`. |
| `fluxer-devserver` | the rewriting table of §6; code spans untouched; the answer and `USER_UPDATE` carry the rewritten bio. |
| `flaxative-ui`, text area | `binding` in a form: each row of §5.7; the composer's key tests unchanged. `Mirror` keeps its tests where they move. |
| `flaxative-ui`, picker | owner `Bio`: a pick is taken with its owner, Shift keeps it open, a locked cell picks nothing; owner `CustomStatus` behaves as before; `shown` for the bio only on Settings → Profile. |
| `flaxative-ui`, the field and the page | layout tests on placed bounds: the emoji button top right inside the border, the counter under it, the input 100 px high, the popup above with the field's width; the counter's colour at 50 and 49; the button's message carries its bounds; typing sends `BioAction::Edited` and nothing else; a store cut puts the store's text back in the box; the alert's texts; the Escape order; disabled states. |
| Acceptance | `apps/flaxative/tests/bio_editor_acceptance.rs` (`devserver` feature): items 2–10 of §2 from user actions to the devserver's state and back, with `profile_bio`, `profile_bio_plain`, `community_profile` and `community_profile_off`, and the captured log of the whole run holds no bio text (item 11). |

## 11. Screenshot scenes

New goldens (`BIO_EDITOR_SCREENS` in `screenshot_suite.rs`, a row each in
`docs/screenshots/README.md`), drawn on lavapipe in the CI image:

| Golden | Shows |
|---|---|
| `settings_profile_bio` | the field with Markdown, a mention and a custom emoji by name in the link colour, the smiley button, the counter; the preview rendering it; `light_` twin |
| `settings_profile_bio_autocomplete` | `:sm` typed, the popup above the field, the second row highlighted |
| `settings_profile_bio_picker` | the emoji picker (emoji tab only) beside the button, over the settings; `light_` twin |
| `settings_profile_bio_picker_locked` | the same without global expressions: custom emoji locked, the banner |
| `settings_profile_bio_too_long` | the alert over the page |
| `settings_profile_bio_near_limit` | the counter in the danger colour at 12 left |
| `settings_profile_bio_error` | the danger border and the server's message under the field |
| `settings_profile_community_bio` | after #1092: a community's bio in the field, its placeholder variant in a second scene `…_placeholder` |

**Redrawn** (the row's look changes: the counter moves into the field, the button appears):
every existing golden that shows the "About me" row. As built, the row is inside the frame of
only `settings_profile_community_tag`, `settings_profile_name_style_personal` and
`light_settings_profile_name_style_personal` (redrawn in `e61d7b184`); in the other Profile
scenes of §4's last row it is below the frame. No other golden changed.

## 12. Parity

| File | Row | To |
|---|---|---|
| `docs/parity/profile.md` | Form (16) | done: the rich field, with the goldens above; Partial: emoji as `:name:` in the field (pictures in the preview), typing stops at the limit |
| `docs/parity/profile.md` | D4 | "The bio is the rich composer": done; the line about plain text removed |
| `docs/parity/settings.toml` | `profile-bio` | note rewritten: the rich field, the tests, no "Partial: plain text" |
| `docs/parity/profile.md` (after #1092) | the community bio's row | the rich field |
| the Profile spec §13 D4, §17 Q5; the community profiles spec §15 Q12 | | a line "Superseded 2026-12-06 by the bio editor design" |

**Settings search.** No new row: the emoji button is not a setting, and the original's index
has one entry for the bio (`profile-bio`: label "Bio", keywords "About me", "Description",
"Biography", "About"; `app/user/components/settings_utils/search_index/MyProfileIndex.ts:235-241`).
The existing row stays, and "Bio" and "About" are added to its keywords so that all five
words find it (`search_keywords.rs:150` has two of them today).

## 13. Deviations from the original (deliberate)

1. **Typing stops at the limit** (§5.4). The fork lets the text run over.
2. **Emoji are text in the field** (`:name:` in the link colour), pictures in the preview
   (§1 non-goals), as in Flaxative's composer.
3. **The picker opens above its button**, not below (§5.5).
4. **A role mention stays as written in the field** (§5.2).
5. **A literal `:name:` of a saved bio becomes its emoji with the next edit** (§5.2), because
   Flaxative converts typed shortcodes when it builds the wire text, not as each is typed.
6. **The counter is monospace**, as it is on the page today.
7. **A press on the label or on the field's empty part does not focus the text box** (§3.1:
   the original's does). Found as built (§17); a follow-up.

## 14. Risks and what could not be verified

- **Whether Charles's instance grants `feature_global_expressions`** is not known and was not
  looked up. Without it, the visible gain is Markdown highlighting, Unicode emoji from the
  picker and the popup, and mentions by name; custom emoji stay locked, as in the original.
  Acceptance item 5 covers both cases.
- **iced's `text_editor` at a fixed height** scrolling its text and keeping the cursor in
  view *(unverified)*: the plain field grows today. If it does not scroll well, the field is
  given the four-row minimum and grows, and the parity row says so.
- **The round trip of a bio written elsewhere** (§5.2): text between tokens is converted
  again on the first edit. A bio containing a literal `:name:` of a Unicode emoji changes
  there. The property test pins everything else.
- **The picker over the settings** is a new layer in the shell. Its focus, scroll and Escape
  housekeeping exist for the main screen; the layout tests and the scene cover the settings,
  and Charles's acceptance item 4 is the first real check.
- **The original's exact popup offset and the picker's flip behaviour** were read from the
  component's props, not observed in a browser.
- **The community part** depends on #1092's types (`ProfileScope`, `CommunityField::Bio`)
  landing as its plan describes them. If they land differently, Tasks 11 and 12 adapt; the
  editor itself does not.

## 15. Decisions (recommended answers; Charles may overrule any of them)

The plan builds on the recommended answer of each. None blocks the build.

- **Q1 — `@` and `#` completion in the bio** **[our call]**. Recommended: none, as the
  original (finding 1); existing mentions show by name and survive. Alternative: complete
  friends and known channels. It is one more task (the trigger filter and a member source
  without a channel), and a deviation.
- **Q2 — Custom emoji in a community bio** **[our call]**. Recommended: the original's rule,
  usable only with global expressions (§5.11). Alternative: allow the community's own emoji
  in its own bio; the server stores them and that community's members can see them.
- **Q3 — At the limit** **[our call]**. Recommended: typing and pasting stop at the limit,
  as the page does today; a pick that does not fit shows the original's alert (§5.4).
  Alternative: the fork's way, a negative red counter and the server's refusal on save.
- **Q4 — One editor in the store, tied to the draft by an invariant** **[our call]** (§5.1).
  The draft stays the wire text, so the form machine, the guard, the bar and #1092's form are
  untouched.
- **Q5 — The picker opens above the button** **[our call]** (§5.5), with the existing
  placement.
- **Q6 — The field looks like the original's**: the counter moves from beside the label into
  the field, under the emoji button **[our call]**. Every Profile golden that shows the row
  is redrawn.
- **Q7 — The bio flavour of the highlighter** **[our call]** (§5.9): no heading, subtext or
  code-fence look.
- **Q8 — Ctrl+U underlines in the field** **[our call]** (§5.7), as the original.
- **Q9 — No frecency for a bio pick** **[our call]** (§5.5).
- **Q10 — Role mentions stay as written** **[our call]** (§5.2).
- **Q11 — The community bio waits for #1092** **[our call]** (§5.11): Tasks 11 and 12 start
  when its branch has merged into `settings`; everything else ships without it.
- **Q12 — The devserver learns the emoji rewriting** **[our call]** (§6), so that the
  acceptance test sees what the server does.
- **Q13 — A follow-up issue, not this work**: the inline message edit showing mentions by
  name with `hydrate` (§1 non-goals).
- **Q14 — His run.** Recommended: he runs `docs/acceptance/bio-editor.md` once on the real
  instance with a web client open (about ten minutes). Nothing in the build signs in
  anywhere.

## 16. Sources

The fork at `ba98441b4`: `MP/MyProfileTab.tsx`, `MP/my_profile_tab/{BioEditor.tsx,
BioEditor.module.css}`, `app/lexical/composer/{LexicalRichInput.tsx, useLexicalAutocomplete.ts,
ComposerInsertion.ts, LexicalMessageComposer.module.css}`,
`app/messaging/utils/{MarkdownToSegmentUtils.ts, AutocompleteOptionBuilders.ts,
markdown/MarkdownParserFlags.ts}`, `app/messaging/hooks/useMarkdownKeybinds.ts`,
`app/expressions/utils/ExpressionPermissionUtils.ts`, `app/emoji/state/Emoji.ts`,
`app/channel/components/Autocomplete.tsx`,
`app/ui/character_counter/{CharacterCounter.tsx, CharacterCountMessages.ts}`,
`app/ui/components/form/FormInput.module.css`,
`app/user/utils/UserMessageDescriptors.ts`,
`app/user/components/settings_utils/search_index/MyProfileIndex.ts`,
`api/user/services/UserAccountProfileService.ts`, `api/utils/EmojiUtils.ts`,
`api/guild/services/member/GuildMemberOperationsService.ts`.

Upstream at `652da9098`: `MP/MyProfileTab.tsx`, `MP/my_profile_tab/BioEditor.tsx`.

The client at `fc44a419e`: `crates/flaxative-core/src/{chat/composer.rs, chat/content.rs,
chat/autocomplete.rs, chat/expressions.rs, chat/port.rs, profile_edit/mod.rs,
profile_edit/form.rs, selectors/profile_edit.rs, app.rs}`,
`crates/flaxative-ui/src/{app.rs, widgets/composer.rs, widgets/text_input.rs,
widgets/rich_text/mod.rs, screens/main/composer/{mod.rs, highlighter.rs, autocomplete.rs},
screens/main/expressions/mod.rs, screens/main/mod.rs, screens/main/profile_popout.rs,
screens/main/modals/custom_status.rs, screens/settings/{mod.rs, profile.rs, search.rs,
search_keywords.rs}, theme/icons.rs}`, `crates/flaxative-ui/tests/screenshot_suite.rs`,
`crates/fluxer-devserver/src/profile_edit.rs`, `docs/parity/{profile.md, settings.toml}`,
`CLAUDE.md`, the Profile spec, the voice messages spec and plan (for their form), the
community profiles spec and plan on branch `spec-1092`, issue #1098.

## 17. As built (2026-12-07)

Built on `feat-bio-editor` (cut from `settings` after #1092's community profiles had merged,
`c92467cdd`), Tasks 1–13 of the plan, each merged `--no-ff`. Charles's checklist is
`docs/acceptance/bio-editor.md`. The sections above are corrected where the build differs
(§0 status, §2 item 7, §5.1, §5.4, §5.5, §5.10, §5.11, §8.1–§8.3, §9.3, §10, §11, §13 item 7);
this section lists every difference from the plan and the commits.

### 17.1 Commits

| Task | Commit (merge) | What |
|---|---|---|
| spec, plan | `ab6247721` (`8124ee6e0`) | this design and the plan |
| 2 | `4c8141646` (`4b753a45d`) | emoji completion outside any channel |
| 1 | `1acee3224` (`f76dbb5c4`) | `chat::rich_field`, `hydrate`, `convert_raw` |
| 7 | `a53092074` (`a6e8254dd`) | the composer's text area serves a form field |
| 8 | `53df25196` (`3e97be751`) | the picker's pick-one mode names its owner |
| 4 | `80ab4c911` (`03288a079`) | the editor's types and actions |
| 3 | `5a16c0cd5` (`dfd12cb2e`) | the devserver's rewriting, two scenarios |
| 6 | `ebc1dcc36` (`69af110ea`) | the selector |
| 9 | `c7062866b` (`3b4417c40`) | `widgets::rich_field` |
| 5 | `0309c6c2b`, `b67d1da34` (`5fb8cdab5`) | the reducer; the revision |
| 11 | `f8cda354c` (`8c758e2aa`) | the community bio in the store |
| 10 | `fcaa0275f` (`5ee438cf2`), goldens `e61d7b184` | the page's bio row, the picker over the settings |
| 12 | `9cdc1d940` (`f193f6c25`) | the community form's bio row |
| 13 | this commit | the acceptance test, the checklist, parity, this section |

### 17.2 Differences from the plan, by task

- **Task 1.** `replace` moves spans by the range it knows instead of guessing it from the
  common prefix and suffix: the guess left two overlapping spans when an insert sat beside an
  identical span (`a_pick_beside_the_same_emoji_keeps_both_spans`). An emoji span keeps the
  wire's name and form (still or animated), so a renamed emoji goes back as it came.
  `hydrate` also keeps as written any token whose name the way back would not see as a span
  (inside markup or a link the display text forms, or under a typed `:shortcode:`), so that
  filling never damages a token.
- **Task 2.** `autocomplete::Place::{Channel, Anywhere}`, `emoji_results(app, place, query)`,
  `usable_custom_emoji_anywhere` and `AutocompleteState::follow`; `emoji` takes a `Place`,
  the composer's caller passes `Place::Channel`. Task 5 added
  `emoji_results_anywhere(guilds, expressions, settings, session, query)`, which needs no
  `App`, for the reducer.
- **Task 3.** As §9.3 now says: the signature takes `&dyn Fn(u64) -> bool`, the grant is the
  scenario key `[profile] global_expressions` (default off, as on the server), and the
  rewriting runs after the length check, as `UserAccountProfileService.ts:146-162`.
- **Task 4.** `BioEditor.wire` is private with a `wire()` accessor (tests build an editor from
  `default()`); `bio::Env` also holds `guilds` (Copy); the stubs were `pub(crate)`. The
  model's placeholder started empty (the long one lived in the UI's `profile::BIO_PLACEHOLDER`).
- **Task 5.** The **revision** (`BioEditor::revision`, `BioEditorModel::revision`): it goes
  up at every refill and whenever the store answers an edit with another text (refused or
  cut). Task 9 found that a refused edit left the refused characters in the box (the echo
  rule of §5.4); the fix is the revision here and its use in Task 10. `bio::refill` runs when
  the settings open on the Profile tab. `form::set_bio` is the one place the draft's bio is
  written. Bio actions were ignored in a community scope until Task 11.
- **Task 6.** `BIO_PLACEHOLDER` gained a core copy in `selectors::profile_edit`; the model's
  text is the editor's.
- **Task 7.** `Metrics` has a fourth member, `wrap_placeholder`; `Metrics::CHAT` and
  `Metrics::FORM` carry `text_area` and `with_placeholder` as methods, and the free functions
  stay the chat's (no change to the composer's callers). `Mirror` is public in
  `widgets::composer` with a `content()` accessor and a `Debug` of lengths. The bio flavour
  of the highlighter is `Flavor::Bio`, chosen through the highlighter's `Settings.flavor`.
- **Task 8.** As planned: `PickOwner::{CustomStatus, Bio}`, `pick_owner()`, `take_picked`
  hands back the owner; `pick_one()` stays as `pick_owner().is_some()`.
- **Task 9.** `rich_field::{State, Message, Outcome, update, Texts, view, popup}`; the editor
  is fixed at 100 px (so the placeholder wraps over its lines), not the four-row fallback of
  §14. **No focus from a press on the label or the wrapper's empty part** (§13 item 7). The
  dimmed placeholder stayed at full opacity until Task 12.
- **Task 10.** `rich_field::with_popup`, `POPUP_ID` and `view_static`; `State` keeps the last
  revision and takes the model's text and cursor whenever it changes, even when equal to a
  text it showed (`a_new_revision_puts_the_stores_text_back`). `profile::Message::BioField`,
  `Outcome::BioPicker` and `Outcome::Escape` (Escape in the field without a popup is the
  window's). The UI's own `BIO_PLACEHOLDER` went; the model's is used. The picker closes with
  the tab, the settings, a logout and an account switch. `BIO_EDITOR_SCREENS` lists the
  scenes. The goldens redrawn are those of §11.
- **Task 11.** As §5.11 now says: the editor edits nothing while the community's profile
  loads, nor without per-community profiles; an edit drops the community form's refusal
  under `bio`; the selector is disabled while loading or locked, disabled and dimmed without
  per-community profiles.
- **Task 12.** `Metrics::with_placeholder_at(alpha)` draws a dimmed field's placeholder at half
  opacity. A change of "Profile type" closes the bio's picker (`profile::bio_picker_stays`,
  checked by the shell after every snapshot). Task 12 also changed the parity rows
  Community (3) and CP D5; Task 13 the rest (Form (16), D4, `profile-bio`).
- **Task 13.** `apps/flaxative/tests/bio_editor_acceptance.rs`: seven tests (the plan's six
  and `the_community_bio`), typed into the real text box key by key, the picker played as the
  shell plays it. **Found:** the devserver's `READY` user (and `GET /users/@me`) lacks the
  profile fixture's bio, pronouns and accent colour, while `PATCH /users/@me` takes the
  fixture's values as the current ones, so saving the fixture's own bio again changes nothing
  and answers without a bio. The scenario's saved bio therefore never reaches the form; the
  tests save a bio of their own from a second client first (which is also checklist item 6:
  a bio from elsewhere arrives by `USER_UPDATE` and refills the clean form). Left as a
  follow-up: the real server's `READY` carries the bio. No product code changed.

### 17.3 Still unverified

§14's points that only the real instance or a real window can settle stay with Charles's
checklist: whether his instance grants `feature_global_expressions` (item 5 says how to
tell), the fixed-height editor's scrolling on a real window (item 1), the picker's placement
and focus over the settings (item 4), and the server's rewriting (item 5).

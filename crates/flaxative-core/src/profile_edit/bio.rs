//! "About me" as a rich field (Bio editor spec §5, §8.1): the display text with its spans,
//! the completion popup and the "too long" alert, kept beside the profile form.
//!
//! The form's draft keeps the **wire** text (spec §5.1): the dirty check, the request, the
//! rebase and the preview read it as before. The [`BioEditor`] is extra state that remembers
//! the wire text it last wrote or was filled from; after every event [`sync`] fills it again
//! from the draft's bio whenever the two differ (the invariant of spec §5.1).
//!
//! - [`sync`] fills the editor from the draft's bio (or the account's, without a form) by
//!   name, the cursor at the end, the popup closed; filling never writes the draft.
//! - [`reduce`] turns the field's edits into wire text ([`rules`]: custom emoji usable outside
//!   any channel, no emoticons) and writes it into the draft, within [`limit`] UTF-16 units of
//!   wire text (spec §5.4, Bio editor plan Decision 7): a growing edit's inserted run is cut
//!   until it fits, a pick that does not fit raises the alert and inserts nothing.
//! - The `:name` popup completes emoji only, as outside any channel (spec §5.6).
//!
//! The owner follows the profile scope (spec §5.11, Bio editor plan Task 11): in a community
//! scope the editor fills from the community draft's bio and writes it, within
//! `min(bio_max, 320)`; custom emoji are still usable as outside any channel (spec Q2). It
//! edits nothing while the community's profile loads, nor without per-community profiles
//! (the server would drop the bio).
//!
//! No text reaches `Debug`: every type here prints lengths
//! ([`TextLen`](super::TextLen)).

use std::fmt;
use std::ops::Range;

use flaxative_i18n::msg;

use crate::channels::Channels;
use crate::chat::autocomplete::{
    self, AutocompleteState, Trigger, emoji_trigger, insertion, usable_custom_emoji_anywhere,
};
use crate::chat::composer::{MentionKind, MentionSpan};
use crate::chat::content::{ConvertRules, utf16_len};
use crate::chat::expressions::Expressions;
use crate::chat::port::{AutocompleteAction, EmojiRef};
use crate::chat::rich_field::{Names, RichField, hydrate};
use crate::chat::settings::ChatSettings;
use crate::guilds::Guilds;
use crate::selectors::profile::user_tag;
use crate::session::Session;
use crate::users::Users;

use super::community::{CommunityDraft, ProfileScope};
use super::form::{cut_utf16, set_bio};
use super::{ProfileEdit, TextLen, limits};
use crate::admin::form::Form;
use fluxer_proto::{MEMBER_BIO_MAX, Snowflake};

/// The alert's title (`fork:fluxer_app/src/features/user/components/modals/tabs/
/// my_profile_tab/BioEditor.tsx:29-32`).
pub const TOO_LONG_TITLE: &str = msg!("About me is too long");
/// The alert's text (`BioEditor.tsx:33-36`).
pub const TOO_LONG_BODY: &str = msg!("Shorten your about me and try again.");

/// Whose bio the editor edits: the account's, or (Community profiles, #1092) a community's;
/// it follows [`ProfileEdit::scope`] (spec §5.11).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BioOwner {
    #[default]
    Global,
    Community(Snowflake),
}

/// The bio's rich field (spec §5.1, §8.1).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct BioEditor {
    /// The bio the editor edits.
    pub owner: BioOwner,
    /// The display text, its cursor and its spans.
    pub field: RichField,
    /// The wire text the editor last wrote into the draft or was filled from: the
    /// invariant's side (spec §5.1).
    wire: String,
    /// The `:name` completion popup.
    pub autocomplete: AutocompleteState,
    /// "About me is too long": a pick did not fit (spec §5.4).
    pub too_long: bool,
    /// One more each time the store answers the text box with a text other than the one it
    /// typed (an edit refused or cut at the limit) and each time the field is filled again.
    /// The text box takes the store's text and cursor when it changes, even when that text is
    /// one it showed before (its echo rule would otherwise keep the refused characters).
    pub revision: u64,
}

impl BioEditor {
    /// The wire text the editor last wrote into the draft or was filled from: after every
    /// event, the draft's bio (spec §5.1).
    #[must_use]
    pub fn wire(&self) -> &str {
        &self.wire
    }
}

impl fmt::Debug for BioEditor {
    /// Lengths, never the texts (the popup's query included).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BioEditor")
            .field("owner", &self.owner)
            .field("field", &self.field)
            .field("wire", &TextLen(&self.wire))
            .field("autocomplete", &AutocompleteDebug(&self.autocomplete))
            .field("too_long", &self.too_long)
            .field("revision", &self.revision)
            .finish()
    }
}

/// The popup's state without its trigger's query (the text typed in the bio).
struct AutocompleteDebug<'a>(&'a AutocompleteState);

impl fmt::Debug for AutocompleteDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AutocompleteState")
            .field("selected", &self.0.selected)
            .field("dismissed", &self.0.dismissed)
            .field("trigger", &self.0.trigger.is_some())
            .finish()
    }
}

/// What the bio's field does (spec §8.1).
#[derive(Clone, PartialEq, Eq)]
pub enum BioAction {
    /// The text box now shows `text`, the cursor at byte `cursor`.
    Edited { text: String, cursor: usize },
    /// A move in the completion popup.
    Autocomplete(AutocompleteAction),
    /// An emoji picked in the emoji picker, inserted at the cursor.
    Emoji(EmojiRef),
    /// The "About me is too long" alert was closed.
    DismissTooLong,
}

impl fmt::Debug for BioAction {
    /// Lengths, never the texts; a picked emoji by id or name (not private, spec §7).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Edited { text, cursor } => f
                .debug_struct("Edited")
                .field("text", &TextLen(text))
                .field("cursor", cursor)
                .finish(),
            Self::Autocomplete(action) => f.debug_tuple("Autocomplete").field(action).finish(),
            Self::Emoji(emoji) => f.debug_tuple("Emoji").field(emoji).finish(),
            Self::DismissTooLong => f.write_str("DismissTooLong"),
        }
    }
}

/// What the editor reads of the store (Bio editor plan Decision 6): for filling the field by
/// name, for the conversion rules and for the popup's results. Borrowed at the call of
/// [`profile_edit::reduce`](super::reduce).
#[derive(Clone, Copy)]
pub struct Env<'a> {
    pub users: &'a Users,
    pub channels: &'a Channels,
    pub guilds: &'a Guilds,
    pub expressions: &'a Expressions,
    pub settings: &'a ChatSettings,
}

/// The longest bio, in UTF-16 units of wire text: the account's `bio_max`, and in a
/// community scope at most the member schema's 320 (spec §5.11; `CommunityRights::bio_max`).
pub(crate) fn limit(state: &ProfileEdit, session: &Session) -> usize {
    let max = limits(session).bio_max;
    match owner(state) {
        BioOwner::Global => max,
        BioOwner::Community(_) => max.min(MEMBER_BIO_MAX),
    }
}

/// The conversion rules of the bio (spec §5.3): a typed `:name:` becomes a Unicode emoji or a
/// custom emoji usable outside any channel; no emoticon conversion.
pub(crate) fn rules(session: &Session, env: &Env<'_>) -> ConvertRules {
    ConvertRules {
        custom_emoji: usable_custom_emoji_anywhere(env.guilds, env.expressions, session),
        convert_emoticons: false,
    }
}

/// The bio's actions (spec §5.3–§5.6). Nothing while logged out; in a community scope
/// nothing while its profile loads, nor without per-community profiles (spec §5.11).
pub(crate) fn reduce(
    state: &mut ProfileEdit,
    action: &BioAction,
    session: &Session,
    env: &Env<'_>,
) {
    if session.user().is_none() {
        return;
    }
    if let BioOwner::Community(guild_id) = owner(state)
        && (community_form(state, guild_id).is_none() || !limits::per_guild_profiles(session))
    {
        return;
    }
    match action {
        BioAction::Edited { text, cursor } => edited(state, text, *cursor, session, env),
        BioAction::Autocomplete(action) => on_autocomplete(state, *action, session, env),
        BioAction::Emoji(emoji) => {
            let (insert, kind) = match emoji {
                EmojiRef::Unicode(surrogates) => (surrogates.clone(), None),
                EmojiRef::Custom { name, .. } => {
                    (format!(":{name}:"), Some(MentionKind::Emoji(emoji.clone())))
                }
            };
            let mut field = state.bio.field.clone();
            let at = field.cursor;
            field.insert(at..at, &insert, kind);
            commit_pick(state, field, session, env);
        }
        BioAction::DismissTooLong => state.bio.too_long = false,
    }
}

/// Keeps the invariant of spec §5.1 after every event: the editor is filled again, by name,
/// from the draft's bio (the account's bio without a form) whenever its remembered wire text
/// differs. Filling never writes the draft.
pub(crate) fn sync(state: &mut ProfileEdit, session: &Session, env: &Env<'_>) {
    if state.bio.owner == owner(state) && state.bio.wire == target(state, session) {
        return;
    }
    refill(state, session, env);
}

/// The bio the editor edits: the profile scope's (spec §5.11).
fn owner(state: &ProfileEdit) -> BioOwner {
    match state.scope {
        ProfileScope::Global => BioOwner::Global,
        ProfileScope::Community(guild_id) => BioOwner::Community(guild_id),
    }
}

/// The community form of `guild_id`, once its profile has filled it.
fn community_form(state: &ProfileEdit, guild_id: Snowflake) -> Option<&Form<CommunityDraft>> {
    state
        .community
        .as_ref()
        .filter(|community| community.guild_id == guild_id)
        .and_then(|community| community.form.as_ref())
}

/// The owner's draft bio: the global draft's (the account's without a form), or the
/// community draft's (empty while the community's profile loads).
fn target<'a>(state: &'a ProfileEdit, session: &'a Session) -> &'a str {
    if let BioOwner::Community(guild_id) = owner(state) {
        return community_form(state, guild_id).map_or("", |form| form.draft.bio.as_str());
    }
    match &state.form {
        Some(form) => form.draft.bio.as_str(),
        None => session
            .user()
            .and_then(|user| user.bio.as_deref())
            .unwrap_or_default(),
    }
}

/// Fills the editor from its bio, whatever it shows: by name, the cursor at the end, the
/// popup closed, no alert (spec §5.1). The draft is not touched.
pub(crate) fn refill(state: &mut ProfileEdit, session: &Session, env: &Env<'_>) {
    let owner = owner(state);
    let wire = target(state, session).to_owned();
    state.bio = BioEditor {
        owner,
        field: filled(&wire, session, env),
        wire,
        autocomplete: AutocompleteState::default(),
        too_long: false,
        revision: state.bio.revision.wrapping_add(1),
    };
}

/// The field filled from `wire`: what filling knows of the ids a bio names is users by tag,
/// named channels, and custom emoji of any guild this client knows (usable or not) by their
/// current name (spec §5.2). Also the community bio's placeholder, the global bio by name
/// (spec §5.11).
pub(crate) fn filled(wire: &str, session: &Session, env: &Env<'_>) -> RichField {
    let user = |id| {
        env.users
            .get(id)
            .map(|user| user_tag(user, session.unique_usernames))
    };
    let channel = |id| {
        env.channels
            .by_id
            .get(&id)
            .and_then(|channel| channel.name.clone())
    };
    let emoji = |id| custom_emoji(env, id);
    let names = Names {
        user: &user,
        channel: &channel,
        emoji: &emoji,
    };
    hydrate(wire, &names)
}

/// A custom emoji this client knows, in the expressions' lists or a guild's record: its
/// current name and whether it is animated.
fn custom_emoji(env: &Env<'_>, id: Snowflake) -> Option<(String, bool)> {
    let mut known = env.expressions.guild_emojis.values().flatten().chain(
        env.guilds
            .by_id
            .values()
            .flat_map(|record| &record.guild.emojis),
    );
    known
        .find(|emoji| emoji.id == id)
        .map(|emoji| (emoji.name.clone(), emoji.animated))
}

/// The text box shows `text`, the cursor at `cursor`: the spans follow, the wire text is
/// written into the draft within the limit, the popup follows the trigger.
fn edited(state: &mut ProfileEdit, text: &str, cursor: usize, session: &Session, env: &Env<'_>) {
    let editor = &state.bio;
    let mut field = editor.field.clone();
    field.edited(text, cursor);
    if field.text != editor.field.text {
        let max = limit(state, session);
        let rules = rules(session, env);
        let wire = field.wire(&rules);
        let grows = utf16_len(&wire) > utf16_len(&editor.wire);
        let fitted = if grows && utf16_len(&wire) > max {
            fit(&editor.field, text, cursor, max, &rules)
        } else {
            Some((field, wire))
        };
        // Nothing fits: the edit is dropped and the box shows the store's text again.
        let Some((field, wire)) = fitted else {
            state.bio.revision = state.bio.revision.wrapping_add(1);
            return;
        };
        if field.text != text {
            // Cut: the box must show what was kept, not what was typed.
            state.bio.revision = state.bio.revision.wrapping_add(1);
        }
        if field.text == state.bio.field.text {
            // Only the cursor is left of it.
            state.bio.field = field;
        } else {
            field_written(state, field, &wire, session);
        }
    } else {
        state.bio.field = field;
    }
    state.bio.too_long = false;
    follow(&mut state.bio);
}

/// Bio editor plan Decision 7: the run the edit inserted (between the common prefix and
/// suffix of the old and new text) is cut to `max` UTF-16 units, then shortened one character
/// at a time from its end until the wire text fits. `None` when not even the edit without its
/// run fits.
fn fit(
    old: &RichField,
    new: &str,
    cursor: usize,
    max: usize,
    rules: &ConvertRules,
) -> Option<(RichField, String)> {
    let (prefix, suffix) = changed_region(&old.text, new);
    let run_end = new.len() - suffix;
    let run = &new[prefix..run_end];
    let mut kept = cut_utf16(run, max).len();
    loop {
        let mut text = String::with_capacity(prefix + kept + suffix);
        text.push_str(&new[..prefix]);
        text.push_str(&run[..kept]);
        text.push_str(&new[run_end..]);
        // The cursor keeps its place: before the run, after what is kept of it, or after it.
        let cursor = if cursor <= prefix {
            cursor
        } else if cursor >= run_end {
            cursor - (run.len() - kept)
        } else {
            cursor.min(prefix + kept)
        };
        let mut field = old.clone();
        field.edited(&text, cursor);
        let wire = field.wire(rules);
        if utf16_len(&wire) <= max {
            return Some((field, wire));
        }
        if kept == 0 {
            return None;
        }
        kept = run[..kept]
            .char_indices()
            .next_back()
            .map_or(0, |(at, _)| at);
    }
}

/// The byte lengths of the common prefix and suffix of `old` and `new`, on character
/// boundaries and not overlapping (as `adjust_spans` finds the changed region).
fn changed_region(old: &str, new: &str) -> (usize, usize) {
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let max_suffix = old.len().min(new.len()) - prefix;
    let mut suffix = 0;
    for (a, b) in old.chars().rev().zip(new.chars().rev()) {
        if a != b || suffix + a.len_utf8() > max_suffix {
            break;
        }
        suffix += a.len_utf8();
    }
    (prefix, suffix)
}

/// A move in the `:name` popup (the composer's rules, `chat::composer`): Up and Down wrap
/// over the results, `Select` inserts the result for the trigger text, `Dismiss` holds until
/// the trigger text changes.
fn on_autocomplete(
    state: &mut ProfileEdit,
    action: AutocompleteAction,
    session: &Session,
    env: &Env<'_>,
) {
    let popup = &state.bio.autocomplete;
    let Some(Trigger::Emoji(query)) = popup.trigger.clone() else {
        return;
    };
    if action == AutocompleteAction::Dismiss {
        state.bio.autocomplete.dismissed = true;
        return;
    }
    if popup.dismissed {
        return;
    }
    let sections = autocomplete::emoji_results_anywhere(
        env.guilds,
        env.expressions,
        env.settings,
        session,
        &query,
    );
    let count: usize = sections.iter().map(|section| section.items.len()).sum();
    if count == 0 {
        return;
    }
    let current = popup.selected.min(count - 1);
    match action {
        AutocompleteAction::Up => state.bio.autocomplete.selected = (current + count - 1) % count,
        AutocompleteAction::Down => state.bio.autocomplete.selected = (current + 1) % count,
        AutocompleteAction::Select(index) => {
            let Some(item) = autocomplete::nth(&sections, index) else {
                return;
            };
            let mut field = state.bio.field.clone();
            let Some((_, range)) = emoji_trigger(&field.text, field.cursor) else {
                return;
            };
            let trigger = Trigger::Emoji(query);
            let (insert, kind) = insertion(item, &trigger);
            pick_into(&mut field, range, &insert, kind);
            commit_pick(state, field, session, env);
        }
        AutocompleteAction::Dismiss => {}
    }
}

/// The composer's pick: `insert` in place of `range` with a space after it, the span (if any)
/// over `insert` alone, the cursor after the space.
fn pick_into(field: &mut RichField, range: Range<usize>, insert: &str, kind: Option<MentionKind>) {
    let start = range.start;
    field.insert(range, &format!("{insert} "), None);
    if let Some(kind) = kind {
        let at = field
            .mentions
            .iter()
            .position(|span| span.start > start)
            .unwrap_or(field.mentions.len());
        field.mentions.insert(
            at,
            MentionSpan {
                start,
                end: start + insert.len(),
                kind,
            },
        );
    }
}

/// A pick, from the popup or the picker: written when its wire text fits, else nothing is
/// inserted and "About me is too long" shows (spec §5.4).
fn commit_pick(state: &mut ProfileEdit, field: RichField, session: &Session, env: &Env<'_>) {
    let wire = field.wire(&rules(session, env));
    if utf16_len(&wire) > limit(state, session) {
        state.bio.too_long = true;
        return;
    }
    field_written(state, field, &wire, session);
    state.bio.too_long = false;
    state.bio.autocomplete = AutocompleteState::default();
    follow(&mut state.bio);
}

/// The field takes `field`, and the owner's draft (and the editor's side of the invariant)
/// `wire`; the owner's `bio` refusal goes.
fn field_written(state: &mut ProfileEdit, field: RichField, wire: &str, session: &Session) {
    match state.bio.owner {
        BioOwner::Global => set_bio(state, wire, session),
        BioOwner::Community(guild_id) => {
            // `reduce` only gets here with the community's form filled.
            if let Some(community) = state
                .community
                .as_mut()
                .filter(|community| community.guild_id == guild_id)
                && let Some(form) = community.form.as_mut()
            {
                wire.clone_into(&mut form.draft.bio);
                community.errors.bio = None;
            }
        }
    }
    state.bio.field = field;
    wire.clone_into(&mut state.bio.wire);
}

/// The popup follows the text before the cursor: the emoji trigger only (spec §5.6).
fn follow(editor: &mut BioEditor) {
    let trigger = emoji_trigger(&editor.field.text, editor.field.cursor)
        .map(|(query, _)| Trigger::Emoji(query));
    editor.autocomplete.follow(trigger);
}

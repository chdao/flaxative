//! The rich composer of a channel (Text chat spec §3.2, §9.1; the fork's
//! `feat/channel/components/LexicalChannelTextareaContent.tsx` and `textarea/*`): from top to
//! bottom the status rail (typing, slowmode), the box with the reply bar and the input row
//! (plus button, text area, GIFs / Media / Stickers / Emojis / Send), the character counter
//! in its corner; above it the autocomplete popup or the `@everyone` confirm; the plus menu;
//! and the inline edit box drawn in the message row. Files waiting to be sent are the
//! [`attachments`] tray inside the box, above the text; its "Edit attachment" opens the
//! [edit modal](crate::screens::main::modals::attachment_edit).
//!
//! What it shows comes from `flaxative_core::selectors::composer` ([`model`]); what the user
//! does becomes `UserAction`s ([`update`]): `ComposerEdited` for every change of text or
//! cursor, `SendDraft`, `ComposerAutocomplete`, `ComposerEscape`, `EditLastMessage`,
//! `SaveEdit`/`CancelEdit`, the reply toggles, `OpenFileDialog`, `SetChatSetting` and the
//! tray's `MoveAttachment`, `SetAttachmentSpoiler`, `RemoveAttachment`, `EditAttachment`.
//!
//! Ctrl+V asks the shell for the clipboard ([`State::take_paste_request`]): an image there
//! is attached (`AddFiles`, the shell makes it a `FileRef` through `files::LocalFiles`),
//! else the text is pasted; text over the message length limit becomes `message.txt`
//! (`AddFiles` with a `FileSource::Text` file) and the draft stays as it was.
//!
//! The text boxes are iced `text_editor`s whose text is view state ([`State`]); the store
//! owns the draft. A change the store makes itself (an autocomplete pick, a send, an edit
//! that starts) reaches the text box on the next snapshot ([`State::sync`]), while the
//! snapshots that only echo what was typed are recognised and leave the box alone, so a
//! snapshot that arrives late never takes keystrokes back (each box is a
//! [`Mirror`](crate::widgets::composer::Mirror)).
//!
//! Spellcheck (i18n spec §8.5): each box's mirror keeps its misspelled words
//! ([`crate::spell::Marks`]). The shell asks [`State::spell_requests`] after every message: 300 ms
//! after the last edit of the box in use ([`SpellBox`]) the text goes to the `Speller` with its
//! revision, and the answer comes back as [`Message::Spell`]; the words are underlined by
//! `widgets::squiggles` in the composer, the forum's new post and the inline edit box.
//!
//! A right-click in the composer's box or the inline edit box opens their context menu
//! ([`context_menu`], i18n spec §8.6): corrections of the word under the pointer (asked of the
//! `Speller` as [`SpellRequest::Suggest`]), the personal dictionary, the clipboard rows and the
//! spellcheck preferences. Cut and Copy leave their text for the shell
//! ([`State::take_copy`]); Paste goes the way Ctrl+V does.

pub mod attachments;
pub mod autocomplete;
pub mod barrier;
pub mod buttons;
pub mod context_menu;
pub mod edit;
pub mod highlighter;
pub mod plus_menu;
pub mod reply_bar;
pub mod status_rail;

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use flaxative_core::chat::autocomplete::{AutocompleteModel, Trigger};
use flaxative_core::chat::{AutocompleteAction, FileDialog, FileRef, FileSource, MentionKind};
use flaxative_core::selectors::composer::{
    self as core_composer, BarrierAction, ComposerContext, EditingModel,
};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{Part, ToArg, msg, t, t_rich, tf};
use fluxer_proto::{Permissions, Snowflake};
use iced::Point;
use iced::widget::tooltip::Position;
use iced::widget::{Row, column, container, row, stack, text};
use iced::{Fill, Padding, Rectangle, Shadow, border};
use url::Url;

pub use buttons::InputButton;
pub use plus_menu::PlusItem;
use reply_bar::ReplyView;
use status_rail::SlowmodeView;

use crate::Element;
use crate::screens::main::media;
use crate::screens::main::modals::{attachment_edit, drop_overlay, upload_errors};
use crate::theme::Theme;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_SEMIBOLD};
use crate::theme::icons::IconName;
use crate::widgets::composer::{self as text_area, EDITOR_ID, Key, KeyContext, Metrics, Mirror};
use crate::widgets::tooltip::tooltip_for;

/// Space left and right of the box (`--chat-horizontal-padding-default`).
pub const MARGIN_X: f32 = 16.0;
/// Under the box (`--footer-box-inset`).
pub const MARGIN_BOTTOM: f32 = 6.0;
/// `--footer-box-height`: 3.625 rem, as high as the user area.
pub const BOX_HEIGHT: f32 = 58.0;
/// `--footer-box-padding-y`: `(--footer-box-height − --textarea-button-height) / 2`.
const BOX_PADDING_Y: f32 = 13.0;
/// `--textarea-upload-gap` (`--message-gutter`): between the plus button and the text.
const UPLOAD_GAP: f32 = 16.0;
/// Between the popup and the box.
pub const POPUP_OFFSET: f32 = 8.0;
/// `.container { max-width: 21.25rem }` of the `@everyone` confirm.
const CONFIRM_WIDTH: f32 = 340.0;
/// The status rail is this far from the box's sides.
const RAIL_INSET: f32 = 16.0;

/// "You can't send messages in this channel." (`CommonMessageDescriptors.ts:198`).
pub const CANNOT_SEND: &str = msg!("You can't send messages in this channel.");

/// Which draft a composer edits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DraftKey {
    /// The draft of the composer's channel.
    #[default]
    Channel,
    /// Another one (the forum's new-post body, Text chat 46).
    Other(Snowflake),
}

/// How a composer is set up; the default is an ordinary channel's composer. [`options`]
/// sets up the composer of a channel from the core's `composer_context` (Daily use 37b);
/// the thread panel (Text chat 44) and the forum composer (Text chat 46) change it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerOptions {
    /// Replaces "Message #channel".
    pub placeholder: Option<String>,
    /// Enter sends; `false` makes Enter a new line.
    pub send_on_enter: bool,
    /// `/` opens the commands popup.
    pub slash_commands: bool,
    /// The status rail says who is typing.
    pub typing: bool,
    pub draft_key: DraftKey,
}

impl Default for ComposerOptions {
    fn default() -> Self {
        Self {
            placeholder: None,
            send_on_enter: true,
            slash_commands: true,
            typing: true,
            draft_key: DraftKey::Channel,
        }
    }
}

impl ComposerOptions {
    /// The options of the composer `context` describes
    /// (`LexicalChannelTextareaContent`'s props): its placeholder (a forum post's `Send a
    /// message in "{name}"`, or "You can't send messages in this channel." while disabled),
    /// whether Enter sends, `/` opens the commands and typing shows, for the channel's own
    /// draft.
    #[must_use]
    pub fn from_context(context: &ComposerContext) -> Self {
        Self {
            placeholder: context.placeholder.clone(),
            send_on_enter: context.send_on_enter,
            slash_commands: context.slash_commands,
            typing: context.typing,
            draft_key: DraftKey::Channel,
        }
    }
}

/// The options of `channel`'s composer, from `flaxative_core::selectors::composer::composer_context`.
#[must_use]
pub fn options(app: &App, channel: Snowflake) -> ComposerOptions {
    ComposerOptions::from_context(&core_composer::composer_context(app, channel))
}

/// The character counter (`MessageCharacterCounter.tsx`, `CharacterCounter.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CounterView {
    /// The characters left; negative over the limit.
    pub text: String,
    /// "{n} characters left", or "Message is too long".
    pub tooltip: String,
    /// Under 50 left or over: `--status-danger`, else `--text-tertiary`.
    pub danger: bool,
}

/// The `@everyone` / `@here` confirm (`MentionEveryonePopout.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EveryoneConfirm {
    /// "Mention @everyone?".
    pub title: String,
    /// "This will notify {n} members in this channel. Are you sure you want to do this?",
    /// with the count in bold.
    pub description: [String; 3],
}

/// What a composer shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerView {
    pub channel: Snowflake,
    pub placeholder: String,
    pub reply: Option<ReplyView>,
    pub editing: Option<EditingModel>,
    pub counter: Option<CounterView>,
    pub slowmode: Option<SlowmodeView>,
    pub typing: Option<String>,
    /// The avatars of who is typing, before the typing line (#211).
    pub typing_avatars: status_rail::TypingAvatars,
    /// The buttons right of the text, in order.
    pub buttons: Vec<InputButton>,
    pub can_send: bool,
    pub can_attach: bool,
    /// The draft has text (the plus menu offers "Upload your message as a file").
    pub has_text: bool,
    pub autocomplete: Option<AutocompleteModel>,
    pub everyone_confirm: Option<EveryoneConfirm>,
    pub send_on_enter: bool,
    /// The upload tray, in send order.
    pub attachments: Vec<attachments::TileView>,
    /// "Show focus ring on chat text area" (Settings plan Task 19): the box's focus ring in
    /// keyboard use (`widgets::focus_ring`).
    pub focus_ring: bool,
    /// The composer writes a draft of something else (a forum's new post): no voice message.
    pub draft: bool,
}

/// The composer of `channel` as `options` set it up.
#[must_use]
pub fn model(app: &App, channel: Snowflake, options: &ComposerOptions) -> ComposerView {
    let draft_channel = match options.draft_key {
        DraftKey::Channel => channel,
        DraftKey::Other(id) => id,
    };
    let core = core_composer::composer(app, draft_channel);
    let record = app.channels.by_id.get(&channel);
    let guild = record.and_then(|channel| channel.guild_id);
    let me = app.session.user().map(|me| me.id);
    let permissions = match (me, record) {
        (Some(me), Some(record)) => app.guilds.permissions_in(me, record),
        _ => Permissions::empty(),
    };
    let reply = core.reply.as_ref().map(|reply| ReplyView {
        message_id: reply.message_id,
        author_name: reply.author_name.clone(),
        mention: reply.mention,
        can_mention: guild.is_some() && Some(reply.author_id) != me,
    });
    let counter = core.counter.map(|counter| CounterView {
        text: counter.remaining.to_string(),
        tooltip: if counter.over {
            t(msg!("Message is too long")).to_owned()
        } else {
            // The client's own wording: the original's plural would write "1 character left"
            // where this has always read "1 characters left".
            tf!(
                msg!("{remaining} characters left"),
                remaining = counter.remaining
            )
        },
        danger: counter.over || counter.remaining < 50,
    });
    let slowmode = core.slowmode.map(|slowmode| {
        let rate = record
            .and_then(|channel| channel.rate_limit_per_user)
            .unwrap_or(0);
        let immune = permissions.contains(Permissions::BYPASS_SLOWMODE);
        status_rail::slowmode(slowmode, rate, immune)
    });
    let slash = |trigger: &Option<Trigger>| {
        !matches!(
            trigger,
            Some(Trigger::Command(_) | Trigger::Gif(_) | Trigger::Sticker(_) | Trigger::Saved(_))
        )
    };
    let autocomplete = core.autocomplete.clone().filter(|_| {
        options.slash_commands
            || app
                .chat
                .composer
                .autocomplete
                .as_ref()
                .is_none_or(|state| slash(&state.trigger))
    });
    let everyone_confirm = core
        .everyone_confirm
        .then(|| everyone_confirm(app, draft_channel, guild));
    let placeholder = options.placeholder.clone().unwrap_or_else(|| {
        if core.can_send {
            core.placeholder.clone()
        } else {
            t(CANNOT_SEND).to_owned()
        }
    });
    let has_text = !core.text.trim().is_empty();
    ComposerView {
        channel,
        placeholder,
        reply,
        editing: core.editing.clone(),
        counter,
        slowmode,
        typing: if options.typing {
            status_rail::typing(app, channel)
        } else {
            None
        },
        typing_avatars: if options.typing {
            status_rail::typing_avatars(app, channel)
        } else {
            status_rail::TypingAvatars::default()
        },
        buttons: buttons::shown(&app.chat.settings, core.can_send),
        can_send: core.can_send,
        can_attach: core.can_attach,
        has_text,
        autocomplete,
        everyone_confirm,
        send_on_enter: options.send_on_enter,
        attachments: attachments::tiles(app, draft_channel),
        focus_ring: flaxative_core::selectors::settings_pages::accessibility(app)
            .show_textarea_focus_ring,
        draft: !matches!(options.draft_key, DraftKey::Channel),
    }
}

fn everyone_confirm(app: &App, channel: Snowflake, guild: Option<Snowflake>) -> EveryoneConfirm {
    let text = app
        .chat
        .composer
        .by_channel
        .get(&channel)
        .map(|draft| draft.text.as_str())
        .unwrap_or_default();
    let count = guild
        .and_then(|guild| app.guilds.by_id.get(&guild))
        .map_or(0, |record| record.member_count);
    // The original's sentences: the count, inside the tag, is drawn in bold.
    let (title, sentence) = if text.contains("@everyone") {
        (
            msg!("Mention @everyone?"),
            msg!(
                "This will notify <0>{memberCount, plural, one {# member} other {# members}}</0> in this channel. Are you sure you want to do this?"
            ),
        )
    } else {
        (
            msg!("Mention @here?"),
            msg!(
                "This will notify up to <0>{memberCount, plural, one {# online member} other {# online members}}</0> in this channel. Are you sure you want to do this?"
            ),
        )
    };
    EveryoneConfirm {
        title: t(title).to_owned(),
        description: tagged_pieces(sentence, &[("memberCount", count.to_arg())]),
    }
}

/// A message with one tag in three pieces, in the interface language: the words before the
/// tag, the text inside it, and the words after it.
fn tagged_pieces(source: &'static str, args: &flaxative_i18n::Args<'_>) -> [String; 3] {
    fn flat(parts: &[Part], out: &mut String) {
        for part in parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Tag(_, inner) => flat(inner, out),
            }
        }
    }
    let [mut before, mut inside, mut after] = [String::new(), String::new(), String::new()];
    let mut seen_tag = false;
    for part in t_rich(source, args) {
        match part {
            Part::Tag(_, inner) if !seen_tag => {
                seen_tag = true;
                flat(&inner, &mut inside);
            }
            Part::Text(text) if !seen_tag => before.push_str(&text),
            part => flat(std::slice::from_ref(&part), &mut after),
        }
    }
    [before, inside, after]
}

/// The open plus menu.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PlusMenu {
    /// The plus button, in window coordinates.
    anchor: Rectangle,
    customize_open: bool,
}

/// The view-local state of one composer: its text boxes and menus.
#[derive(Clone, Debug, Default)]
pub struct State {
    channel: Option<Snowflake>,
    main: Mirror,
    /// The inline edit box, by message.
    edit: Option<(Snowflake, Mirror)>,
    plus_menu: Option<PlusMenu>,
    last_plus: Option<Instant>,
    /// The upload tray: the tile being dragged, the spoilers uncovered.
    tray: attachments::State,
    /// "Edit attachment", while open.
    edit_form: Option<attachment_edit::Form>,
    /// Ctrl+V was pressed in this channel's composer; the shell reads the clipboard.
    paste: Option<Snowflake>,
    /// How many files the tray held at the last [`sync`](Self::sync).
    attachments: usize,
    /// Files landed in the tray: the shell gives the text box the keyboard, once
    /// ([`take_focus`](Self::take_focus), #661).
    focus: bool,
    /// Files dragged over the window.
    pub drop: drop_overlay::State,
    /// The button whose tab the expression picker shows (Text chat 27), drawn selected.
    pub expression_button: Option<InputButton>,
    /// The text box in use, the one spellcheck checks (i18n spec §8.5).
    spell_focus: SpellBox,
    /// The text boxes' context menu, while open (i18n spec §8.6).
    text_menu: Option<context_menu::Open>,
    /// The menu's "Paste" was for the inline edit box: the clipboard's text goes there.
    paste_into_edit: bool,
    /// "Cut" or "Copy": the text the shell puts on the clipboard ([`State::take_copy`]).
    copy: Option<String>,
}

/// One of a composer's text boxes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SpellBox {
    /// The composer's own.
    #[default]
    Main,
    /// The inline edit box of the message being edited.
    Edit,
}

/// What the shell does for a composer's spellcheck ([`State::spell_requests`]).
#[derive(Clone, PartialEq, Eq)]
pub enum SpellRequest {
    /// Check `text`, the box's text at `revision`, with the `Speller`; the answer is
    /// [`Spelling::Checked`].
    Check {
        target: SpellBox,
        revision: u64,
        text: String,
    },
    /// Send [`Spelling::Due`] after this long.
    Wait { target: SpellBox, after: Duration },
    /// Ask the `Speller` for corrections of `word`, the misspelled word the context menu of
    /// `target` is open on at `revision`; the answer is [`Spelling::Suggested`].
    Suggest {
        target: SpellBox,
        revision: u64,
        word: String,
    },
}

impl std::fmt::Debug for SpellRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Check {
                target,
                revision,
                text,
            } => write!(
                f,
                "Check({target:?}, revision {revision}, {} bytes)",
                text.len()
            ),
            Self::Wait { target, after } => write!(f, "Wait({target:?}, {after:?})"),
            Self::Suggest {
                target,
                revision,
                word,
            } => write!(
                f,
                "Suggest({target:?}, revision {revision}, {} bytes)",
                word.len()
            ),
        }
    }
}

/// The spellcheck's answers, for a composer. Its `Debug` shows counts, never words.
#[derive(Clone, PartialEq, Eq)]
pub enum Spelling {
    /// The misspelled words of the box's text at `revision`, as byte ranges.
    Checked {
        target: SpellBox,
        revision: u64,
        ranges: Vec<Range<usize>>,
    },
    /// The wait of a [`SpellRequest::Wait`] is over.
    Due(SpellBox),
    /// The corrections of the word of a [`SpellRequest::Suggest`], best first.
    Suggested {
        target: SpellBox,
        revision: u64,
        word: String,
        suggestions: Vec<String>,
    },
}

impl std::fmt::Debug for Spelling {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Checked {
                target,
                revision,
                ranges,
            } => write!(
                f,
                "Checked({target:?}, revision {revision}, {} ranges)",
                ranges.len()
            ),
            Self::Due(target) => write!(f, "Due({target:?})"),
            Self::Suggested {
                target,
                revision,
                suggestions,
                ..
            } => write!(
                f,
                "Suggested({target:?}, revision {revision}, {} words)",
                suggestions.len()
            ),
        }
    }
}

impl State {
    /// Brings the text boxes up to date with the store: another channel loads its draft,
    /// an edit that starts loads the message's text, a change the store made replaces the
    /// box's text.
    pub fn sync(&mut self, app: &App, channel: Snowflake) {
        let draft = app.chat.composer.by_channel.get(&channel);
        let (text, cursor) = draft.map_or(("", 0), |draft| (draft.text.as_str(), draft.cursor));
        let tray = draft.map_or(0, |draft| draft.attachments.len());
        if self.channel != Some(channel) {
            self.channel = Some(channel);
            self.main = Mirror::new(text, cursor);
            self.edit = None;
            self.plus_menu = None;
            self.last_plus = None;
            self.tray.reset();
            self.edit_form = None;
            self.paste = None;
            self.attachments = tray;
            self.focus = false;
            self.spell_focus = SpellBox::Main;
            self.text_menu = None;
            self.paste_into_edit = false;
            self.copy = None;
        } else {
            self.main.sync(text, cursor);
        }
        match draft.and_then(|draft| draft.edit.as_ref()) {
            Some(edit) => match &mut self.edit {
                Some((message, mirror)) if *message == edit.message_id => {
                    mirror.sync(&edit.text, edit.cursor);
                }
                _ => {
                    self.edit = Some((edit.message_id, Mirror::new(&edit.text, edit.cursor)));
                    // The edit box takes the keyboard when an edit starts.
                    self.spell_focus = SpellBox::Edit;
                    self.close_edit_menu();
                }
            },
            None => {
                self.edit = None;
                self.spell_focus = SpellBox::Main;
                self.close_edit_menu();
            }
        }
        // The attachment being edited is gone (sent, removed).
        if self
            .edit_form
            .as_ref()
            .is_some_and(|form| form.index >= tray)
        {
            self.edit_form = None;
        }
        // Files were pasted, dropped or picked into this channel's tray: Enter is to send
        // them, so the text box takes the keyboard, as the original focuses its textarea
        // after a drop or a paste (`UploadManager.tsx` `focusTextarea`) and after the file
        // picker (`LexicalChannelTextareaContent.tsx:615-659`, `handleFileButtonClick`) (#661).
        if tray > self.attachments {
            self.focus = true;
        }
        self.attachments = tray;
    }

    /// Files landed in the tray since this was last asked: the shell gives the text box
    /// the keyboard (#661). Once.
    pub fn take_focus(&mut self) -> bool {
        std::mem::take(&mut self.focus)
    }

    /// The open "Edit attachment" form.
    #[must_use]
    pub fn edit_form(&self) -> Option<&attachment_edit::Form> {
        self.edit_form.as_ref()
    }

    /// The tray's view state.
    #[must_use]
    pub fn tray(&self) -> &attachments::State {
        &self.tray
    }

    /// The channel whose composer asked for the clipboard with Ctrl+V, once.
    pub fn take_paste_request(&mut self) -> Option<Snowflake> {
        self.paste.take()
    }

    /// The composer's text.
    #[must_use]
    pub fn text(&self) -> String {
        self.main.text()
    }

    /// The inline edit box's text, while a message is edited.
    #[must_use]
    pub fn edit_text(&self) -> Option<String> {
        self.edit.as_ref().map(|(_, mirror)| mirror.text())
    }

    /// The message being edited inline.
    #[must_use]
    pub fn editing(&self) -> Option<Snowflake> {
        self.edit.as_ref().map(|(message, _)| *message)
    }

    /// The store is about to change the draft itself (an emoji picked in the expression
    /// picker goes in at the cursor): its next text is that change, not an echo.
    pub fn expect_store_change(&mut self) {
        self.main.expect_change();
    }

    #[must_use]
    pub fn plus_menu_open(&self) -> bool {
        self.plus_menu.is_some()
    }

    /// Closes the plus menu or the text boxes' context menu; `true` if one was open (Escape).
    pub fn close_menu(&mut self) -> bool {
        self.plus_menu.take().is_some() | self.text_menu.take().is_some()
    }

    /// The edit box went (or another message is edited): its context menu closes.
    fn close_edit_menu(&mut self) {
        if self
            .text_menu
            .as_ref()
            .is_some_and(|open| open.target == SpellBox::Edit)
        {
            self.text_menu = None;
        }
    }

    /// The text boxes' context menu, while open.
    #[must_use]
    pub fn text_menu(&self) -> Option<&context_menu::Open> {
        self.text_menu.as_ref()
    }

    /// The text "Cut" or "Copy" took, for the shell to put on the clipboard; once.
    pub fn take_copy(&mut self) -> Option<String> {
        self.copy.take()
    }

    /// The open menu has not been told where the dictionaries stand
    /// ([`Self::set_dictionaries`]).
    #[must_use]
    pub fn wants_dictionaries(&self) -> bool {
        self.text_menu
            .as_ref()
            .is_some_and(|open| open.dictionaries.is_none())
    }

    /// Where the dictionaries stand (`Speller::status`), for the open menu's languages.
    pub fn set_dictionaries(&mut self, dictionaries: Vec<crate::spell::DictionaryStatus>) {
        if let Some(open) = &mut self.text_menu {
            open.dictionaries = Some(dictionaries);
        }
    }

    /// Types `text` at the cursor, as a key pressed while the composer was not focused
    /// does; returns what the store has to hear. While a message is edited inline the text
    /// goes into the edit box, which then takes the keyboard (#400; see
    /// [`typing_editor`](Self::typing_editor)).
    pub fn type_text(&mut self, text: &str, channel: Snowflake) -> Vec<UserAction> {
        self.spell_focus = if self.edit.is_some() {
            SpellBox::Edit
        } else {
            SpellBox::Main
        };
        let changed = match &mut self.edit {
            Some((_, mirror)) => mirror.paste(text),
            None => self.main.paste(text),
        };
        changed
            .map(|(text, cursor)| edited(channel, text, cursor))
            .into_iter()
            .collect()
    }

    /// The text box spellcheck checks: the one in use.
    #[must_use]
    pub fn spell_focus(&self) -> SpellBox {
        if self.edit.is_some() {
            self.spell_focus
        } else {
            SpellBox::Main
        }
    }

    fn mirror_mut(&mut self, target: SpellBox) -> Option<&mut Mirror> {
        match target {
            SpellBox::Main => Some(&mut self.main),
            SpellBox::Edit => self.edit.as_mut().map(|(_, mirror)| mirror),
        }
    }

    /// The misspelled words of `target`'s text, as byte ranges into it.
    #[must_use]
    pub fn misspelled(&self, target: SpellBox) -> &[Range<usize>] {
        match target {
            SpellBox::Main => self.main.marks().ranges(),
            SpellBox::Edit => self
                .edit
                .as_ref()
                .map_or(&[], |(_, mirror)| mirror.marks().ranges()),
        }
    }

    /// What the shell does for spellcheck at `now`, asked after every message: with
    /// spellcheck on, the box in use ([`Self::spell_focus`]) is checked once 300 ms have
    /// passed since its last edit, or woken when they will have; the other box waits. With it
    /// off, no box is marked.
    pub fn spell_requests(&mut self, now: Instant, enabled: bool) -> Vec<SpellRequest> {
        if !enabled {
            self.main.marks_mut().clear();
            if let Some((_, mirror)) = &mut self.edit {
                mirror.marks_mut().clear();
            }
            return Vec::new();
        }
        // The context menu opened on a misspelled word: its corrections, once.
        let mut requests: Vec<SpellRequest> = self
            .text_menu
            .as_mut()
            .filter(|open| open.suggestions == context_menu::Suggestions::Wanted)
            .and_then(|open| {
                let word = open
                    .word
                    .as_ref()
                    .filter(|word| word.kind == context_menu::WordKind::Misspelled)?;
                let request = SpellRequest::Suggest {
                    target: open.target,
                    revision: open.revision,
                    word: word.text.clone(),
                };
                open.suggestions = context_menu::Suggestions::Asked;
                Some(request)
            })
            .into_iter()
            .collect();
        let target = self.spell_focus();
        let Some(mirror) = self.mirror_mut(target) else {
            return requests;
        };
        match mirror.marks_mut().poll(now) {
            crate::spell::Poll::Check(revision) => {
                let text = mirror.text();
                // Nothing to check: no word is misspelled.
                if text.trim().is_empty() {
                    mirror.marks_mut().answer(revision, Vec::new(), &text);
                } else {
                    requests.push(SpellRequest::Check {
                        target,
                        revision,
                        text,
                    });
                }
            }
            crate::spell::Poll::Wait(after) => requests.push(SpellRequest::Wait { target, after }),
            crate::spell::Poll::Idle => {}
        }
        requests
    }

    /// Takes a spellcheck answer in; an answer for an older text is dropped.
    pub fn spelling(&mut self, spelling: Spelling) {
        match spelling {
            Spelling::Checked {
                target,
                revision,
                ranges,
            } => {
                if let Some(mirror) = self.mirror_mut(target) {
                    let text = mirror.text();
                    mirror.marks_mut().answer(revision, ranges, &text);
                }
            }
            Spelling::Due(target) => {
                if let Some(mirror) = self.mirror_mut(target) {
                    mirror.marks_mut().woke();
                }
            }
            // Taken only by the menu it was asked for, still open on that word of that text.
            Spelling::Suggested {
                target,
                revision,
                word,
                suggestions,
            } => {
                if let Some(open) = self.text_menu.as_mut().filter(|open| {
                    open.target == target
                        && open.revision == revision
                        && open.word.as_ref().is_some_and(|open| open.text == word)
                }) {
                    open.suggestions = context_menu::Suggestions::Ready(suggestions);
                }
            }
        }
    }

    /// The text box a key typed while no composer is focused goes to ([`type_text`]): the
    /// inline edit box while a message is edited, else the composer's (`main`).
    ///
    /// [`type_text`]: Self::type_text
    #[must_use]
    pub fn typing_editor(&self, main: &'static str) -> &'static str {
        if self.edit.is_some() {
            text_area::EDIT_EDITOR_ID
        } else {
            main
        }
    }
}

/// What the keys of the main text box depend on.
#[must_use]
pub fn key_context(state: &State, view: &ComposerView) -> KeyContext {
    let mut ctx = state.main.key_context();
    ctx.popup_open = view.autocomplete.is_some() && view.editing.is_none();
    ctx.in_fence = ctx.in_fence || !view.send_on_enter;
    ctx
}

/// What the keys of the inline edit box depend on.
#[must_use]
pub fn edit_key_context(state: &State, view: &ComposerView) -> KeyContext {
    let mut ctx = state
        .edit
        .as_ref()
        .map_or_else(KeyContext::default, |(_, mirror)| mirror.key_context());
    ctx.popup_open = view.autocomplete.is_some();
    ctx.inline_edit = true;
    ctx
}

/// What the user did in the composer.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// In the composer's text box.
    TextArea(text_area::Message),
    /// In the inline edit box.
    EditArea(text_area::Message),
    /// The plus button, at these bounds (window coordinates).
    Plus(Rectangle),
    /// A row of the plus menu.
    PlusItem(PlusItem),
    /// A switch of the plus menu's "Customize" submenu.
    ToggleButton(InputButton),
    /// Open or close the "Customize" submenu.
    Customize(bool),
    /// A click outside the plus menu.
    CloseMenu,
    /// A button right of the text box.
    Button(InputButton),
    /// One of the expression picker's buttons (GIFs, Media, Stickers, Emojis), at these
    /// bounds (window coordinates): the main screen opens the picker (Text chat 27).
    OpenExpressions {
        button: InputButton,
        anchor: Rectangle,
    },
    /// The reply bar.
    Reply(reply_bar::Action),
    /// A click on a row of the autocomplete popup.
    AutocompleteSelect(usize),
    /// The `@everyone` confirm's answer.
    ConfirmEveryone(bool),
    /// Something happened on the upload tray.
    Tray(attachments::Message),
    /// Something happened in the "Edit attachment" modal.
    EditModal(attachment_edit::Message),
    /// The alert about refused files was closed.
    Refusal(upload_errors::Message),
    /// What the clipboard held when Ctrl+V asked for it.
    Pasted(Pasted),
    /// The button of the bar in the composer's place ([`barrier`]): "Unblock", "Follow".
    Barrier(BarrierAction),
    /// A spellcheck answer ([`State::spell_requests`]).
    Spell(Spelling),
    /// A row of the text boxes' context menu ([`context_menu`]).
    TextMenu(context_menu::Action),
}

/// What the clipboard held for a paste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pasted {
    /// An image, kept by the runtime under these files.
    Files(Vec<FileRef>),
    /// No image: its text, if any.
    Text(Option<String>),
}

fn edited(channel_id: Snowflake, text: String, cursor: usize) -> UserAction {
    UserAction::ComposerEdited {
        channel_id,
        text,
        cursor,
    }
}

/// Applies `message` to the composer of `channel` and says what the store has to be told.
/// `now` times double presses of the plus button.
pub fn update(
    state: &mut State,
    message: Message,
    app: &App,
    channel: Snowflake,
    now: Instant,
) -> Vec<UserAction> {
    match &message {
        Message::Spell(spelling) => {
            state.spelling(spelling.clone());
            return Vec::new();
        }
        Message::TextArea(text_area::Message::Edit(_)) => state.spell_focus = SpellBox::Main,
        Message::EditArea(text_area::Message::Edit(_)) => state.spell_focus = SpellBox::Edit,
        _ => {}
    }
    let view = model(app, channel, &options(app, channel));
    match message {
        Message::Spell(_) => Vec::new(),
        Message::TextArea(text_area::Message::Menu { anchor, at }) => {
            open_text_menu(state, SpellBox::Main, (anchor, at), &view, app, channel)
        }
        Message::EditArea(text_area::Message::Menu { anchor, at }) => {
            open_text_menu(state, SpellBox::Edit, (anchor, at), &view, app, channel)
        }
        Message::TextMenu(action) => text_menu_action(state, action, &view, app, channel),
        Message::Barrier(action) => vec![action.user_action()],
        Message::TextArea(text_area::Message::Edit(action)) => {
            let changed = state.main.perform(action);
            // While a message is edited inline, `ComposerEdited` is the edit's text: the
            // draft under it is told with `DraftEdited`, so that it is not lost when the
            // channel changes or the edit ends (#400).
            let editing = view.editing.is_some();
            changed
                .map(|(text, cursor)| {
                    if editing {
                        UserAction::DraftEdited {
                            channel_id: channel,
                            text,
                            cursor,
                        }
                    } else {
                        edited(channel, text, cursor)
                    }
                })
                .into_iter()
                .collect()
        }
        Message::TextArea(text_area::Message::Key(key)) => {
            main_key(state, key, &view, app, channel)
        }
        Message::EditArea(text_area::Message::Edit(action)) => state
            .edit
            .as_mut()
            .and_then(|(_, mirror)| mirror.perform(action))
            .map(|(text, cursor)| edited(channel, text, cursor))
            .into_iter()
            .collect(),
        Message::EditArea(text_area::Message::Key(key)) => edit_key(state, key, &view, channel),
        Message::Plus(anchor) => {
            let double = state
                .last_plus
                .is_some_and(|last| now.saturating_duration_since(last) < plus_menu::DOUBLE_PRESS);
            if double {
                state.last_plus = None;
                state.plus_menu = None;
                if view.can_attach && view.can_send {
                    return vec![UserAction::OpenFileDialog(FileDialog::Attach {
                        channel_id: channel,
                    })];
                }
                return Vec::new();
            }
            state.last_plus = Some(now);
            state.text_menu = None;
            state.plus_menu = match state.plus_menu {
                Some(_) => None,
                None => Some(PlusMenu {
                    anchor,
                    customize_open: false,
                }),
            };
            Vec::new()
        }
        Message::PlusItem(item) => {
            state.plus_menu = None;
            match item {
                PlusItem::UploadFile => vec![UserAction::OpenFileDialog(FileDialog::Attach {
                    channel_id: channel,
                })],
                PlusItem::UploadAsFile => {
                    state.main.expect_change();
                    vec![UserAction::PasteLongText {
                        channel_id: channel,
                    }]
                }
                // The store checks who may record (voice messages spec §5.6).
                PlusItem::SendVoiceMessage
                    if !plus_menu::disabled(item, view.can_send, view.can_attach) =>
                {
                    vec![UserAction::VoiceNote(
                        flaxative_core::chat::voice_note::VoiceNoteAction::OpenModal { channel },
                    )]
                }
                PlusItem::SendVoiceMessage => Vec::new(),
            }
        }
        Message::ToggleButton(button) => {
            let shown = button.shown(&app.chat.settings);
            vec![UserAction::SetChatSetting(button.setting(!shown))]
        }
        Message::Customize(open) => {
            if let Some(menu) = &mut state.plus_menu {
                menu.customize_open = open;
            }
            Vec::new()
        }
        Message::CloseMenu => {
            state.plus_menu = None;
            Vec::new()
        }
        Message::Button(InputButton::Send) => send(state, &view, app, channel),
        // The expression picker is the main screen's (`main::update`).
        Message::Button(_) | Message::OpenExpressions { .. } => Vec::new(),
        Message::Reply(action) => match action {
            reply_bar::Action::Jump => view
                .reply
                .map(|reply| UserAction::JumpToMessage {
                    channel_id: channel,
                    message_id: reply.message_id,
                })
                .into_iter()
                .collect(),
            reply_bar::Action::ToggleMention => vec![UserAction::ToggleReplyMention(channel)],
            reply_bar::Action::Cancel => vec![UserAction::CancelReply(channel)],
        },
        Message::AutocompleteSelect(index) => {
            state.main.expect_change();
            if let Some((_, mirror)) = &mut state.edit {
                mirror.expect_change();
            }
            vec![UserAction::ComposerAutocomplete(
                AutocompleteAction::Select(index),
            )]
        }
        Message::ConfirmEveryone(send) => {
            if send {
                state.main.expect_change();
            }
            vec![UserAction::ConfirmEveryone(send)]
        }
        Message::Tray(attachments::Message::Edit(index)) => {
            state.edit_form = attachment_edit::Form::open(app, channel, index);
            Vec::new()
        }
        Message::Tray(message) => attachments::update(&mut state.tray, message, app, channel),
        Message::EditModal(message) => attachment_edit::update(&mut state.edit_form, message),
        Message::Refusal(message) => upload_errors::update(message),
        // The edit box's menu pasted: text only, into the edit box.
        Message::Pasted(pasted) if std::mem::take(&mut state.paste_into_edit) => match pasted {
            Pasted::Text(Some(text)) => state
                .edit
                .as_mut()
                .and_then(|(_, mirror)| mirror.paste(&text))
                .map(|(text, cursor)| edited(channel, text, cursor))
                .into_iter()
                .collect(),
            Pasted::Text(None) | Pasted::Files(_) => Vec::new(),
        },
        Message::Pasted(Pasted::Files(files)) => {
            if files.is_empty() {
                Vec::new()
            } else {
                vec![UserAction::AddFiles {
                    channel_id: channel,
                    files,
                }]
            }
        }
        Message::Pasted(Pasted::Text(Some(text))) => paste_text(state, &text, &view, app, channel),
        Message::Pasted(Pasted::Text(None)) => Vec::new(),
    }
}

/// What the store hears of a change of `target`'s text: the composer's while a message is
/// edited inline is the draft under the edit (`DraftEdited`, #400), else `ComposerEdited`
/// (the edit's text for the edit box).
fn told(
    target: SpellBox,
    editing: bool,
    channel: Snowflake,
    (text, cursor): (String, usize),
) -> UserAction {
    match target {
        SpellBox::Main if editing => UserAction::DraftEdited {
            channel_id: channel,
            text,
            cursor,
        },
        SpellBox::Main | SpellBox::Edit => edited(channel, text, cursor),
    }
}

/// A right press in `target` with the pointer at `anchor` in the window and `at` in the text:
/// the cursor goes there (unless the press is in the selection) and the context menu opens,
/// on the misspelled or personal word under the pointer if there is one.
fn open_text_menu(
    state: &mut State,
    target: SpellBox,
    (anchor, at): (Point, Point),
    view: &ComposerView,
    app: &App,
    channel: Snowflake,
) -> Vec<UserAction> {
    let editing = view.editing.is_some();
    let read_only = target == SpellBox::Main && !view.can_send;
    let prefs = flaxative_core::selectors::spellcheck(app);
    let Some(mirror) = state.mirror_mut(target) else {
        return Vec::new();
    };
    let (offset, changed) = mirror.right_click(at);
    let text = mirror.text();
    let open = context_menu::Open {
        target,
        anchor,
        revision: mirror.marks().revision(),
        word: context_menu::word(&text, offset, mirror.marks().ranges(), &prefs),
        suggestions: context_menu::Suggestions::Wanted,
        selection: mirror.selection_range().is_some(),
        empty: text.is_empty(),
        read_only,
        spellcheck_open: false,
        dictionaries: None,
    };
    state.spell_focus = target;
    state.plus_menu = None;
    state.text_menu = Some(open);
    changed
        .map(|change| told(target, editing, channel, change))
        .into_iter()
        .collect()
}

/// A row of the open context menu: what it does to its text box, and what the store hears.
/// Every row closes the menu but the Spellcheck submenu's caret.
fn text_menu_action(
    state: &mut State,
    action: context_menu::Action,
    view: &ComposerView,
    app: &App,
    channel: Snowflake,
) -> Vec<UserAction> {
    use context_menu::Action;
    use flaxative_core::settings::SettingsAction;
    use flaxative_core::settings::spellcheck::SpellcheckAction;

    if let Action::Submenu(open) = action {
        if let Some(menu) = &mut state.text_menu {
            menu.spellcheck_open = open;
        }
        return Vec::new();
    }
    let Some(open) = state.text_menu.take() else {
        return Vec::new();
    };
    let editing = view.editing.is_some();
    let target = open.target;
    let prefs = flaxative_core::selectors::spellcheck(app);
    let spell = |action| vec![UserAction::Settings(SettingsAction::Spellcheck(action))];
    let tell = |change: Option<(String, usize)>| -> Vec<UserAction> {
        change
            .map(|change| told(target, editing, channel, change))
            .into_iter()
            .collect()
    };
    match action {
        Action::Suggestion(index) => {
            let (Some(word), context_menu::Suggestions::Ready(words)) =
                (&open.word, &open.suggestions)
            else {
                return Vec::new();
            };
            let Some(correction) = words
                .get(index)
                .filter(|_| index < context_menu::SHOWN_SUGGESTIONS)
            else {
                return Vec::new();
            };
            let Some(mirror) = state.mirror_mut(target) else {
                return Vec::new();
            };
            // Only into the text the menu was opened on.
            let text = mirror.text();
            if mirror.marks().revision() != open.revision
                || text.get(word.range.clone()) != Some(word.text.as_str())
            {
                return Vec::new();
            }
            tell(mirror.replace(word.range.clone(), correction))
        }
        Action::AddWord | Action::RemoveWord => {
            let Some(word) = open.word else {
                return Vec::new();
            };
            if let Some(mirror) = state.mirror_mut(target) {
                let text = mirror.text();
                let marked = matches!(action, Action::AddWord).then_some(word.text.as_str());
                mirror.marks_mut().recheck(marked, &text);
            }
            spell(if matches!(action, Action::AddWord) {
                SpellcheckAction::AddWord(word.text)
            } else {
                SpellcheckAction::RemoveWord(word.text)
            })
        }
        Action::Cut | Action::Copy => {
            let cut = matches!(action, Action::Cut) && !open.read_only;
            let Some(mirror) = state.mirror_mut(target) else {
                return Vec::new();
            };
            let Some(selected) = mirror.selected() else {
                return Vec::new();
            };
            let change = if cut { mirror.delete_selection() } else { None };
            state.copy = Some(selected);
            tell(change)
        }
        Action::Paste => {
            if !open.read_only {
                state.paste = Some(channel);
                state.paste_into_edit = target == SpellBox::Edit;
            }
            Vec::new()
        }
        Action::SelectAll => tell(state.mirror_mut(target).and_then(Mirror::select_all)),
        Action::ToggleEnabled => spell(SpellcheckAction::SetEnabled(!prefs.enabled)),
        Action::ToggleDetect => spell(SpellcheckAction::SetAutoDetect(!prefs.auto_detect)),
        Action::ToggleLanguage(tag) => spell(SpellcheckAction::ToggleLanguage(tag)),
        Action::Settings => vec![UserAction::OpenSettings(Some(
            flaxative_core::SettingsTab::Language,
        ))],
        Action::Submenu(_) | Action::Close => Vec::new(),
    }
}

/// Pastes `text` into the composer; text over the message length limit becomes
/// `message.txt` instead (`useChannelComposerPaste.handlePasteExceedsLimit`), added to the
/// tray as a [`FileSource::Text`] file. The draft is left alone: its text, cursor and
/// mention spans stay, and no typing event or draft save goes out.
fn paste_text(
    state: &mut State,
    text: &str,
    view: &ComposerView,
    app: &App,
    channel: Snowflake,
) -> Vec<UserAction> {
    // While a message is edited inline the store's `ComposerEdited` is the edit's: the
    // draft under it is told with `DraftEdited` (see `update`, #400).
    if view.editing.is_some() {
        return state
            .main
            .paste(text)
            .map(|(text, cursor)| UserAction::DraftEdited {
                channel_id: channel,
                text,
                cursor,
            })
            .into_iter()
            .collect();
    }
    let limit =
        usize::try_from(flaxative_core::chat::limits(app).max_message_length).unwrap_or(usize::MAX);
    if text.encode_utf16().count() <= limit {
        return state
            .main
            .paste(text)
            .map(|(text, cursor)| edited(channel, text, cursor))
            .into_iter()
            .collect();
    }
    vec![UserAction::AddFiles {
        channel_id: channel,
        files: vec![pasted_text_file(text)],
    }]
}

/// The name of pasted text over the length limit, as the Electron app names it.
const PASTED_TEXT_NAME: &str = "message.txt";
/// [`FileRef::id`]s of pasted text files: a range neither the runtime's counter (from 1)
/// nor the store's own text files (bit 63) reach.
const PASTED_TEXT_IDS: u64 = 1 << 62;
static PASTED_TEXT_COUNT: AtomicU64 = AtomicU64::new(0);

/// `text` as `message.txt`, with an id unique in this run.
fn pasted_text_file(text: &str) -> FileRef {
    let count = PASTED_TEXT_COUNT.fetch_add(1, Ordering::Relaxed) & (PASTED_TEXT_IDS - 1);
    FileRef {
        id: PASTED_TEXT_IDS | count,
        source: FileSource::Text(text.to_owned()),
        name: PASTED_TEXT_NAME.to_owned(),
        size: text.len() as u64,
        content_type: "text/plain".to_owned(),
    }
}

fn send(state: &mut State, view: &ComposerView, app: &App, channel: Snowflake) -> Vec<UserAction> {
    if view.everyone_confirm.is_some() {
        state.main.expect_change();
        return vec![UserAction::ConfirmEveryone(true)];
    }
    let draft = app.chat.composer.by_channel.get(&channel);
    let has_more =
        draft.is_some_and(|draft| !draft.attachments.is_empty() || draft.sticker.is_some());
    if state.main.text().trim().is_empty() && !has_more {
        return Vec::new();
    }
    state.main.expect_change();
    vec![UserAction::SendDraft(channel)]
}

fn popup_key(key: Key, view: &ComposerView) -> Option<UserAction> {
    let action = match key {
        Key::PopupUp => AutocompleteAction::Up,
        Key::PopupDown => AutocompleteAction::Down,
        Key::PopupSelect => AutocompleteAction::Select(view.autocomplete.as_ref()?.selected),
        _ => return None,
    };
    Some(UserAction::ComposerAutocomplete(action))
}

fn main_key(
    state: &mut State,
    key: Key,
    view: &ComposerView,
    app: &App,
    channel: Snowflake,
) -> Vec<UserAction> {
    match key {
        Key::Send => send(state, view, app, channel),
        Key::Wrap(wrap) => state
            .main
            .wrap(wrap)
            .filter(|_| view.editing.is_none())
            .map(|(text, cursor)| edited(channel, text, cursor))
            .into_iter()
            .collect(),
        Key::EditLast => vec![UserAction::EditLastMessage(channel)],
        Key::DeleteWordBackward | Key::DeleteWordForward => state
            .main
            .delete_word(key == Key::DeleteWordForward)
            .filter(|_| view.editing.is_none())
            .map(|(text, cursor)| edited(channel, text, cursor))
            .into_iter()
            .collect(),
        Key::Paste => {
            state.paste = Some(channel);
            state.paste_into_edit = false;
            Vec::new()
        }
        Key::Escape => {
            if state.close_menu() {
                Vec::new()
            } else if view.everyone_confirm.is_some() {
                vec![UserAction::ConfirmEveryone(false)]
            } else if view.autocomplete.is_some() {
                vec![UserAction::ComposerAutocomplete(
                    AutocompleteAction::Dismiss,
                )]
            } else {
                vec![UserAction::ComposerEscape(channel)]
            }
        }
        Key::PopupUp | Key::PopupDown | Key::PopupSelect => {
            if key == Key::PopupSelect {
                state.main.expect_change();
            }
            popup_key(key, view).into_iter().collect()
        }
    }
}

fn edit_key(
    state: &mut State,
    key: Key,
    view: &ComposerView,
    channel: Snowflake,
) -> Vec<UserAction> {
    let Some((_, mirror)) = &mut state.edit else {
        return Vec::new();
    };
    match key {
        Key::Send => {
            mirror.expect_change();
            vec![UserAction::SaveEdit(channel)]
        }
        Key::Escape => {
            if state.text_menu.take().is_some() {
                Vec::new()
            } else if view.autocomplete.is_some() {
                vec![UserAction::ComposerAutocomplete(
                    AutocompleteAction::Dismiss,
                )]
            } else {
                vec![UserAction::CancelEdit(channel)]
            }
        }
        Key::Wrap(wrap) => mirror
            .wrap(wrap)
            .map(|(text, cursor)| edited(channel, text, cursor))
            .into_iter()
            .collect(),
        Key::DeleteWordBackward | Key::DeleteWordForward => mirror
            .delete_word(key == Key::DeleteWordForward)
            .map(|(text, cursor)| edited(channel, text, cursor))
            .into_iter()
            .collect(),
        Key::EditLast | Key::Paste => Vec::new(),
        Key::PopupUp | Key::PopupDown | Key::PopupSelect => {
            if key == Key::PopupSelect {
                mirror.expect_change();
            }
            popup_key(key, view).into_iter().collect()
        }
    }
}

/// The mention spans of the store's text of `channel` (the edit's while editing), when the
/// text box shows that text.
fn highlight(app: &App, channel: Snowflake, shown: &str, editing: bool) -> highlighter::Settings {
    let Some(draft) = app.chat.composer.by_channel.get(&channel) else {
        return highlighter::Settings::default();
    };
    let (text, spans) = match (&draft.edit, editing) {
        (Some(edit), true) => (edit.text.as_str(), &edit.mentions),
        (_, false) => (draft.text.as_str(), &draft.mentions),
        (None, true) => return highlighter::Settings::default(),
    };
    if text != shown {
        return highlighter::Settings::default();
    }
    highlighter::Settings::from_spans(
        text,
        spans
            .iter()
            .filter(|span| {
                !matches!(
                    span.kind,
                    MentionKind::Emoji(flaxative_core::chat::EmojiRef::Unicode(_))
                )
            })
            .map(|span| span.start..span.end),
    )
}

/// The composer of `channel` under the message list.
pub fn view<'a>(app: &'a App, state: &'a State, view: &ComposerView) -> Element<'a, Message> {
    view_with(app, state, view, EDITOR_ID, None)
}

/// [`view`] with the text box's widget id `id`: a second composer on the screen (the thread
/// side panel's, Text chat 31) needs its own, or focusing one would focus both.
pub fn view_with_id<'a>(
    app: &'a App,
    state: &'a State,
    view: &ComposerView,
    id: &'static str,
) -> Element<'a, Message> {
    view_with(app, state, view, id, None)
}

/// [`view`] with the typing avatars `media` has loaded (default avatars without it).
pub fn view_with_media<'a>(
    app: &'a App,
    state: &'a State,
    view: &ComposerView,
    media: Option<&media::State>,
) -> Element<'a, Message> {
    view_with(app, state, view, EDITOR_ID, media)
}

/// [`view`] with the text box's widget id `id` and the typing avatars `media` has loaded.
pub fn view_with<'a>(
    app: &'a App,
    state: &'a State,
    view: &ComposerView,
    id: &'static str,
    media: Option<&media::State>,
) -> Element<'a, Message> {
    // A right-click opens the text box's context menu (i18n spec §8.6).
    let editor = context_menu::right_press(
        self::editor_with(app, state, view, id, media),
        Metrics::CHAT.padding_y,
        |anchor, at| Message::TextArea(text_area::Message::Menu { anchor, at }),
    );

    let mut right = Row::new().spacing(buttons::GAP);
    for button in &view.buttons {
        let on_press = match button {
            InputButton::Send => {
                let blocked = view
                    .counter
                    .as_ref()
                    .is_some_and(|counter| counter.text.starts_with('-'))
                    || view
                        .slowmode
                        .as_ref()
                        .is_some_and(|slowmode| slowmode.active)
                    || !view.has_text && view.attachments.is_empty();
                (!blocked).then_some(Message::Button(*button))
            }
            _ => Some(Message::Button(*button)),
        };
        if *button == InputButton::Send {
            right = right.push(
                container(
                    container(iced::widget::space())
                        .width(1.0)
                        .height(24.0)
                        .style(|theme: &Theme| container::Style {
                            background: Some(theme.colors().background_modifier_hover.into()),
                            ..container::Style::default()
                        }),
                )
                .height(buttons::SIZE)
                .align_y(iced::Center),
            );
        }
        if *button == InputButton::Send {
            right = right.push(buttons::icon_button(
                button.icon(),
                t(button.label()),
                on_press,
                false,
            ));
        } else {
            let button = *button;
            right = right.push(buttons::expression_button(
                button,
                state.expression_button == Some(button),
                move |anchor| Message::OpenExpressions { button, anchor },
            ));
        }
    }
    let plus = container(buttons::plus(view.can_send, Message::Plus))
        .padding([0.0, buttons::SIDE_PADDING]);
    let input = row![
        plus,
        container(editor).width(Fill),
        container(right).padding([0.0, buttons::SIDE_PADDING]),
    ]
    .spacing(UPLOAD_GAP)
    .padding([BOX_PADDING_Y, 0.0]);

    // The reply bar, its rule and the upload tray each have a slot, empty while they are not
    // shown: iced pairs a column's widget states by position, so the text box stays the
    // fourth child and keeps its state (the keyboard focus, #661) while they come and go.
    let mut stack_rows = column![];
    if let Some(reply) = &view.reply {
        stack_rows = stack_rows.push(
            container(reply_bar::view(reply, Message::Reply))
                .width(Fill)
                .style(|theme: &Theme| container::Style {
                    background: Some(reply_bar::stack_background(theme).into()),
                    border: border::rounded(border::top(theme.tokens().radii.xl)),
                    ..container::Style::default()
                }),
        );
        stack_rows = stack_rows.push(
            container(iced::widget::space())
                .width(Fill)
                .height(1.0)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_modifier_accent.into()),
                    ..container::Style::default()
                }),
        );
    } else {
        stack_rows = stack_rows
            .push(iced::widget::space())
            .push(iced::widget::space());
    }
    let previews = media.map(|media| &media.previews);
    stack_rows = match attachments::view_with(&view.attachments, &state.tray, previews) {
        Some(tray) => stack_rows.push(tray.map(Message::Tray)),
        None => stack_rows.push(iced::widget::space()),
    };
    let boxed = container(stack_rows.push(input))
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_textarea.into()),
            border: border::rounded(theme.tokens().radii.xl),
            ..container::Style::default()
        });
    // The focus ring while the keyboard is in use (Settings plan Task 19).
    let boxed = crate::widgets::focus_ring::focus_ring(
        boxed,
        view.focus_ring,
        crate::theme::view_theme().tokens().radii.xl,
    );
    // Always a stack with the box first, counter or not, so the box keeps its state (the
    // keyboard focus, #661) when the counter shows.
    let boxed: Element<'a, Message> = match &view.counter {
        Some(counter) => {
            let danger = counter.danger;
            let label = text(counter.text.clone())
                .size(12.0)
                .line_height(iced::Pixels(16.0))
                .font(FONT_MONO)
                .style(move |theme: &Theme| text::Style {
                    color: Some(if danger {
                        theme.colors().status_danger
                    } else {
                        theme.colors().text_tertiary
                    }),
                });
            let counter = tooltip_for(
                container(label)
                    .padding([0.0, 4.0])
                    .style(|theme: &Theme| container::Style {
                        background: Some(theme.colors().background_secondary_lighter.into()),
                        border: border::rounded(4.0),
                        ..container::Style::default()
                    }),
                &counter.tooltip,
                Position::Top,
            );
            stack![
                boxed,
                container(counter)
                    .width(Fill)
                    .height(Fill)
                    .align_right(Fill)
                    .align_bottom(Fill)
                    .padding(Padding {
                        top: 0.0,
                        right: 10.0,
                        bottom: 8.0,
                        left: 0.0,
                    })
            ]
            .into()
        }
        None => stack![boxed, iced::widget::space()].into(),
    };

    column![
        status_rail::view_with_avatars(
            view.typing.as_deref(),
            &view.typing_avatars,
            media,
            view.slowmode.as_ref(),
            RAIL_INSET
        ),
        boxed,
    ]
    .padding(Padding {
        top: 0.0,
        right: MARGIN_X,
        bottom: MARGIN_BOTTOM,
        left: MARGIN_X,
    })
    .width(Fill)
    .into()
}

/// The text box alone, with the widget id `id`: for a composer another screen lays out
/// itself (the forum's new post, Text chat 46). Read-only when `view` cannot send.
pub fn editor<'a>(
    app: &'a App,
    state: &'a State,
    view: &ComposerView,
    id: &'static str,
) -> Element<'a, Message> {
    editor_with(app, state, view, id, None)
}

/// [`editor`] with the placeholder's emoji drawn as images from `media` (#655).
pub fn editor_with<'a>(
    app: &'a App,
    state: &'a State,
    view: &ComposerView,
    id: &'static str,
    media: Option<&media::State>,
) -> Element<'a, Message> {
    let ctx = key_context(state, view);
    let text = state.main.text();
    let settings = highlight(app, view.channel, &text, false);
    let marks = squiggles(&state.main, &settings);
    let editor = Metrics::CHAT.text_area::<highlighter::Markdown>(
        id,
        state.main.content(),
        ctx,
        !view.can_send,
        (settings, highlighter::to_format),
    );
    Metrics::CHAT.with_placeholder_marked(
        Element::from(editor).map(Message::TextArea),
        state.main.content(),
        &view.placeholder,
        media
            .and_then(|media| media::name_images(app, media))
            .as_ref(),
        1.0,
        marks,
    )
}

/// The squiggles under the misspelled words of `mirror`'s text, highlighted with `settings`;
/// `None` when no word is marked.
fn squiggles<'a, M: 'a>(
    mirror: &Mirror,
    settings: &highlighter::Settings,
) -> Option<Element<'a, M>> {
    let shown = mirror.marks().shown(mirror.cursor());
    if shown.is_empty() {
        return None;
    }
    Some(crate::widgets::squiggles::squiggles::<
        M,
        highlighter::Markdown,
    >(
        &mirror.text(),
        &shown,
        &(settings.clone(), highlighter::to_format),
        Metrics::CHAT,
    ))
}

/// What shows over the message list above the composer: the autocomplete popup (not while
/// a message is edited inline: that one is under the message) or the `@everyone` confirm.
pub fn popup<'a>(
    app: &'a App,
    view: &ComposerView,
    media: Option<&'a media::State>,
) -> Option<Element<'a, Message>> {
    let guild = app
        .channels
        .by_id
        .get(&view.channel)
        .and_then(|channel| channel.guild_id);
    if let Some(confirm) = &view.everyone_confirm {
        return Some(
            container(everyone_card(confirm))
                .width(Fill)
                .align_right(Fill)
                .into(),
        );
    }
    let model = view.autocomplete.as_ref()?;
    Some(autocomplete::view(
        app,
        model,
        guild,
        media,
        Message::AutocompleteSelect,
    ))
}

fn everyone_card<'a>(confirm: &EveryoneConfirm) -> Element<'a, Message> {
    let [before, count, after] = &confirm.description;
    let header = row![
        iced::widget::svg(crate::theme::icons::svg(IconName::Warning))
            .width(20.0)
            .height(20.0)
            .style(|theme: &Theme, _| iced::widget::svg::Style {
                color: Some(theme.colors().status_warning),
            }),
        text(confirm.title.clone())
            .size(16.0)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
    ]
    .spacing(8.0)
    .align_y(iced::Center);
    let description: iced::widget::text::Rich<'a, (), Message, Theme> = iced::widget::rich_text![
        iced::widget::span(before.clone()),
        iced::widget::span(count.clone()).font(FONT_SANS_SEMIBOLD),
        iced::widget::span(after.clone()),
    ]
    .size(14.0)
    .style(|theme: &Theme| iced::widget::text::Style {
        color: Some(theme.colors().text_secondary),
    });
    let keybinds = row![
        crate::widgets::button::secondary(t(msg!("Cancel")))
            .on_press(Message::ConfirmEveryone(false)),
        crate::widgets::button::primary(t(msg!("Confirm")))
            .on_press(Message::ConfirmEveryone(true)),
    ]
    .spacing(12.0);
    container(column![header, description, container(keybinds).align_right(Fill)].spacing(12.0))
        .width(CONFIRM_WIDTH)
        .padding(16.0)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_primary.into()),
            border: border::rounded(8.0),
            shadow: Shadow {
                color: iced::Color::BLACK.scale_alpha(0.3),
                offset: iced::Vector::new(0.0, 8.0),
                blur_radius: 16.0,
            },
            ..container::Style::default()
        })
        .into()
}

/// The inline edit box of the message being edited, while one is.
pub fn edit_box<'a>(
    app: &'a App,
    state: &'a State,
    view: &ComposerView,
) -> Option<Element<'a, text_area::Message>> {
    let (_, mirror) = state.edit.as_ref()?;
    let settings = highlight(app, view.channel, &mirror.text(), true);
    let marks = squiggles(mirror, &settings);
    Some(edit::view(
        mirror.content(),
        edit_key_context(state, view),
        settings,
        marks,
    ))
}

/// The text boxes' context menu over `base`, while it is open ([`context_menu`]); `map` makes
/// its messages `base`'s. [`with_plus_menu`] draws it for the channel's composer; the thread
/// panel's draws it with this.
pub fn with_text_menu<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    map: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let Some(open) = &state.text_menu else {
        return crate::widgets::covered::alone(base);
    };
    let prefs = flaxative_core::selectors::spellcheck(app);
    plus_menu::view(
        base,
        context_menu::menu(open, &prefs, move |action| map(Message::TextMenu(action))),
    )
}

/// The plus menu over `base`, while it is open, or else the text boxes' context menu
/// ([`with_text_menu`]); `map` makes their messages `base`'s.
pub fn with_plus_menu<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &'a App,
    state: &State,
    view: &ComposerView,
    map: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let Some(menu) = state.plus_menu else {
        return with_text_menu(base, app, state, map);
    };
    let rows = plus_menu::items(view.can_send, view.can_attach, view.has_text, view.draft);
    let menu = plus_menu::menu(
        &rows,
        (view.can_send, view.can_attach),
        &app.chat.settings,
        menu.anchor,
        menu.customize_open,
        move |message| {
            map(match message {
                plus_menu::MenuMessage::Item(item) => Message::PlusItem(item),
                plus_menu::MenuMessage::Toggle(button) => Message::ToggleButton(button),
                plus_menu::MenuMessage::Customize(open) => Message::Customize(open),
                plus_menu::MenuMessage::Close => Message::CloseMenu,
            })
        },
    );
    plus_menu::view(base, menu)
}

/// The images the composer shows now: those of its autocomplete popup.
#[must_use]
pub fn wanted(app: &App, channel: Snowflake) -> Vec<Url> {
    let view = model(app, channel, &options(app, channel));
    let guild = app
        .channels
        .by_id
        .get(&channel)
        .and_then(|channel| channel.guild_id);
    view.autocomplete
        .as_ref()
        .map(|model| autocomplete::wanted(app, model, guild))
        .unwrap_or_default()
}

/// The animated images the composer plays now: its autocomplete popup's emoji.
#[must_use]
pub fn wanted_animated(app: &App, channel: Snowflake) -> Vec<Url> {
    model(app, channel, &options(app, channel))
        .autocomplete
        .as_ref()
        .map(|model| autocomplete::wanted_animated(app, model))
        .unwrap_or_default()
}

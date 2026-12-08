//! Bio editor acceptance (Bio editor plan, Task 13; #1098 spec §2, §10): the whole client, end
//! to end, on the in-process `DevServer` playing `fixtures/scenarios/profile_bio.toml` (custom
//! emoji usable anywhere), `profile_bio_plain.toml` (the same account without
//! `feature_global_expressions`), `community_profile.toml` and `community_profile_off.toml`:
//! no window, no account, no display, no instance.
//!
//! The settings screen is driven as the window drives it (the pattern of
//! `profile_edit_acceptance.rs`): every keystroke, popup key and click is a
//! `flaxative_ui::screens::settings::Message` through `apply_local` and `update_with`, typed
//! into "About me"'s own text box (`widgets::rich_field`, an iced `text_editor` action each),
//! and what the page asks of the shell is carried out here as `flaxative_ui::app` does: the
//! emoji button opens the expression picker's pick-one mode for the bio
//! (`expressions::State::open_pick_one`), and a pick goes through the main screen's own
//! `main::update`, which hands it to the bio. After every wait the screen's `sync` takes the
//! latest snapshot, so the box follows the store as it does in the window. What the server
//! took is read from the devserver's own routes and from the session's `--record` output.
//!
//! One test per case of the plan's Task 13 (spec §2's items in brackets):
//!
//! 1. `markdown_and_emoji_round_trip` (`profile_bio`; items 2, 3, 4, 5 granted, 9): the
//!    saved bio by name; Markdown typed; `:wa` completed to Studio's `wave` after an Escape
//!    that closes only the popup; Ctrl+B on a word; a Unicode emoji from the picker, the focus
//!    back in the field; Save → the devserver holds `<:wave:…>` and the characters, and the
//!    field shows them by name after the answer.
//! 2. `without_global_expressions_custom_emoji_are_rewritten` (`profile_bio_plain`; item 5
//!    not granted): the popup offers Unicode only, the picker hides the custom emoji as
//!    locked; a raw `<:party:…>` typed and the saved `<:wave:…>` come back as `:party:` and
//!    `:wave:`, and the field shows that.
//! 3. `a_bio_from_elsewhere_keeps_its_mentions` (items 6, 8): `@ada` and `#general` by name;
//!    a word added and saved keeps both tokens; Reset puts the saved bio back by name.
//! 4. `another_field_saved_leaves_the_bio_alone` (Review Focus 1): the pronouns alone are
//!    sent, the bio byte for byte as it was.
//! 5. `the_limit_holds_end_to_end` (item 7): a paste cut to what fits in wire units (a custom
//!    emoji counted as its wire form), a keystroke at 0 refused **and taken back out of the
//!    box** (the store's revision, Bio editor 5 and 10), a pick that does not fit raises
//!    "About me is too long" and inserts nothing; the devserver never answers
//!    `CONTENT_EXCEEDS_MAX_LENGTH`.
//! 6. `the_community_bio` (`community_profile`; item 10): a community's "About me" is the
//!    same field, its placeholder the global bio, its counter against 320, Unicode-only
//!    completion; the save is the community's alone. `community_profile_off`: the field is
//!    disabled and dimmed and takes no typing.
//! 7. `the_log_holds_no_bio_text` (item 11; Review Focus 6): a marked bio typed, completed
//!    and saved; neither it nor its wire form is in the log.
//!
//! The log of the whole test binary is captured (one subscriber) and every test ends by
//! checking all of it so far, so the last test to finish has checked the whole file's run.
//! What only the real instance can show is Charles's checklist,
//! `docs/acceptance/bio-editor.md`.

#![cfg(feature = "devserver")]

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::record::REST_FILE;
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::chat::EmojiRef;
use flaxative_core::chat::autocomplete::{AutocompleteItem, AutocompleteModel, SectionKind};
use flaxative_core::chat::content::utf16_len;
use flaxative_core::event::SettingsTab;
use flaxative_core::profile_edit::bio::BioOwner;
use flaxative_core::profile_edit::community::ProfileScope;
use flaxative_core::selectors::profile_edit::{
    self as selectors, BIO_PLACEHOLDER, BioEditorModel, CommunityPage,
};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, expressions};
use flaxative_ui::screens::settings::{self, Message as Screen, Outcome, profile};
use flaxative_ui::widgets::composer::{Key, Wrap};
use flaxative_ui::widgets::rich_field;
use flaxative_voice::FakeRoom;
use fluxer_api::ApiClient;
use fluxer_proto::{Snowflake, UserPatch, UserProfileQuery};
use iced::Rectangle;
use iced::widget::text_editor::{Action, Edit, Motion};
use serde_json::Value;
use tokio::sync::mpsc;
use uuid::Uuid;

/// The signed-in user (charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// ada, a friend, mentioned in the saved bio.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// #general of Forked, mentioned in the saved bio.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// "Forked", whose community profile the community scenarios edit.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "Studio" of `profile_bio` and its still emoji `wave`.
const STUDIO: Snowflake = Snowflake(1_554_245_914_976_059_450);
const WAVE: Snowflake = Snowflake(1_554_247_000_000_000_051);
const WAVE_WIRE: &str = "<:wave:1554247000000000051>";
/// The Unicode emoji `:wave:` names.
const UNICODE_WAVE: &str = "\u{1f44b}";
const PARTY_WIRE: &str = "<a:party:1554247000000000052>";
/// A bio saved from another client (the web app), with each kind of token the field shows by
/// name: a friend, a custom emoji, a channel. (Not the profile fixture's own bio: the
/// devserver's `READY` user lacks it, and saving the same text again changes nothing.)
const SAVED_BIO: &str = "Runs the **Forked** instance with <@1554240000000000002> \
    <:wave:1554247000000000051>\nSay hi in <#1554245923565993984> (saved on the web)!";
/// The field's text for it.
const SAVED_DISPLAY: &str =
    "Runs the **Forked** instance with @ada :wave:\nSay hi in #general (saved on the web)!";
/// A global bio saved from another client, for the community scenarios.
const GLOBAL_BIO: &str = "Plays in *Forked* (saved on the web).";
/// The scenarios' `bio_max`.
const BIO_MAX: usize = 320;
const STEP: Duration = Duration::from_secs(30);

/// A mark no log line may hold.
const MARK: &str = "BIO-MARK-4b1e";

/// Everything the process logs, at every level, from every thread.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("trace,hyper=info,h2=info,rustls=info,reqwest=info")
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The whole runtime on a scenario, recording into its temporary directory, with the window's
/// own view state (the settings screen's and the expression picker's) as the shell keeps it.
struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    dir: tempfile::TempDir,
    local: Local,
    /// The times the page handed Escape to the window (Escape in the field with no popup).
    escapes: usize,
}

impl Rig {
    async fn start(scenario: &str) -> Rig {
        logs();
        let dir = tempfile::tempdir().expect("temp dir");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let config = Config {
            devserver: Some(scenario.to_owned()),
            record: Some(dir.path().join("record")),
            ..Config::default()
        };
        let (events, _applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
                .start();
        let mut rig = Rig {
            events,
            handle,
            dir,
            local: Local::default(),
            escapes: 0,
        };
        rig.wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.session.user().is_some()
                && app.guilds.by_id.contains_key(&FORKED)
        })
        .await;
        rig
    }

    async fn wait_for(&mut self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        let snapshot = AppSnapshot::clone(&snapshot);
        self.sync(&snapshot).await;
        snapshot
    }

    /// Waits until the field's model satisfies `condition`.
    async fn field_until(
        &mut self,
        what: &str,
        condition: impl Fn(&BioEditorModel) -> bool,
    ) -> BioEditorModel {
        let app = self
            .wait_for(what, |app| condition(&selectors::bio_editor(app)))
            .await;
        selectors::bio_editor(&app)
    }

    /// The window's `settings::sync` on a new snapshot.
    async fn sync(&mut self, app: &App) {
        for action in settings::sync(&mut self.local.settings, app) {
            self.send(action).await;
        }
    }

    fn now(&self) -> AppSnapshot {
        self.handle.snapshot()
    }

    fn model(&self) -> BioEditorModel {
        selectors::bio_editor(&self.now())
    }

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    /// A click or key on the settings screen, and what the shell does about it.
    async fn click(&mut self, message: Screen) {
        let mut pending = VecDeque::from([message]);
        while let Some(message) = pending.pop_front() {
            let app = self.now();
            settings::apply_local(&mut self.local.settings, &message);
            match settings::update_with(&mut self.local.settings, message, &app) {
                Outcome::None => {}
                Outcome::Action(action) => self.send(action).await,
                Outcome::Actions(actions) => {
                    for action in actions {
                        self.send(action).await;
                    }
                }
                // The shell (`app.rs`): the picker's pick-one mode for the bio, beside the
                // button.
                Outcome::BioPicker(anchor) => {
                    self.local
                        .expressions
                        .open_pick_one(expressions::PickOwner::Bio, anchor, &app);
                }
                Outcome::Escape => self.escapes += 1,
                other => panic!("the profile page asked for {other:?}"),
            }
        }
    }

    async fn page(&mut self, message: profile::Message) {
        self.click(Screen::Profile(message)).await;
    }

    async fn field(&mut self, message: rich_field::Message) {
        self.page(profile::Message::BioField(message)).await;
    }

    async fn edit(&mut self, edit: Edit) {
        self.field(rich_field::Message::Edit(Action::Edit(edit)))
            .await;
    }

    async fn key(&mut self, key: Key) {
        self.field(rich_field::Message::Key(key)).await;
    }

    /// Types `text` into "About me", one key at a time (a new line is Enter).
    async fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let edit = if c == '\n' {
                Edit::Enter
            } else {
                Edit::Insert(c)
            };
            self.edit(edit).await;
        }
    }

    async fn paste(&mut self, text: &str) {
        self.edit(Edit::Paste(Arc::new(text.to_owned()))).await;
    }

    /// What "About me"'s text box shows.
    fn shown(&self) -> String {
        self.local.settings.profile.bio.text()
    }

    /// Settings → Profile, on "Global profile", the field filled.
    async fn open_profile_tab(&mut self) -> AppSnapshot {
        self.send(UserAction::OpenSettings(Some(SettingsTab::MyProfile)))
            .await;
        self.wait_for("the profile tab", |app| {
            app.ui.settings == Some(SettingsTab::MyProfile) && app.profile_edit.form.is_some()
        })
        .await
    }

    /// The bio saved from another client of the same account (the web app): its
    /// `PATCH /users/@me`, whose `USER_UPDATE` reaches this client. The bio as the server
    /// stored it, once this client has it.
    ///
    /// The scenarios' saved bio lives in the user's profile fixture, which the devserver's
    /// `READY` user does not carry; saving it from elsewhere first is also item 6 of the
    /// checklist.
    async fn saved_elsewhere(&mut self, bio: &str) -> String {
        let app = self.now();
        let stored = self
            .client(&app)
            .patch_me(&UserPatch {
                bio: Some(Some(bio.to_owned())),
                ..UserPatch::default()
            })
            .await
            .expect("the other client's save")
            .bio
            .expect("a bio");
        let expected = stored.clone();
        self.wait_for("the other client's bio", move |app| {
            app.session.user().and_then(|me| me.bio.as_deref()) == Some(expected.as_str())
        })
        .await;
        stored
    }

    /// "Profile type" → `guild`, until its form has loaded.
    async fn choose(&mut self, guild: Snowflake) -> AppSnapshot {
        self.page(profile::Message::Scope(ProfileScope::Community(guild)))
            .await;
        self.wait_for("the community form", |app| {
            app.profile_edit.scope == ProfileScope::Community(guild)
                && matches!(selectors::community(app), Some(CommunityPage::Ready(_)))
        })
        .await
    }

    /// Waits for the popup, moves its highlight to the first row `wanted` accepts with Down
    /// and picks it with Enter (the page's popup keys); the row's emoji.
    async fn complete(&mut self, wanted: impl Fn(&EmojiRef) -> bool) -> EmojiRef {
        let model = self
            .field_until("the popup", |model| model.autocomplete.is_some())
            .await;
        let popup = model.autocomplete.expect("the popup");
        let rows = emoji_rows(&popup);
        let at = rows
            .iter()
            .position(&wanted)
            .expect("the popup offers the emoji");
        let downs = (at + rows.len() - popup.selected) % rows.len();
        for _ in 0..downs {
            self.key(Key::PopupDown).await;
        }
        self.field_until("the row highlighted", |model| {
            model
                .autocomplete
                .as_ref()
                .is_some_and(|popup| popup.selected == at)
        })
        .await;
        self.key(Key::PopupSelect).await;
        self.field_until("the popup closed", |model| model.autocomplete.is_none())
            .await;
        rows[at].clone()
    }

    /// The emoji button, then the first emoji of the picker `wanted` accepts, picked as a
    /// click on its cell (through the main screen's update, as the shell routes it); the
    /// emoji, and whether the picker closed.
    async fn pick(&mut self, wanted: impl Fn(&EmojiRef) -> bool) -> EmojiRef {
        self.field(rich_field::Message::EmojiButton(Rectangle::new(
            iced::Point::new(900.0, 900.0),
            iced::Size::new(32.0, 32.0),
        )))
        .await;
        assert_eq!(
            self.local.expressions.pick_owner(),
            Some(expressions::PickOwner::Bio),
            "the emoji button opens the picker for the bio"
        );
        let app = self.now();
        let picker = expressions::emoji_model(&app, &self.local.expressions);
        let (at, emoji) = picker
            .sections
            .iter()
            .enumerate()
            .find_map(|(section, cells)| {
                cells
                    .items
                    .iter()
                    .position(|cell| !cell.locked && wanted(&cell.emoji))
                    .map(|item| ((section, item), cells.items[item].emoji.clone()))
            })
            .expect("the picker offers the emoji");
        let actions = main::update(
            &mut self.local,
            main::Message::Expressions(expressions::Message::Emoji(
                expressions::emoji_grid::Message::Pick(at.0, at.1),
            )),
            &app,
        );
        for action in actions {
            self.send(action).await;
        }
        emoji
    }

    /// The bar's "Save changes" once the edits are in, and the form clean again.
    async fn save_and_settle(&mut self) -> AppSnapshot {
        self.wait_for("the bar", |app| selectors::bar(app).is_some())
            .await;
        self.click(Screen::ProfileSave).await;
        self.wait_for("the save settled", |app| {
            let community = app
                .profile_edit
                .community
                .as_ref()
                .is_none_or(|edit| edit.write.is_none());
            app.profile_edit.write.is_none() && community && selectors::bar(app).is_none()
        })
        .await
    }

    fn client(&self, app: &App) -> ApiClient {
        let token = app.session.token().expect("a token").clone();
        ApiClient::new(app.session.instance.clone(), Uuid::nil()).with_token(token)
    }

    /// The global bio the devserver stored: its `GET /users/@me`.
    async fn stored_bio(&self, app: &App) -> String {
        self.client(app)
            .me()
            .await
            .expect("GET /users/@me")
            .bio
            .unwrap_or_default()
    }

    /// The community bio the devserver stored for the user in `guild`.
    async fn stored_community_bio(&self, app: &App, guild: Snowflake) -> Option<String> {
        self.client(app)
            .user_profile(
                ME,
                &UserProfileQuery {
                    guild_id: Some(guild),
                    ..UserProfileQuery::default()
                },
            )
            .await
            .expect("the profile")
            .guild_member_profile
            .and_then(|profile| profile.bio)
    }

    /// Every REST exchange recorded so far, in order.
    fn rest(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.path().join("record").join(REST_FILE))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .collect()
    }

    /// The recorded `PATCH` exchanges of `path`.
    fn patches(&self, path: &str) -> Vec<Value> {
        self.rest()
            .into_iter()
            .filter(|line| line["method"] == "PATCH" && line["path"] == path)
            .collect()
    }

    /// The recorded `PATCH /users/@me` exchanges once there are `count` of them.
    async fn global_patches_when(&self, count: usize) -> Vec<Value> {
        for _ in 0..300 {
            let patches = self.patches("/api/v1/users/@me");
            if patches.len() >= count {
                return patches;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{count} profile requests were never recorded");
    }
}

/// The popup's rows, in order (the bio's popup has emoji only).
fn emoji_rows(popup: &AutocompleteModel) -> Vec<EmojiRef> {
    popup
        .sections
        .iter()
        .flat_map(|section| {
            assert_eq!(
                section.kind,
                SectionKind::Emoji,
                "the bio completes emoji only"
            );
            section.items.iter().map(|item| match item {
                AutocompleteItem::Emoji { emoji, .. } => emoji.clone(),
                other => panic!("the bio's popup offers {other:?}"),
            })
        })
        .collect()
}

fn is_wave(emoji: &EmojiRef) -> bool {
    matches!(emoji, EmojiRef::Custom { id, .. } if *id == WAVE)
}

fn is_unicode(emoji: &EmojiRef) -> bool {
    matches!(emoji, EmojiRef::Unicode(_))
}

fn unicode(emoji: &EmojiRef) -> &str {
    match emoji {
        EmojiRef::Unicode(text) => text,
        EmojiRef::Custom { .. } => panic!("a custom emoji"),
    }
}

/// The global draft's bio, the wire text the save sends.
fn draft_bio(app: &App) -> String {
    app.profile_edit
        .form
        .as_ref()
        .expect("the form")
        .draft
        .bio
        .clone()
}

/// The log of the whole binary so far holds no bio text, display or wire (spec §2 item 11,
/// §7).
fn assert_clean_log() {
    let text = String::from_utf8_lossy(&logs().lock().unwrap()).into_owned();
    assert!(!text.is_empty(), "the log was captured");
    for bio in [
        MARK,
        SAVED_DISPLAY,
        "Runs the **Forked** instance",
        "Say hi in",
        "saved on the web",
        GLOBAL_BIO,
        WAVE_WIRE,
        PARTY_WIRE,
        "<:party:1554247000000000052>",
    ] {
        assert!(!text.contains(bio), "bio text is in the log: {bio}");
    }
}

/// Items 2, 3, 4, 5 (granted) and 9.
#[tokio::test(flavor = "multi_thread")]
async fn markdown_and_emoji_round_trip() {
    let mut rig = Rig::start("profile_bio").await;
    rig.wait_for("Studio's emoji", |app| {
        app.guilds.by_id.contains_key(&STUDIO)
    })
    .await;
    rig.open_profile_tab().await;
    assert_eq!(
        rig.saved_elsewhere(SAVED_BIO).await,
        SAVED_BIO,
        "kept as sent (granted)"
    );
    let model = rig
        .field_until("the saved bio by name", |model| model.text == SAVED_DISPLAY)
        .await;
    assert_eq!(rig.shown(), SAVED_DISPLAY, "the box shows the store's text");
    assert_eq!(
        model.spans.len(),
        3,
        "the mention, the emoji and the channel"
    );
    assert_eq!(
        model.length,
        utf16_len(SAVED_BIO),
        "the counter counts the wire text"
    );
    assert_eq!(model.max, BIO_MAX);
    assert!(
        selectors::bar(&rig.now()).is_none(),
        "filling leaves the form clean"
    );

    // Item 2: Markdown typed goes into the draft as typed, and the preview renders it.
    rig.type_text("\n*Italic* and ").await;
    let app = rig
        .wait_for("the Markdown in the draft", |app| {
            draft_bio(app) == format!("{SAVED_BIO}\n*Italic* and ")
        })
        .await;
    let preview = selectors::preview(&app)
        .bio
        .expect("the preview has the bio");
    assert!(
        preview.contains("*Italic*"),
        "the preview gets the Markdown"
    );

    // Item 3: `:wa` opens the popup; Escape closes the popup only, not the settings.
    rig.type_text(":wa").await;
    let popup = rig
        .field_until("the popup", |model| model.autocomplete.is_some())
        .await
        .autocomplete
        .expect("the popup");
    let rows = emoji_rows(&popup);
    assert!(!rows.is_empty() && rows.len() <= 10, "at most ten rows");
    rig.key(Key::Escape).await;
    rig.field_until("the popup dismissed", |model| model.autocomplete.is_none())
        .await;
    assert_eq!(rig.escapes, 0, "the popup took the Escape");
    assert_eq!(rig.now().ui.settings, Some(SettingsTab::MyProfile));
    // With no popup open, Escape is the window's.
    rig.key(Key::Escape).await;
    assert_eq!(rig.escapes, 1, "Escape without a popup goes to the window");
    // The popup comes back when the text changes; Down, then Enter picks Studio's wave
    // (a custom emoji, offered because the account may use it anywhere).
    rig.type_text("v").await;
    let picked = rig.complete(is_wave).await;
    assert!(is_wave(&picked));
    let model = rig
        .field_until("the wave in the field", |model| {
            model.text.matches(":wave:").count() == 2
        })
        .await;
    assert_eq!(rig.shown(), model.text, "the box takes the completion");
    assert!(!model.text.contains(":wav:") && !model.text.contains(":wav "));
    assert_eq!(model.spans.len(), 4, "the completed emoji is a span");

    // Item 9: Ctrl+B with a word selected wraps it in `**`.
    rig.type_text(" bold").await;
    rig.field(rich_field::Message::Edit(Action::Select(Motion::WordLeft)))
        .await;
    rig.key(Key::Wrap(Wrap::Bold)).await;
    let model = rig
        .field_until("the word wrapped", |model| {
            model.text.ends_with(" **bold**")
        })
        .await;
    assert_eq!(rig.shown(), model.text);

    // Item 4: the emoji button opens the picker for the bio; a click inserts a Unicode emoji
    // at the cursor and closes it; the field takes the focus back.
    let cursor = rig.local.settings.profile.bio.cursor();
    let emoji = rig.pick(is_unicode).await;
    assert!(
        !rig.local.expressions.is_open(),
        "the pick closes the picker"
    );
    assert!(
        rig.local.settings.profile.take_bio_focus(),
        "the field takes the focus back"
    );
    let glyph = unicode(&emoji).to_owned();
    let model = rig
        .field_until("the picked emoji in the field", |model| {
            model.text.contains(glyph.as_str())
        })
        .await;
    assert_eq!(
        model.text.find(glyph.as_str()),
        Some(cursor),
        "inserted at the cursor"
    );

    // "Save changes": one request; the devserver keeps the custom emoji (granted) and the
    // characters.
    let sent = draft_bio(&rig.now());
    let app = rig.save_and_settle().await;
    let patches = rig.global_patches_when(1).await;
    assert_eq!(patches.len(), 1, "one save");
    assert_eq!(patches[0]["request"]["bio"], sent.trim());
    let stored = rig.stored_bio(&app).await;
    assert_eq!(stored, sent.trim(), "stored as sent");
    assert_eq!(
        stored.matches(WAVE_WIRE).count(),
        2,
        "both waves as `<:wave:…>`"
    );
    assert!(stored.contains("\n*Italic* and "));
    assert!(stored.contains(" **bold**"));
    assert!(stored.contains(glyph.as_str()));
    assert!(stored.starts_with(SAVED_BIO), "the saved tokens kept");

    // The answer fills the field again: by name, the cursor at the end.
    let model = rig
        .field_until("the answer by name", |model| {
            model.text.matches(":wave:").count() == 2 && model.length == utf16_len(&stored)
        })
        .await;
    assert!(!model.text.contains('<'), "no wire token in the field");
    assert_eq!(model.cursor, model.text.len());
    assert_eq!(rig.shown(), model.text);
    assert!(selectors::bar(&app).is_none(), "clean after the save");
    assert_clean_log();
}

/// Item 5 without `feature_global_expressions`.
#[tokio::test(flavor = "multi_thread")]
async fn without_global_expressions_custom_emoji_are_rewritten() {
    let mut rig = Rig::start("profile_bio_plain").await;
    rig.wait_for("Studio's emoji", |app| {
        app.guilds.by_id.contains_key(&STUDIO)
    })
    .await;
    rig.open_profile_tab().await;
    // Saved from elsewhere, the custom emoji is already rewritten to `:wave:`: the field shows
    // the same text, without the emoji's span.
    let rewritten = SAVED_BIO.replace(WAVE_WIRE, ":wave:");
    assert_eq!(rig.saved_elsewhere(SAVED_BIO).await, rewritten);
    let model = rig
        .field_until("the saved bio", |model| model.text == SAVED_DISPLAY)
        .await;
    assert_eq!(model.spans.len(), 2, "the mentions only");

    // The popup offers Unicode emoji only.
    rig.type_text(" :wa").await;
    let popup = rig
        .field_until("the popup", |model| model.autocomplete.is_some())
        .await
        .autocomplete
        .expect("the popup");
    let rows = emoji_rows(&popup);
    assert!(!rows.is_empty());
    assert!(
        rows.iter().all(is_unicode),
        "no custom emoji without the grant"
    );
    rig.key(Key::Escape).await;
    for _ in 0..3 {
        rig.edit(Edit::Backspace).await;
    }
    rig.field_until("the trigger erased", |model| {
        model.text == format!("{SAVED_DISPLAY} ")
    })
    .await;

    // The picker shows the custom emoji locked (hidden, counted for the banner).
    rig.field(rich_field::Message::EmojiButton(Rectangle::default()))
        .await;
    let picker = expressions::emoji_model(&rig.now(), &rig.local.expressions);
    assert!(picker.locked_count >= 2, "Studio's emoji are locked");
    assert!(
        picker
            .sections
            .iter()
            .flat_map(|section| &section.items)
            .all(|cell| is_unicode(&cell.emoji)),
        "no custom emoji may be picked"
    );
    assert!(rig.local.expressions.close());

    // A raw custom emoji typed, saved: the server rewrites it to `:party:`. The literal
    // `:wave:` of the saved text is converted as typed text is on the first edit: no custom
    // emoji may be used, so it is the Unicode wave (spec §13 item 5).
    rig.type_text("<:party:1554247000000000052>").await;
    let sent = format!(
        "{} <:party:1554247000000000052>",
        SAVED_BIO.replace(WAVE_WIRE, UNICODE_WAVE)
    );
    rig.wait_for("the raw token in the draft", |app| draft_bio(app) == sent)
        .await;
    let app = rig.save_and_settle().await;
    let patches = rig.global_patches_when(1).await;
    assert_eq!(patches[0]["request"]["bio"], sent.as_str());
    let stored = sent.replace("<:party:1554247000000000052>", ":party:");
    assert_eq!(rig.stored_bio(&app).await, stored);
    assert_eq!(
        patches[0]["response"]["bio"],
        stored.as_str(),
        "the answer carries the bio as stored"
    );
    // The field shows what the server stored.
    let model = rig
        .field_until("the rewritten bio", |model| {
            model.text == format!("{} :party:", SAVED_DISPLAY.replace(":wave:", UNICODE_WAVE))
        })
        .await;
    assert_eq!(
        model.spans.len(),
        2,
        "the mentions only; the emoji are text now"
    );
    assert_eq!(rig.shown(), model.text);
    assert!(selectors::bar(&app).is_none());
    assert_clean_log();
}

/// Items 6 and 8.
#[tokio::test(flavor = "multi_thread")]
async fn a_bio_from_elsewhere_keeps_its_mentions() {
    let mut rig = Rig::start("profile_bio").await;
    rig.open_profile_tab().await;
    assert_eq!(
        rig.saved_elsewhere(SAVED_BIO).await,
        SAVED_BIO,
        "kept as sent (granted)"
    );
    let model = rig
        .field_until("the saved bio by name", |model| model.text == SAVED_DISPLAY)
        .await;
    assert!(model.text.contains("@ada") && model.text.contains("#general"));

    rig.type_text(" Hi.").await;
    let app = rig.save_and_settle().await;
    let stored = rig.stored_bio(&app).await;
    assert_eq!(stored, format!("{SAVED_BIO} Hi."));
    assert!(
        stored.contains(&format!("<@{ADA}>")),
        "the friend's mention kept"
    );
    assert!(
        stored.contains(&format!("<#{GENERAL}>")),
        "the channel's mention kept"
    );
    rig.field_until("the answer by name", |model| {
        model.text == format!("{SAVED_DISPLAY} Hi.")
    })
    .await;

    // Item 8: an edit, then "Reset": the saved bio back by name, in the box too.
    rig.type_text(" Unsaved").await;
    rig.wait_for("the bar", |app| selectors::bar(app).is_some())
        .await;
    rig.click(Screen::ProfileReset).await;
    let model = rig
        .field_until("the saved bio back", |model| {
            model.text == format!("{SAVED_DISPLAY} Hi.")
        })
        .await;
    assert_eq!(model.spans.len(), 3, "by name again");
    assert_eq!(rig.shown(), model.text, "the box shows it");
    assert!(selectors::bar(&rig.now()).is_none());
    assert_clean_log();
}

/// Review Focus 1: a bio with tokens opens clean and stays byte-identical through the save of
/// another field.
#[tokio::test(flavor = "multi_thread")]
async fn another_field_saved_leaves_the_bio_alone() {
    let mut rig = Rig::start("profile_bio").await;
    rig.open_profile_tab().await;
    rig.saved_elsewhere(SAVED_BIO).await;
    rig.field_until("the saved bio by name", |model| model.text == SAVED_DISPLAY)
        .await;
    assert!(
        selectors::bar(&rig.now()).is_none(),
        "filling leaves the form clean"
    );

    rig.page(profile::Message::Pronouns("they/them".to_owned()))
        .await;
    let app = rig.save_and_settle().await;
    let patches = rig.global_patches_when(1).await;
    let request = patches[0]["request"].as_object().expect("a JSON body");
    assert!(request.contains_key("pronouns"));
    assert!(!request.contains_key("bio"), "the bio is not sent");
    assert_eq!(rig.stored_bio(&app).await, SAVED_BIO, "byte for byte");
    assert_eq!(draft_bio(&app), SAVED_BIO);
    assert_eq!(rig.model().text, SAVED_DISPLAY);
    assert_clean_log();
}

/// Item 7, and the box after a refused keystroke.
#[tokio::test(flavor = "multi_thread")]
async fn the_limit_holds_end_to_end() {
    let mut rig = Rig::start("profile_bio").await;
    rig.open_profile_tab().await;
    rig.saved_elsewhere(SAVED_BIO).await;
    rig.field_until("the saved bio by name", |model| model.text == SAVED_DISPLAY)
        .await;

    // A paste longer than what is left is cut to fit, counted in wire units: the saved
    // `:wave:` counts as its 26 units.
    rig.paste(&"x".repeat(BIO_MAX)).await;
    let model = rig
        .field_until("the paste cut", |model| model.length == BIO_MAX)
        .await;
    let fits = BIO_MAX - utf16_len(SAVED_BIO);
    assert_eq!(model.text, format!("{SAVED_DISPLAY}{}", "x".repeat(fits)));
    assert_eq!(rig.shown(), model.text, "the box shows the cut text");
    assert_eq!(rich_field::left(&model), 0);

    // A keystroke at 0 is refused, and the box takes it back out (the store's revision).
    let revision = model.revision;
    rig.type_text("y").await;
    let refused = rig
        .field_until("the refusal", |model| model.revision > revision)
        .await;
    assert_eq!(refused.text, model.text, "nothing typed past the limit");
    assert_eq!(
        rig.shown(),
        model.text,
        "the refused key is not left in the box"
    );

    // A pick that does not fit inserts nothing and raises "About me is too long".
    rig.pick(is_unicode).await;
    let alert = rig.field_until("the alert", |model| model.too_long).await;
    assert_eq!(alert.text, model.text, "nothing inserted");
    rig.page(profile::Message::BioTooLongDismissed).await;
    rig.field_until("the alert dismissed", |model| !model.too_long)
        .await;

    // Saved at the limit: the devserver takes it.
    let app = rig.save_and_settle().await;
    assert!(app.profile_edit.errors.bio.is_none(), "no refusal");
    let stored = rig.stored_bio(&app).await;
    assert_eq!(utf16_len(&stored), BIO_MAX);
    assert!(
        rig.rest()
            .iter()
            .all(|line| !line.to_string().contains("CONTENT_EXCEEDS_MAX_LENGTH")),
        "the devserver never refused the length"
    );
    assert_clean_log();
}

/// Item 10: a community's "About me".
#[tokio::test(flavor = "multi_thread")]
async fn the_community_bio() {
    let mut rig = Rig::start("community_profile").await;
    rig.open_profile_tab().await;
    rig.saved_elsewhere(GLOBAL_BIO).await;
    let global = draft_bio(&rig.now());
    assert_eq!(global, GLOBAL_BIO);
    let app = rig.choose(FORKED).await;
    assert_eq!(
        app.profile_edit.bio.owner,
        BioOwner::Community(FORKED),
        "the field edits Forked's bio"
    );
    let model = selectors::bio_editor(&app);
    assert_eq!(model.text, "", "no community bio yet");
    assert_eq!(
        model.placeholder, GLOBAL_BIO,
        "the global bio as the placeholder"
    );
    assert_ne!(model.placeholder, BIO_PLACEHOLDER);
    assert_eq!(model.max, BIO_MAX.min(320));
    assert!(!model.disabled && !model.dimmed);

    // Markdown and a completed Unicode emoji (no custom one: the instance grants none).
    rig.type_text("**Hi** from Forked :smil").await;
    let emoji = rig.complete(is_unicode).await;
    let glyph = unicode(&emoji).to_owned();
    rig.field_until("the emoji in the field", |model| {
        model.text.contains(glyph.as_str())
    })
    .await;
    let sent = rig
        .now()
        .profile_edit
        .community
        .as_ref()
        .and_then(|edit| edit.form.as_ref())
        .expect("the community form")
        .draft
        .bio
        .clone();
    assert!(sent.starts_with("**Hi** from Forked ") && sent.contains(glyph.as_str()));
    assert_eq!(
        draft_bio(&rig.now()),
        global,
        "the global draft is untouched"
    );

    let app = rig.save_and_settle().await;
    let path = format!("/api/v1/guilds/{FORKED}/members/@me");
    let patches = rig.patches(&path);
    assert_eq!(patches.len(), 1, "one community save");
    assert_eq!(patches[0]["request"]["bio"], sent.trim());
    assert!(
        rig.patches("/api/v1/users/@me").is_empty(),
        "the global profile is not saved"
    );
    assert_eq!(
        rig.stored_community_bio(&app, FORKED).await.as_deref(),
        Some(sent.trim())
    );
    assert_eq!(
        rig.stored_bio(&app).await,
        GLOBAL_BIO,
        "the global bio unchanged"
    );
    let model = selectors::bio_editor(&app);
    assert_eq!(model.text, sent.trim());
    assert_eq!(rig.shown(), model.text);
    assert_clean_log();

    // Without per-community profiles the field is greyed and takes nothing.
    let mut rig = Rig::start("community_profile_off").await;
    rig.open_profile_tab().await;
    rig.choose(FORKED).await;
    let model = rig.model();
    assert!(
        model.disabled && model.dimmed,
        "disabled and at half opacity"
    );
    rig.type_text("nope").await;
    rig.field(rich_field::Message::EmojiButton(Rectangle::default()))
        .await;
    assert!(
        !rig.local.expressions.is_open(),
        "the emoji button is inert"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    let app = rig.now();
    assert_eq!(selectors::bio_editor(&app).text, "");
    assert!(selectors::bar(&app).is_none(), "nothing to save");
    assert_clean_log();
}

/// Item 11: the log holds no bio text after a marked bio is typed, completed and saved.
#[tokio::test(flavor = "multi_thread")]
async fn the_log_holds_no_bio_text() {
    let mut rig = Rig::start("profile_bio").await;
    rig.wait_for("Studio's emoji", |app| {
        app.guilds.by_id.contains_key(&STUDIO)
    })
    .await;
    rig.open_profile_tab().await;
    rig.saved_elsewhere(SAVED_BIO).await;
    rig.field_until("the saved bio by name", |model| model.text == SAVED_DISPLAY)
        .await;
    rig.type_text(&format!(" {MARK} :wav")).await;
    rig.complete(is_wave).await;
    rig.pick(is_unicode).await;
    let app = rig.save_and_settle().await;
    let stored = rig.stored_bio(&app).await;
    assert!(stored.contains(MARK) && stored.matches(WAVE_WIRE).count() == 2);
    // The settings screen's messages, the store's actions and the model print lengths.
    let printed = format!(
        "{:?} {:?} {:?}",
        app.profile_edit.bio,
        selectors::bio_editor(&app),
        rig.local.settings.profile.bio,
    );
    assert!(!printed.contains(MARK), "a Debug output holds the bio");
    assert_clean_log();
}

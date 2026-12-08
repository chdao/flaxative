//! The bio editor's reducer (Bio editor plan, Task 5; spec §5.1–§5.6, §5.10): filling from
//! the draft's bio without touching it, edits written back as wire text, the limit in UTF-16
//! units of wire text, `:name` completion and picks.

#[path = "support/profile.rs"]
mod support;

use flaxative_core::chat::autocomplete::{
    AutocompleteItem, AutocompleteSection, Place, Trigger, emoji_results,
};
use flaxative_core::chat::composer::MentionKind;
use flaxative_core::chat::content::utf16_len;
use flaxative_core::chat::port::{AutocompleteAction, EmojiRef};
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::profile_edit::bio::{BioAction, BioOwner};
use flaxative_core::profile_edit::community::ProfileScope;
use flaxative_core::profile_edit::{self, ProfileAction, ProfileEdit, ProfileField};
use flaxative_core::selectors::profile::user_tag;
use flaxative_core::{ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::limits::LimitConfig;
use fluxer_proto::{
    GatewayEvent, GuildMember, LoginResponse, ReadyPayload, Snowflake, UserProfileResponse,
    WellKnown,
};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use support::{answer, open_tab, profile, save, user, user_update};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const WAVE: Snowflake = Snowflake(3);
/// The first community of the READY fixture, which has the emoji of [`app_with`].
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const PARTY: Snowflake = Snowflake(5);

/// Logged in, `READY` with the own bio `bio`, the emoji `blobwave` (still, id 3) and `blobparty`
/// (animated, id 5) in the fixture's guild; `bio_max` and (or not) global expressions
/// granted by the instance, with per-community profiles.
fn app_with(bio: &str, global_expressions: bool, bio_max: u64) -> App {
    app_with_limits(bio, global_expressions, bio_max, true)
}

/// [`app_with`], per-community profiles on or off.
fn app_with_limits(bio: &str, global_expressions: bool, bio_max: u64, per_guild: bool) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": {
            "max_bio_length": bio_max,
            "feature_global_expressions": u8::from(global_expressions),
            "feature_per_guild_profiles": u8::from(per_guild)
        } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let mut ready = frame["d"].clone();
    ready["user"]["bio"] = json!(bio);
    ready["guilds"][0]["emojis"] = json!([
        {"id": WAVE.0.to_string(), "name": "blobwave", "animated": false},
        {"id": PARTY.0.to_string(), "name": "blobparty", "animated": true}
    ]);
    let ready: ReadyPayload = serde_json::from_value(ready).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

/// [`app_with`] with global expressions and the default limit, on Settings → Profile.
fn on_profile(bio: &str) -> App {
    let mut app = app_with(bio, true, 320);
    open_tab(&mut app);
    app
}

fn bio(action: BioAction) -> CoreEvent {
    profile(ProfileAction::Bio(action))
}

/// The text box now shows `text`, the cursor at its end.
fn typed(app: &mut App, text: &str) {
    app.apply(bio(BioAction::Edited {
        text: text.to_owned(),
        cursor: text.len(),
    }));
}

fn shown(app: &App) -> &str {
    &app.profile_edit.bio.field.text
}

fn draft_bio(app: &App) -> &str {
    &app.profile_edit.form.as_ref().expect("the form").draft.bio
}

fn dirty(app: &App) -> bool {
    profile_edit::dirty(app.profile_edit.form.as_ref().expect("the form"))
}

fn smile() -> String {
    let (emoji, tone) = flaxative_emoji::dataset()
        .by_shortcode("smile")
        .expect("smile is a shortcode");
    emoji.with_skin(tone).into_owned()
}

fn wave() -> EmojiRef {
    EmojiRef::Custom {
        id: WAVE,
        name: "blobwave".to_owned(),
        animated: false,
    }
}

fn party() -> EmojiRef {
    EmojiRef::Custom {
        id: PARTY,
        name: "blobparty".to_owned(),
        animated: true,
    }
}

fn count(sections: &[AutocompleteSection]) -> usize {
    sections.iter().map(|section| section.items.len()).sum()
}

fn nth(sections: &[AutocompleteSection], index: usize) -> AutocompleteItem {
    sections
        .iter()
        .flat_map(|section| &section.items)
        .nth(index)
        .expect("a result")
        .clone()
}

#[test]
fn filling_never_touches_the_draft() {
    let saved = format!(
        ":smile: <@&4> <@999> <:blobwave:3> <@{}> <#{}>",
        ADA.0, GENERAL.0
    );
    let mut app = app_with(&saved, true, 320);
    // Without a form the editor holds the account's bio.
    assert_eq!(app.profile_edit.bio.wire(), saved);
    open_tab(&mut app);
    let ada = user_tag(
        app.users.get(ADA).expect("ada"),
        app.session.unique_usernames,
    );
    let expected = format!(":smile: <@&4> <@999> :blobwave: @{ada} #general");
    assert!(!dirty(&app));
    assert_eq!(draft_bio(&app), saved);
    assert_eq!(shown(&app), expected);
    assert_eq!(app.profile_edit.bio.field.cursor, expected.len());
    assert_eq!(app.profile_edit.bio.field.mentions.len(), 3);
    // Saving another field leaves the bio byte-identical.
    app.apply(profile(ProfileAction::Edit(ProfileField::Pronouns(
        "she/her".to_owned(),
    ))));
    let effects = save(&mut app);
    let sent = support::only_sent(&effects);
    assert!(sent.patch.bio.is_none());
    assert_eq!(draft_bio(&app), saved);
}

#[test]
fn an_edit_writes_the_wire_text() {
    let mut app = on_profile("Hi <:blobwave:3>");
    assert_eq!(shown(&app), "Hi :blobwave:");
    typed(&mut app, "Hi :blobwave:!");
    assert_eq!(draft_bio(&app), "Hi <:blobwave:3>!");
    assert_eq!(app.profile_edit.bio.wire(), "Hi <:blobwave:3>!");
    assert!(dirty(&app));
    typed(&mut app, "Hi :blobwave:");
    assert_eq!(draft_bio(&app), "Hi <:blobwave:3>");
    assert!(!dirty(&app));
    // A cursor move alone writes nothing.
    app.apply(bio(BioAction::Edited {
        text: "Hi :blobwave:".to_owned(),
        cursor: 2,
    }));
    assert_eq!(app.profile_edit.bio.field.cursor, 2);
    assert_eq!(app.profile_edit.bio.field.mentions.len(), 1);
}

#[test]
fn refilled_when_the_draft_changes_from_outside() {
    let mut app = on_profile("Hi <:blobwave:3>");
    let refilled = |app: &App, text: &str| {
        let editor = &app.profile_edit.bio;
        assert_eq!(editor.field.text, text);
        assert_eq!(editor.field.cursor, text.len());
        assert!(editor.autocomplete.trigger.is_none());
        assert!(!editor.too_long);
    };
    // Reset.
    typed(&mut app, "Hi :blobwave: :sm");
    assert!(app.profile_edit.bio.autocomplete.trigger.is_some());
    app.apply(profile(ProfileAction::Reset));
    refilled(&app, "Hi :blobwave:");
    // A save's answer with the bio the server rewrote.
    typed(&mut app, "Hi :blobwave: again");
    save(&mut app);
    let answered = answer(&app, |user| user.bio = Some(":blobwave: again".to_owned()));
    app.apply(answered);
    refilled(&app, ":blobwave: again");
    assert!(app.profile_edit.bio.field.mentions.is_empty());
    // A USER_UPDATE on a clean form.
    let update = user_update(&app, |user| user.bio = Some(format!("<@{}>", ADA.0)));
    app.apply(update);
    let ada = user_tag(
        app.users.get(ADA).expect("ada"),
        app.session.unique_usernames,
    );
    refilled(&app, &format!("@{ada}"));
    // A plain `ProfileField::Bio`.
    app.apply(profile(ProfileAction::Edit(ProfileField::Bio(format!(
        "<#{}>",
        GENERAL.0
    )))));
    refilled(&app, "#general");
    assert_eq!(
        app.profile_edit.bio.field.mentions[0].kind,
        MentionKind::Channel(GENERAL)
    );
}

#[test]
fn a_dirty_form_is_not_refilled_by_user_update() {
    let mut app = on_profile("Hello");
    typed(&mut app, "Mine");
    let update = user_update(&app, |user| user.bio = Some("From the phone".to_owned()));
    app.apply(update);
    assert_eq!(shown(&app), "Mine");
    assert_eq!(draft_bio(&app), "Mine");
}

#[test]
fn typing_at_the_limit_changes_nothing() {
    let full = "a".repeat(20);
    let mut app = app_with(&full, true, 20);
    open_tab(&mut app);
    // Nothing but the revision, which tells the box to put the store's text back.
    let unchanged = |app: &App, before: &ProfileEdit| {
        let mut now = app.profile_edit.clone();
        assert_eq!(now.bio.revision, before.bio.revision + 1);
        now.bio.revision = before.bio.revision;
        assert_eq!(&now, before);
    };
    let before = app.profile_edit.clone();
    typed(&mut app, &format!("{full}b"));
    unchanged(&app, &before);
    // In the middle too.
    app.apply(bio(BioAction::Edited {
        text: full.clone(),
        cursor: 2,
    }));
    let before = app.profile_edit.clone();
    app.apply(bio(BioAction::Edited {
        text: format!("aa b{}", &full[2..]),
        cursor: 4,
    }));
    unchanged(&app, &before);
}

#[test]
fn a_paste_is_cut_in_wire_units() {
    let mut app = app_with("", true, 20);
    open_tab(&mut app);
    app.apply(bio(BioAction::Emoji(wave())));
    assert_eq!(draft_bio(&app), "<:blobwave:3>");
    let room = 20 - utf16_len("<:blobwave:3>");
    let paste = "0123456789abcdefghij";
    typed(&mut app, &format!(":blobwave:{paste}"));
    let kept = &paste[..room];
    assert_eq!(shown(&app), format!(":blobwave:{kept}"));
    assert_eq!(draft_bio(&app), format!("<:blobwave:3>{kept}"));
    assert_eq!(app.profile_edit.bio.field.cursor, shown(&app).len());
    // A paste before the text keeps the cursor after what was kept.
    let mut app = app_with("xyz", true, 5);
    open_tab(&mut app);
    app.apply(bio(BioAction::Edited {
        text: "12345xyz".to_owned(),
        cursor: 5,
    }));
    assert_eq!(shown(&app), "12xyz");
    assert_eq!(app.profile_edit.bio.field.cursor, 2);
}

#[test]
fn a_cut_never_splits_a_character() {
    let mut app = app_with("", true, 5);
    open_tab(&mut app);
    typed(&mut app, "ab\u{1f600}\u{1f600}");
    assert_eq!(shown(&app), "ab\u{1f600}");
    assert_eq!(draft_bio(&app), "ab\u{1f600}");
    let mut app = app_with("", true, 5);
    open_tab(&mut app);
    typed(&mut app, "a\u{1f600}\u{1f600}");
    assert_eq!(draft_bio(&app), "a\u{1f600}\u{1f600}");
}

#[test]
fn a_typed_shortcode_counts_as_its_wire_form() {
    // `:smile:` is 7 units shown, 2 on the wire: it fits where its letters would not.
    let mut app = app_with("12345678", true, 10);
    open_tab(&mut app);
    typed(&mut app, "12345678:smile:");
    assert_eq!(draft_bio(&app), format!("12345678{}", smile()));
    // A custom emoji's wire form is longer than its name: cut until it fits.
    let mut app = app_with("", true, 12);
    open_tab(&mut app);
    typed(&mut app, ":blobwave:");
    assert_eq!(draft_bio(&app), ":blobwave");
}

#[test]
fn a_pick_that_does_not_fit_raises_the_alert() {
    // From the picker.
    let mut app = app_with("123456789", true, 10);
    open_tab(&mut app);
    let before = draft_bio(&app).to_owned();
    app.apply(bio(BioAction::Emoji(EmojiRef::Unicode(
        "\u{1f600}".to_owned(),
    ))));
    assert!(app.profile_edit.bio.too_long);
    assert_eq!(draft_bio(&app), before);
    assert_eq!(shown(&app), before);
    app.apply(bio(BioAction::DismissTooLong));
    assert!(!app.profile_edit.bio.too_long);
    app.apply(bio(BioAction::Emoji(wave())));
    assert!(app.profile_edit.bio.too_long);
    typed(&mut app, "12345678");
    assert!(!app.profile_edit.bio.too_long);
    // From the popup.
    let mut app = app_with("", true, 16);
    open_tab(&mut app);
    typed(&mut app, "1234567 :blobw");
    assert_eq!(
        app.profile_edit.bio.autocomplete.trigger,
        Some(Trigger::Emoji("blobw".to_owned()))
    );
    let sections = emoji_results(&app, Place::Anywhere, "blobw");
    let index = sections
        .iter()
        .flat_map(|section| &section.items)
        .position(|item| matches!(item, AutocompleteItem::Emoji { emoji, .. } if *emoji == wave()))
        .expect("wave is offered");
    app.apply(bio(BioAction::Autocomplete(AutocompleteAction::Select(
        index,
    ))));
    assert!(app.profile_edit.bio.too_long);
    assert_eq!(draft_bio(&app), "1234567 :blobw");
}

#[test]
fn popup_follows_the_text() {
    let mut app = on_profile("");
    typed(&mut app, "hi :sm");
    let popup = &app.profile_edit.bio.autocomplete;
    assert_eq!(popup.trigger, Some(Trigger::Emoji("sm".to_owned())));
    assert_eq!(popup.selected, 0);
    let sections = emoji_results(&app, Place::Anywhere, "sm");
    let total = count(&sections);
    assert!(total >= 2, "{total}");
    let key = |app: &mut App, action| app.apply(bio(BioAction::Autocomplete(action)));
    key(&mut app, AutocompleteAction::Up);
    assert_eq!(app.profile_edit.bio.autocomplete.selected, total - 1);
    key(&mut app, AutocompleteAction::Down);
    assert_eq!(app.profile_edit.bio.autocomplete.selected, 0);
    key(&mut app, AutocompleteAction::Down);
    assert_eq!(app.profile_edit.bio.autocomplete.selected, 1);
    // Dismiss holds until the trigger text changes.
    key(&mut app, AutocompleteAction::Dismiss);
    assert!(app.profile_edit.bio.autocomplete.dismissed);
    key(&mut app, AutocompleteAction::Down);
    assert_eq!(app.profile_edit.bio.autocomplete.selected, 1);
    typed(&mut app, "hi :smi");
    assert!(!app.profile_edit.bio.autocomplete.dismissed);
    typed(&mut app, "hi :sm");
    // Select(1) replaces `:sm` with that emoji and a space, and closes.
    let item = nth(&sections, 1);
    let AutocompleteItem::Emoji { emoji, name } = item else {
        panic!("an emoji");
    };
    key(&mut app, AutocompleteAction::Select(1));
    let inserted = match &emoji {
        EmojiRef::Unicode(surrogates) => surrogates.clone(),
        EmojiRef::Custom { .. } => format!(":{name}:"),
    };
    assert_eq!(shown(&app), format!("hi {inserted} "));
    assert_eq!(app.profile_edit.bio.field.cursor, shown(&app).len());
    assert!(app.profile_edit.bio.autocomplete.trigger.is_none());
    // No other trigger opens anything.
    for text in ["@a", "#a", "/gif x", "+:sm", "a:sm"] {
        typed(&mut app, text);
        assert!(
            app.profile_edit.bio.autocomplete.trigger.is_none(),
            "{text:?}"
        );
    }
}

#[test]
fn picked_emoji_forms() {
    let mut app = on_profile("ab");
    // At the cursor, the cursor after it.
    app.apply(bio(BioAction::Edited {
        text: "ab".to_owned(),
        cursor: 1,
    }));
    app.apply(bio(BioAction::Emoji(EmojiRef::Unicode(
        "\u{1f600}".to_owned(),
    ))));
    assert_eq!(shown(&app), "a\u{1f600}b");
    assert!(app.profile_edit.bio.field.mentions.is_empty());
    assert_eq!(app.profile_edit.bio.field.cursor, 1 + "\u{1f600}".len());
    app.apply(bio(BioAction::Emoji(wave())));
    assert_eq!(shown(&app), "a\u{1f600}:blobwave:b");
    assert_eq!(app.profile_edit.bio.field.spans(), vec![5..15]);
    assert_eq!(app.profile_edit.bio.field.cursor, 15);
    app.apply(bio(BioAction::Emoji(party())));
    assert_eq!(shown(&app), "a\u{1f600}:blobwave::blobparty:b");
    assert_eq!(draft_bio(&app), "a\u{1f600}<:blobwave:3><a:blobparty:5>b");
    assert!(dirty(&app));
}

#[test]
fn typed_shortcode_converts_by_usability() {
    for global in [true, false] {
        let mut app = app_with("", global, 320);
        open_tab(&mut app);
        typed(&mut app, ":blobwave: :smile: :)");
        let wave = if global {
            "<:blobwave:3>"
        } else {
            ":blobwave:"
        };
        assert_eq!(
            draft_bio(&app),
            format!("{wave} {} :)", smile()),
            "{global}"
        );
    }
}

#[test]
fn the_bio_error_clears_on_an_edit() {
    let mut app = on_profile("Hello");
    app.profile_edit.errors.bio = Some("Not allowed".to_owned());
    app.profile_edit.errors.pronouns = Some("Nope".to_owned());
    typed(&mut app, "Hello!");
    assert!(app.profile_edit.errors.bio.is_none());
    assert!(app.profile_edit.errors.pronouns.is_some());
}

#[test]
fn edits_are_ignored_while_logged_out() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let before = app.profile_edit.clone();
    typed(&mut app, "Hello");
    app.apply(bio(BioAction::Emoji(wave())));
    assert_eq!(app.profile_edit, before);
    assert_eq!(app.profile_edit, ProfileEdit::default());
}

// --- Properties -----------------------------------------------------------------------------

/// Pieces of text an edit inserts: plain text, shortcodes that do and do not convert, the
/// start of a trigger, astral and multi-byte characters, a token, a code marker.
const PIECES: &[&str] = &[
    "a",
    " ",
    "bc",
    ":blobwave:",
    ":blobparty:",
    ":smile:",
    ":sm",
    "\u{1f600}",
    "\u{e9}",
    "<@1554240000000000002>",
    "`",
    "0123456789",
];

#[derive(Clone, Debug)]
enum Step {
    /// The text box: replace the characters `at..at + delete` (as fractions of the text)
    /// with `insert`, the cursor after it.
    Edit {
        at: u8,
        delete: u8,
        insert: String,
    },
    Cursor(u8),
    Emoji(u8),
    Key(AutocompleteAction),
    Field(String),
    Reset,
    SaveAndAnswer,
    UserUpdate(String),
    OpenTab,
    Close,
    /// "Profile type": the community, or the global profile.
    SelectCommunity,
    SelectGlobal,
    /// The community's profile answered with this bio.
    CommunityAnswer(String),
}

fn piece_text() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(PIECES), 0..4).prop_map(|pieces| pieces.concat())
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        6 => (any::<u8>(), 0u8..4, piece_text())
            .prop_map(|(at, delete, insert)| Step::Edit { at, delete, insert }),
        1 => any::<u8>().prop_map(Step::Cursor),
        2 => (0u8..3).prop_map(Step::Emoji),
        2 => prop_oneof![
            Just(AutocompleteAction::Up),
            Just(AutocompleteAction::Down),
            Just(AutocompleteAction::Dismiss),
            (0usize..3).prop_map(AutocompleteAction::Select),
        ]
        .prop_map(Step::Key),
        1 => piece_text().prop_map(Step::Field),
        1 => Just(Step::Reset),
        1 => Just(Step::SaveAndAnswer),
        1 => piece_text().prop_map(Step::UserUpdate),
        1 => Just(Step::OpenTab),
        1 => Just(Step::Close),
        2 => Just(Step::SelectCommunity),
        1 => Just(Step::SelectGlobal),
        2 => piece_text().prop_map(Step::CommunityAnswer),
    ]
}

/// The character boundary at `fraction`/255 of `text`.
fn boundary(text: &str, fraction: u8) -> usize {
    let chars = text.chars().count();
    let index = chars * usize::from(fraction) / 255;
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(at, _)| at)
}

fn apply(app: &mut App, step: &Step) {
    match step {
        Step::Edit { at, delete, insert } => {
            let text = app.profile_edit.bio.field.text.clone();
            let start = boundary(&text, *at);
            let end = text[start..]
                .char_indices()
                .nth(usize::from(*delete))
                .map_or(text.len(), |(at, _)| start + at);
            let new = format!("{}{insert}{}", &text[..start], &text[end..]);
            app.apply(bio(BioAction::Edited {
                text: new,
                cursor: start + insert.len(),
            }));
        }
        Step::Cursor(at) => {
            let text = app.profile_edit.bio.field.text.clone();
            let cursor = boundary(&text, *at);
            app.apply(bio(BioAction::Edited { text, cursor }));
        }
        Step::Emoji(which) => {
            let emoji = match which {
                0 => wave(),
                1 => party(),
                _ => EmojiRef::Unicode("\u{1f600}".to_owned()),
            };
            app.apply(bio(BioAction::Emoji(emoji)));
        }
        Step::Key(action) => {
            app.apply(bio(BioAction::Autocomplete(*action)));
        }
        Step::Field(text) => {
            app.apply(profile(ProfileAction::Edit(ProfileField::Bio(
                text.clone(),
            ))));
        }
        Step::Reset => {
            app.apply(profile(ProfileAction::Reset));
        }
        Step::SaveAndAnswer => {
            let effects = save(app);
            if member_saved(&effects) {
                let saved = community_saved(app);
                app.apply(saved);
            }
            if !support::sent(&effects).is_empty() {
                let stored = app
                    .profile_edit
                    .form
                    .as_ref()
                    .map(|form| form.draft.bio.trim().to_owned())
                    .filter(|bio| !bio.is_empty());
                let answered = answer(app, |user| user.bio = stored);
                app.apply(answered);
            }
        }
        Step::UserUpdate(text) => {
            let update = user_update(app, |user| user.bio = Some(text.clone()));
            app.apply(update);
        }
        Step::OpenTab => {
            open_tab(app);
        }
        Step::Close => {
            app.apply(user(UserAction::CloseSettings));
        }
        Step::SelectCommunity => select(app, ProfileScope::Community(GUILD)),
        Step::SelectGlobal => select(app, ProfileScope::Global),
        Step::CommunityAnswer(text) => {
            let answered = community_answer(app, Some(text));
            app.apply(answered);
        }
    }
}

/// The scope's draft bio: the community draft's (empty while it loads), or the global
/// draft's, or the account's without a form.
fn target(app: &App) -> String {
    if let ProfileScope::Community(guild_id) = app.profile_edit.scope {
        return app
            .profile_edit
            .community
            .as_ref()
            .filter(|community| community.guild_id == guild_id)
            .and_then(|community| community.form.as_ref())
            .map(|form| form.draft.bio.clone())
            .unwrap_or_default();
    }
    match &app.profile_edit.form {
        Some(form) => form.draft.bio.clone(),
        None => app
            .session
            .user()
            .and_then(|me| me.bio.clone())
            .unwrap_or_default(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Review Focus 1: after every event the editor's wire text is the draft's bio.
    #[test]
    fn editor_wire_equals_draft_bio(
        steps in prop::collection::vec(step(), 1..24),
        global in any::<bool>(),
    ) {
        let mut app = app_with("Hi <:blobwave:3> :smile:", global, 320);
        open_tab(&mut app);
        prop_assert_eq!(app.profile_edit.bio.wire(), target(&app));
        for step in &steps {
            apply(&mut app, step);
            prop_assert_eq!(app.profile_edit.bio.wire(), target(&app), "after {:?}", step);
        }
    }

    /// Review Focus 3: no sequence of typing, pasting, picking and completing leaves a draft
    /// bio longer than the limit in UTF-16 units of wire text.
    #[test]
    fn no_sequence_passes_the_limit(
        steps in prop::collection::vec(step(), 1..24),
        global in any::<bool>(),
        max in 6u64..24,
    ) {
        let mut app = app_with("", global, max);
        open_tab(&mut app);
        let max = usize::try_from(max).expect("small");
        for step in &steps {
            // Server-side changes may carry any bio; the limit is the editor's.
            if matches!(step, Step::UserUpdate(_) | Step::CommunityAnswer(_)) {
                continue;
            }
            apply(&mut app, step);
            let bio = target(&app);
            prop_assert!(utf16_len(&bio) <= max, "{} units after {:?}", utf16_len(&bio), step);
        }
    }
}

#[test]
fn a_refused_or_cut_edit_bumps_the_revision() {
    let full = "a".repeat(20);
    let mut app = app_with(&full, true, 20);
    open_tab(&mut app);
    let revision = |app: &App| flaxative_core::selectors::profile_edit::bio_editor(app).revision;
    let start = revision(&app);
    // Accepted as typed: no bump.
    typed(&mut app, &"a".repeat(19));
    assert_eq!(revision(&app), start);
    typed(&mut app, &full);
    assert_eq!(revision(&app), start);
    // Refused at the limit: the store keeps a text the box showed before, so only the
    // revision tells the box to put it back.
    typed(&mut app, &format!("{full}b"));
    assert_eq!(shown(&app), full);
    assert_eq!(revision(&app), start + 1);
    // Cut: the box shows what was kept.
    typed(&mut app, &"a".repeat(18));
    typed(&mut app, &format!("{}bcd", "a".repeat(18)));
    assert_eq!(shown(&app), format!("{}bc", "a".repeat(18)));
    assert_eq!(revision(&app), start + 2);
    // A cursor move is no answer.
    app.apply(bio(BioAction::Edited {
        text: shown(&app).to_owned(),
        cursor: 0,
    }));
    assert_eq!(revision(&app), start + 2);
    // Filling again bumps it, too.
    app.apply(profile(ProfileAction::Reset));
    assert_eq!(shown(&app), full);
    assert_eq!(revision(&app), start + 3);
}

// --- The community bio (Bio editor plan, Task 11; spec §5.11) -------------------------------

fn me_id(app: &App) -> Snowflake {
    app.session.user().expect("logged in").id
}

fn user_json(id: Snowflake) -> Value {
    json!({ "id": id.0.to_string(), "username": "charles", "discriminator": "0001", "flags": 0 })
}

/// `GET /users/{me}/profile?guild_id=GUILD` answered: a member, and a member profile whose
/// bio is `bio`.
fn community_answer(app: &App, bio: Option<&str>) -> CoreEvent {
    let me = me_id(app);
    let profile: UserProfileResponse = serde_json::from_value(json!({
        "user": user_json(me),
        "user_profile": { "bio": null, "pronouns": null, "banner": null,
                          "banner_color": null, "accent_color": null },
        "profile_badges": [],
        "operator_pass_since": null,
        "timezone_offset": null,
        "guild_member": { "user": user_json(me), "roles": [],
                          "joined_at": "2026-10-02T18:04:11.000Z", "nick": "Nick" },
        "guild_member_profile": { "bio": bio, "pronouns": null, "banner": null,
                                  "accent_color": null },
    }))
    .expect("profile answer");
    CoreEvent::Api(ApiResult::Profile {
        user_id: me,
        guild_id: Some(GUILD),
        profile: Box::new(profile),
    })
}

/// The answer to a community save: the own member of `GUILD`.
fn community_saved(app: &App) -> CoreEvent {
    let member: GuildMember = serde_json::from_value(json!({
        "user": user_json(me_id(app)),
        "roles": [],
        "joined_at": "2026-10-02T18:04:11.000Z",
        "nick": "Nick",
    }))
    .expect("member");
    CoreEvent::Api(ApiResult::OwnMemberProfileSaved {
        guild_id: GUILD,
        member: Box::new(member),
    })
}

/// Whether `effects` hold an `UpdateOwnMemberProfile`.
fn member_saved(effects: &[Effect]) -> bool {
    effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Api {
                req: ApiRequest::UpdateOwnMemberProfile { .. },
                ..
            }
        )
    })
}

fn select(app: &mut App, scope: ProfileScope) {
    app.apply(profile(ProfileAction::SelectScope(scope)));
}

/// "Profile type" → `GUILD`, and its profile answered with the community bio `bio`.
fn into_community(app: &mut App, bio: Option<&str>) {
    select(app, ProfileScope::Community(GUILD));
    let answered = community_answer(app, bio);
    app.apply(answered);
    assert!(
        app.profile_edit
            .community
            .as_ref()
            .is_some_and(|community| community.form.is_some()),
        "the community form is filled"
    );
}

fn community_bio(app: &App) -> &str {
    &app.profile_edit
        .community
        .as_ref()
        .and_then(|community| community.form.as_ref())
        .expect("the community form")
        .draft
        .bio
}

#[test]
fn owner_follows_the_scope() {
    let mut app = on_profile("Hi :sm");
    assert_eq!(app.profile_edit.bio.owner, BioOwner::Global);
    // The popup is open on the global bio (a cursor move writes nothing).
    app.apply(bio(BioAction::Edited {
        text: "Hi :sm".to_owned(),
        cursor: "Hi :sm".len(),
    }));
    assert!(app.profile_edit.bio.autocomplete.trigger.is_some());
    assert!(!dirty(&app));
    let revision = app.profile_edit.bio.revision;
    select(&mut app, ProfileScope::Community(GUILD));
    // Loading: the editor is the community's, empty, the popup closed.
    let editor = &app.profile_edit.bio;
    assert_eq!(editor.owner, BioOwner::Community(GUILD));
    assert_eq!(editor.field.text, "");
    assert_eq!(editor.wire(), "");
    assert!(editor.autocomplete.trigger.is_none());
    assert!(editor.revision > revision);
    // The answer fills it by name, the cursor at the end.
    let answered = community_answer(&app, Some("Yo <:blobparty:5>"));
    app.apply(answered);
    let editor = &app.profile_edit.bio;
    assert_eq!(editor.field.text, "Yo :blobparty:");
    assert_eq!(editor.field.cursor, "Yo :blobparty:".len());
    assert_eq!(editor.wire(), "Yo <:blobparty:5>");
    assert_eq!(community_bio(&app), "Yo <:blobparty:5>");
    // Back to the global profile: the global bio again.
    select(&mut app, ProfileScope::Global);
    assert_eq!(app.profile_edit.bio.owner, BioOwner::Global);
    assert_eq!(shown(&app), "Hi :sm");
    assert_eq!(app.profile_edit.bio.wire(), "Hi :sm");
    // A community draft from elsewhere (the plain box's `CommunityField::Bio`) refills too.
    into_community(&mut app, None);
    assert_eq!(shown(&app), "");
    app.apply(profile(ProfileAction::Community(
        flaxative_core::profile_edit::community::CommunityField::Bio(
            "<:blobwave:3> there".to_owned(),
        ),
    )));
    assert_eq!(shown(&app), ":blobwave: there");
    assert_eq!(app.profile_edit.bio.wire(), community_bio(&app));
}

#[test]
fn a_community_edit_writes_the_community_draft_only() {
    let mut app = on_profile("Hi <:blobwave:3>");
    into_community(&mut app, Some("Community bio"));
    app.profile_edit
        .community
        .as_mut()
        .expect("community")
        .errors
        .bio = Some("Nope".to_owned());
    app.profile_edit.errors.bio = Some("Global nope".to_owned());
    typed(&mut app, "Community bio :blobwave:!");
    assert_eq!(community_bio(&app), "Community bio <:blobwave:3>!");
    assert_eq!(app.profile_edit.bio.wire(), "Community bio <:blobwave:3>!");
    // The community's refusal goes; the global form and its refusal stay.
    let community = app.profile_edit.community.as_ref().expect("community");
    assert!(community.errors.bio.is_none());
    assert_eq!(app.profile_edit.errors.bio.as_deref(), Some("Global nope"));
    assert_eq!(draft_bio(&app), "Hi <:blobwave:3>");
    assert!(!dirty(&app));
    // A pick goes to the community draft too.
    app.apply(bio(BioAction::Emoji(party())));
    assert_eq!(
        community_bio(&app),
        "Community bio <:blobwave:3>!<a:blobparty:5>"
    );
    assert_eq!(draft_bio(&app), "Hi <:blobwave:3>");
    // Saving sends the community's request only.
    let effects = save(&mut app);
    assert!(member_saved(&effects));
    assert!(support::sent(&effects).is_empty());

    // The reverse: in the global scope an edit writes the global draft only.
    let mut app = on_profile("Hi");
    typed(&mut app, "Hi there");
    assert_eq!(draft_bio(&app), "Hi there");
    assert!(app.profile_edit.community.is_none());
}

#[test]
fn community_limit_is_320() {
    // The account may write 500, a community bio 320.
    let mut app = app_with("", true, 500);
    open_tab(&mut app);
    into_community(&mut app, None);
    let max = flaxative_core::selectors::profile_edit::bio_editor(&app).max;
    assert_eq!(max, 320);
    typed(&mut app, &"a".repeat(400));
    assert_eq!(utf16_len(community_bio(&app)), 320);
    assert_eq!(shown(&app), "a".repeat(320));
    // A pick that does not fit raises the alert and inserts nothing.
    app.apply(bio(BioAction::Emoji(wave())));
    assert!(app.profile_edit.bio.too_long);
    assert_eq!(utf16_len(community_bio(&app)), 320);
    // Below 320 the account's own limit holds.
    let mut app = app_with("", true, 100);
    open_tab(&mut app);
    into_community(&mut app, None);
    typed(&mut app, &"a".repeat(150));
    assert_eq!(utf16_len(community_bio(&app)), 100);
}

#[test]
fn no_edit_while_the_community_loads() {
    let mut app = on_profile("Hi");
    select(&mut app, ProfileScope::Community(GUILD));
    let before = app.profile_edit.clone();
    typed(&mut app, "Hello");
    app.apply(bio(BioAction::Emoji(wave())));
    app.apply(bio(BioAction::Autocomplete(AutocompleteAction::Down)));
    assert_eq!(app.profile_edit, before);
    assert_eq!(shown(&app), "");
    assert_eq!(draft_bio(&app), "Hi");
}

#[test]
fn no_edit_without_per_guild_profiles() {
    let mut app = app_with_limits("Hi", true, 320, false);
    open_tab(&mut app);
    into_community(&mut app, Some("Community bio"));
    assert_eq!(shown(&app), "Community bio");
    let before = app.profile_edit.clone();
    typed(&mut app, "Community bio!");
    app.apply(bio(BioAction::Emoji(wave())));
    assert_eq!(app.profile_edit, before);
    assert_eq!(community_bio(&app), "Community bio");
}

#[test]
fn usability_is_outside_any_channel_in_a_community_too() {
    // Spec Q2: the community's own emoji is not usable in its own bio without global
    // expressions: typed, its shortcode stays literal.
    for (global, expected) in [
        (true, "<:blobwave:3> <:blobwave:3>"),
        (false, ":blobwave: :blobwave:"),
    ] {
        let mut app = app_with("", global, 320);
        open_tab(&mut app);
        into_community(&mut app, None);
        typed(&mut app, ":blobwave: :blobwave:");
        assert_eq!(
            community_bio(&app),
            expected,
            "global expressions: {global}"
        );
        // The popup offers what the global bio's does.
        typed(&mut app, ":blobwave: :blobwave: :blob");
        let sections = emoji_results(&app, Place::Anywhere, "blob");
        let model = flaxative_core::selectors::profile_edit::bio_editor(&app);
        assert_eq!(model.autocomplete.map(|popup| popup.sections), {
            (count(&sections) > 0).then_some(sections)
        });
    }
}

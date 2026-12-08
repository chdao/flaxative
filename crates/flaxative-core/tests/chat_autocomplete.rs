//! The composer's autocomplete (Text chat plan, Task 11; spec §3.2, §6.2 "Autocomplete"):
//! trigger detection with the original's regexes and priority
//! (`feat/messaging/utils/SlashCommandUtils.ts:5-14`), and the result lists.

use flaxative_core::chat::autocomplete::{
    AutocompleteItem, MAX_RESULTS, SectionKind, Trigger, query, results,
};
use flaxative_core::chat::{AutocompleteAction, EmojiRef, MentionKind};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::models::{GuildEmoji, Role};
use fluxer_proto::{
    GatewayEvent, LoginResponse, Message, Permissions, ReadyPayload, Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::json;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const MODS: Snowflake = Snowflake(1_554_245_932_155_928_576);
const PARTY: Snowflake = Snowflake(1_554_300_000_000_000_001);

fn trig(text: &str) -> Option<Trigger> {
    query(text, text.len())
}

#[test]
fn autocomplete_triggers_and_priority() {
    use Trigger::*;
    let s = |q: &str| q.to_owned();
    assert_eq!(trig("hi @ad"), Some(Mention(s("ad"))));
    assert_eq!(trig("@"), Some(Mention(s(""))));
    assert_eq!(trig("mail@ad"), None, "@ must start a word");
    assert_eq!(trig("go #gen"), Some(Channel(s("gen"))));
    assert_eq!(trig("so :sm"), Some(Emoji(s("sm"))));
    assert_eq!(trig("so :s"), None, "emoji needs two characters");
    assert_eq!(trig("so :SM"), Some(Emoji(s("SM"))), "case-insensitive");
    assert_eq!(trig("a:sm"), None, ": must start a word");
    assert_eq!(trig("+:thu"), Some(React(s("thu"))));
    assert_eq!(trig("  +:thumbsup:"), Some(React(s("thumbsup"))));
    assert_eq!(trig("+:"), Some(React(s(""))));
    assert_eq!(trig("/gif cats"), Some(Gif(s("cats"))));
    assert_eq!(trig("/klipy dogs"), Some(Gif(s("dogs"))));
    assert_eq!(trig("/sticker wave"), Some(Sticker(s("wave"))));
    assert_eq!(trig("/saved meme"), Some(Saved(s("meme"))));
    assert_eq!(trig("/saved"), Some(Saved(s(""))), "saved before command");
    assert_eq!(trig("/sh"), Some(Command(s("sh"))));
    assert_eq!(trig("/"), Some(Command(s(""))));
    assert_eq!(trig("say /sh"), None, "commands only at the start");
    assert_eq!(trig("hello"), None);
    assert_eq!(trig("hi @ad "), None, "a space ends the trigger");
    // Mention beats channel and emoji: only the last word counts, and it starts with @.
    assert_eq!(trig("#x :ab @q"), Some(Mention(s("q"))));
    // `/gif @x` is a mention (the original's mention regex comes first).
    assert_eq!(trig("/gif @x"), Some(Mention(s("x"))));
    // Only the text before the cursor counts.
    assert_eq!(query("hi @ad there", 6), Some(Mention(s("ad"))));
    assert_eq!(query("hi @ad there", 12), None);
    // A cursor off a character boundary or past the end never panics.
    assert_eq!(query("é@", 1), None);
    assert_eq!(query("@a", 99), Some(Mention(s("a"))));
}

fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(TEXT)));
    app
}

/// Takes the owner's crown away from the logged-in user, so permissions come from roles.
fn not_owner(app: &mut App) {
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.guild.owner_id = RELAY;
}

fn message(id: u64, author: Snowflake, username: &str) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": TEXT.to_string(),
        "author": {"id": author.to_string(), "username": username, "discriminator": "0000"},
        "type": 0,
        "content": "hi",
        "timestamp": "2026-11-11T14:02:07.120Z",
        "edited_timestamp": null,
        "pinned": false,
        "mention_everyone": false,
        "tts": false,
        "mentions": [],
        "mention_roles": [],
        "embeds": [],
        "attachments": [],
        "flags": 0
    }))
    .expect("message")
}

fn load(app: &mut App, messages: Vec<Message>) {
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: messages,
    }));
}

fn kinds(sections: &[flaxative_core::chat::autocomplete::AutocompleteSection]) -> Vec<SectionKind> {
    sections.iter().map(|section| section.kind).collect()
}

fn member_ids(
    sections: &[flaxative_core::chat::autocomplete::AutocompleteSection],
) -> Vec<Snowflake> {
    sections
        .iter()
        .filter(|section| section.kind == SectionKind::Members)
        .flat_map(|section| &section.items)
        .filter_map(|item| match item {
            AutocompleteItem::Member { user_id, .. } => Some(*user_id),
            _ => None,
        })
        .collect()
}

fn role(id: u64, name: &str, position: i32, mentionable: bool) -> Role {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "name": name,
        "color": 0,
        "position": position,
        "permissions": "0",
        "hoist": false,
        "mentionable": mentionable
    }))
    .expect("role")
}

#[test]
fn mention_results_recent_authors_first_roles_by_position_limit_10() {
    let mut app = app();
    // The newest message is relay's, then ada's: recent authors come first, newest first.
    load(
        &mut app,
        vec![
            message(1_554_250_000_000_000_011, RELAY, "relay"),
            message(1_554_250_000_000_000_010, ADA, "ada"),
        ],
    );
    let sections = results(&app, TEXT, &Trigger::Mention(String::new()));
    let ids = member_ids(&sections);
    assert_eq!(&ids[..2], &[RELAY, ADA], "{ids:?}");
    assert!(ids.contains(&ME));

    // Matching on the nickname, the display name or the username, prefix or within.
    let sections = results(&app, TEXT, &Trigger::Mention("ad".to_owned()));
    assert_eq!(member_ids(&sections), vec![ADA]);

    // With a query, how well the name matches ranks, not who spoke last (spec §3.2, #347):
    // "a" starts ada's name and is only inside relay's, the newest author.
    let ids = member_ids(&results(&app, TEXT, &Trigger::Mention("a".to_owned())));
    let at = |id| ids.iter().position(|found| *found == id);
    assert!(at(ADA).is_some() && at(RELAY).is_some(), "{ids:?}");
    assert!(at(ADA) < at(RELAY), "{ids:?}");

    // Roles: mentionable ones (or all with MENTION_EVERYONE), highest position first, at
    // most ten per kind.
    not_owner(&mut app);
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    for n in 0..15_u64 {
        let r = role(
            1_554_260_000_000_000_000 + n,
            &format!("team{n}"),
            i32::try_from(n).expect("small") + 2,
            true,
        );
        guild.roles.insert(r.id, r);
    }
    let hidden = role(1_554_270_000_000_000_000, "teamsecret", 40, false);
    guild.roles.insert(hidden.id, hidden);
    let sections = results(&app, TEXT, &Trigger::Mention("team".to_owned()));
    let roles: Vec<String> = sections
        .iter()
        .filter(|section| section.kind == SectionKind::Roles)
        .flat_map(|section| &section.items)
        .filter_map(|item| match item {
            AutocompleteItem::Role { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(roles.len(), MAX_RESULTS);
    assert_eq!(roles[0], "team14");
    assert_eq!(roles[9], "team5");
    assert!(!roles.contains(&"teamsecret".to_owned()));
    // The guild's own @everyone role is never offered as a role.
    let sections = results(&app, TEXT, &Trigger::Mention("every".to_owned()));
    assert!(
        sections
            .iter()
            .all(|section| section.kind != SectionKind::Roles)
    );
    let _ = MODS;
}

#[test]
fn everyone_requires_permission() {
    let mut app = app();
    not_owner(&mut app);
    let specials = |app: &App| -> Vec<AutocompleteItem> {
        results(app, TEXT, &Trigger::Mention(String::new()))
            .into_iter()
            .filter(|section| section.kind == SectionKind::Special)
            .flat_map(|section| section.items)
            .collect()
    };
    assert!(specials(&app).is_empty(), "no MENTION_EVERYONE");

    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    let everyone = guild.roles.get_mut(&GUILD).expect("@everyone role");
    everyone.permissions |= Permissions::MENTION_EVERYONE;
    assert_eq!(
        specials(&app),
        vec![AutocompleteItem::Everyone, AutocompleteItem::Here]
    );
    let filtered = results(&app, TEXT, &Trigger::Mention("he".to_owned()));
    assert!(
        filtered
            .iter()
            .flat_map(|section| &section.items)
            .any(|item| *item == AutocompleteItem::Here)
    );
}

#[test]
fn channel_results_viewable_only() {
    let mut app = app();
    not_owner(&mut app);
    // `staff` denies VIEW_CHANNEL to @everyone and allows it to Moderators.
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild
        .members
        .get_mut(&ME)
        .expect("own member")
        .roles
        .clear();
    let ids = |app: &App, q: &str| -> Vec<Snowflake> {
        results(app, TEXT, &Trigger::Channel(q.to_owned()))
            .into_iter()
            .flat_map(|section| section.items)
            .filter_map(|item| match item {
                AutocompleteItem::Channel { id, .. } => Some(id),
                _ => None,
            })
            .collect()
    };
    let all = ids(&app, "");
    assert!(all.contains(&TEXT));
    assert!(all.contains(&NEWS));
    assert!(!all.contains(&STAFF), "{all:?}");
    // Only text-like channels, by position.
    assert_eq!(all, vec![TEXT, NEWS]);
    assert_eq!(ids(&app, "gen"), vec![TEXT]);
}

#[test]
fn emoji_results_frecency_first() {
    let mut app = app();
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.guild.emojis = vec![GuildEmoji {
        id: PARTY,
        name: "smile_party".to_owned(),
        animated: false,
    }];
    let names = |app: &App| -> Vec<String> {
        results(app, TEXT, &Trigger::Emoji("smile".to_owned()))
            .into_iter()
            .flat_map(|section| section.items)
            .filter_map(|item| match item {
                AutocompleteItem::Emoji { name, .. } => Some(name),
                _ => None,
            })
            .collect()
    };
    let before = names(&app);
    assert!(before.len() <= MAX_RESULTS);
    assert!(before.contains(&"smile_party".to_owned()), "{before:?}");
    assert_ne!(before[0], "smile_party");

    // The custom emoji was used: it comes first.
    app.chat
        .expressions
        .frecency
        .record(&format!("custom:{GUILD}:{PARTY}"), 1_000);
    let after = names(&app);
    assert_eq!(after[0], "smile_party", "{after:?}");

    // The skin tone applies to Unicode results.
    let items: Vec<AutocompleteItem> = results(&app, TEXT, &Trigger::Emoji("thumbsup".to_owned()))
        .into_iter()
        .flat_map(|section| section.items)
        .collect();
    assert!(items.iter().any(|item| matches!(item, AutocompleteItem::Emoji { emoji: EmojiRef::Unicode(s), .. } if s == "👍")));
}

#[test]
fn select_inserts_and_records_span() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::ComposerEdited {
        channel_id: TEXT,
        text: "hi @ad".to_owned(),
        cursor: 6,
    }));
    let state = app.chat.composer.autocomplete.clone().expect("popup open");
    assert_eq!(state.channel_id, Some(TEXT));
    app.apply(CoreEvent::User(UserAction::ComposerAutocomplete(
        AutocompleteAction::Select(0),
    )));
    let draft = &app.chat.composer.by_channel[&TEXT];
    assert_eq!(draft.text, "hi @ada ");
    assert_eq!(draft.cursor, draft.text.len());
    assert_eq!(draft.mentions.len(), 1);
    let span = &draft.mentions[0];
    assert_eq!(&draft.text[span.start..span.end], "@ada");
    assert_eq!(span.kind, MentionKind::User(ADA));
    assert!(
        app.chat.composer.autocomplete.is_none(),
        "closed after a pick"
    );

    // Typing before the pill moves it; editing inside it drops it.
    app.apply(CoreEvent::User(UserAction::ComposerEdited {
        channel_id: TEXT,
        text: "oh hi @ada ".to_owned(),
        cursor: 3,
    }));
    let draft = &app.chat.composer.by_channel[&TEXT];
    assert_eq!(
        &draft.text[draft.mentions[0].start..draft.mentions[0].end],
        "@ada"
    );
    app.apply(CoreEvent::User(UserAction::ComposerEdited {
        channel_id: TEXT,
        text: "oh hi @da ".to_owned(),
        cursor: 7,
    }));
    assert!(app.chat.composer.by_channel[&TEXT].mentions.is_empty());
}

#[test]
fn up_down_wrap_and_dismiss_until_the_trigger_changes() {
    let mut app = app();
    let edit = |app: &mut App, text: &str| {
        app.apply(CoreEvent::User(UserAction::ComposerEdited {
            channel_id: TEXT,
            text: text.to_owned(),
            cursor: text.len(),
        }));
    };
    edit(&mut app, "@");
    let count: usize = results(&app, TEXT, &Trigger::Mention(String::new()))
        .iter()
        .map(|section| section.items.len())
        .sum();
    assert!(count >= 2);
    let selected = |app: &App| app.chat.composer.autocomplete.as_ref().map(|s| s.selected);
    assert_eq!(selected(&app), Some(0));
    app.apply(CoreEvent::User(UserAction::ComposerAutocomplete(
        AutocompleteAction::Up,
    )));
    assert_eq!(selected(&app), Some(count - 1));
    app.apply(CoreEvent::User(UserAction::ComposerAutocomplete(
        AutocompleteAction::Down,
    )));
    assert_eq!(selected(&app), Some(0));
    app.apply(CoreEvent::User(UserAction::ComposerAutocomplete(
        AutocompleteAction::Dismiss,
    )));
    assert!(
        app.chat
            .composer
            .autocomplete
            .as_ref()
            .is_some_and(|s| s.dismissed)
    );
    // The same trigger stays dismissed; a new one opens again.
    edit(&mut app, "@");
    assert!(
        app.chat
            .composer
            .autocomplete
            .as_ref()
            .is_some_and(|s| s.dismissed)
    );
    edit(&mut app, "@a");
    assert!(
        app.chat
            .composer
            .autocomplete
            .as_ref()
            .is_some_and(|s| !s.dismissed)
    );
}

#[test]
fn command_select_inserts_the_command() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::ComposerEdited {
        channel_id: TEXT,
        text: "/shr".to_owned(),
        cursor: 4,
    }));
    app.apply(CoreEvent::User(UserAction::ComposerAutocomplete(
        AutocompleteAction::Select(0),
    )));
    assert_eq!(app.chat.composer.by_channel[&TEXT].text, "¯\\_(ツ)_/¯ ");
    let sections = results(&app, TEXT, &Trigger::Command(String::new()));
    assert_eq!(kinds(&sections), vec![SectionKind::Commands]);
}

// --- `/tts` (read aloud plan Task 14) ----------------------------------------------------

fn command_names(app: &App, channel: Snowflake) -> Vec<&'static str> {
    results(app, channel, &Trigger::Command("tt".to_owned()))
        .into_iter()
        .flat_map(|section| section.items)
        .filter_map(|item| match item {
            flaxative_core::chat::autocomplete::AutocompleteItem::Command { name, .. } => {
                Some(name)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn tts_listed_with_permission_hidden_without() {
    let mut app = app();
    // The owner of the guild has every permission.
    assert_eq!(command_names(&app, TEXT), vec!["/tts"]);
    // Not the owner, and no role grants SEND_TTS_MESSAGES (nor administrator): hidden.
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    record.guild.owner_id = Snowflake(1);
    for role in record.roles.values_mut() {
        role.permissions
            .remove(fluxer_proto::Permissions::SEND_TTS_MESSAGES);
        role.permissions
            .remove(fluxer_proto::Permissions::ADMINISTRATOR);
    }
    assert!(command_names(&app, TEXT).is_empty());
}

// --- Emoji completion outside any channel (Bio editor 2; bio editor spec §3.4, §5.6) -------

use flaxative_core::chat::autocomplete::{
    AutocompleteSection, AutocompleteState, Place, emoji_results, emoji_trigger,
};

/// A second guild the user is in, beside the `READY` fixture's.
const OTHER: Snowflake = Snowflake(1_554_245_914_976_059_393);
const OTHER_TEXT: Snowflake = Snowflake(1_554_245_999_000_000_001);
const HOME_WAVE: Snowflake = Snowflake(1_554_300_000_000_000_011);
const OTHER_WAVE: Snowflake = Snowflake(1_554_300_000_000_000_111);

/// Logged in (with or without the `feature_global_expressions` limit), `READY` with an emoji
/// `smilewave` in the fixture's guild and `smilewave_other` in a second guild.
fn app_two_guilds(global_expressions: bool) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let mut well_known: serde_json::Value =
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    if global_expressions {
        well_known["limits"]["rules"][0]["overrides"]["feature_global_expressions"] = json!(1);
    }
    let well_known: WellKnown = serde_json::from_value(well_known).expect("well_known");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let mut ready = frame["d"].clone();
    ready["guilds"][0]["emojis"] =
        json!([{"id": HOME_WAVE.0.to_string(), "name": "smilewave", "animated": false}]);
    ready["guilds"][1] = json!({
        "id": OTHER.0.to_string(),
        "properties": {
            "id": OTHER.0.to_string(), "name": "Other", "icon": null, "banner": null,
            "owner_id": "1554240000000000099", "system_channel_id": null, "features": []
        },
        "channels": [{
            "id": OTHER_TEXT.0.to_string(), "type": 0, "guild_id": OTHER.0.to_string(),
            "name": "general", "position": 0, "parent_id": null, "permission_overwrites": []
        }],
        "emojis": [{"id": OTHER_WAVE.0.to_string(), "name": "smilewave_other", "animated": true}],
        "stickers": [],
        "members": [],
        "member_count": 2,
        "roles": [{
            "id": OTHER.0.to_string(), "name": "@everyone", "color": 0, "position": 0,
            "permissions": "1117184", "hoist": false, "mentionable": false
        }],
        "joined_at": "2025-01-01T00:00:00Z",
        "unavailable": false
    });
    let ready: ReadyPayload = serde_json::from_value(ready).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn emoji_items(sections: &[AutocompleteSection]) -> Vec<(EmojiRef, String)> {
    assert!(
        sections
            .iter()
            .all(|section| section.kind == SectionKind::Emoji),
        "only the emoji section"
    );
    sections
        .iter()
        .flat_map(|section| &section.items)
        .map(|item| match item {
            AutocompleteItem::Emoji { emoji, name } => (emoji.clone(), name.clone()),
            other => panic!("not an emoji: {other:?}"),
        })
        .collect()
}

fn custom_names(sections: &[AutocompleteSection]) -> Vec<String> {
    emoji_items(sections)
        .into_iter()
        .filter(|(emoji, _)| matches!(emoji, EmojiRef::Custom { .. }))
        .map(|(_, name)| name)
        .collect()
}

fn has_unicode(sections: &[AutocompleteSection]) -> bool {
    emoji_items(sections)
        .iter()
        .any(|(emoji, _)| matches!(emoji, EmojiRef::Unicode(_)))
}

#[test]
fn emoji_trigger_only() {
    let at_end = |text: &str| emoji_trigger(text, text.len());
    assert_eq!(at_end(":sm"), Some(("sm".to_owned(), 0..3)));
    assert_eq!(at_end("hi :sm"), Some(("sm".to_owned(), 3..6)));
    assert_eq!(at_end("é :Sm_1"), Some(("Sm_1".to_owned(), 3..8)));
    assert_eq!(emoji_trigger("x :sm y", 5), Some(("sm".to_owned(), 2..5)));
    for text in [
        ":s", "@a", "#a", "/a", "/gif x", "/saved", "+:sm", "a:sm", "hi :sm ",
    ] {
        assert_eq!(at_end(text), None, "{text:?}");
    }
    // A cursor off a character boundary or past the end never panics.
    assert_eq!(emoji_trigger("é:sm", 1), None);
    assert_eq!(emoji_trigger(":sm", 99), Some(("sm".to_owned(), 0..3)));
}

#[test]
fn anywhere_without_global_expressions_is_unicode_only() {
    let app = app_two_guilds(false);
    let sections = emoji_results(&app, Place::Anywhere, "smile");
    assert!(has_unicode(&sections), "{sections:?}");
    assert_eq!(custom_names(&sections), Vec::<String>::new());
    // In the guild's own channel its emoji is still offered: the channel's rules are kept.
    let in_channel = emoji_results(&app, Place::Channel(TEXT), "smilewave");
    assert_eq!(custom_names(&in_channel), vec!["smilewave".to_owned()]);
}

#[test]
fn anywhere_with_global_expressions_has_every_guilds_emoji() {
    let mut app = app_two_guilds(true);
    let mut names = custom_names(&emoji_results(&app, Place::Anywhere, "smilewave"));
    names.sort();
    assert_eq!(
        names,
        vec!["smilewave".to_owned(), "smilewave_other".to_owned()]
    );

    // The animated emoji of the other guild keeps its flag and id.
    let items = emoji_items(&emoji_results(&app, Place::Anywhere, "smilewave_other"));
    assert!(items.iter().any(|(emoji, _)| *emoji
        == EmojiRef::Custom {
            id: OTHER_WAVE,
            name: "smilewave_other".to_owned(),
            animated: true,
        }));

    // Frecency first: the other guild's emoji was used, so it leads.
    app.chat
        .expressions
        .frecency
        .record(&format!("custom:{OTHER}:{OTHER_WAVE}"), 1_000);
    let names = custom_names(&emoji_results(&app, Place::Anywhere, "smilewave"));
    assert_eq!(names[0], "smilewave_other", "{names:?}");
    let all = emoji_items(&emoji_results(&app, Place::Anywhere, "smile"));
    assert_eq!(all[0].1, "smilewave_other", "{all:?}");
}

#[test]
fn each_preference_switch_removes_its_kind() {
    let mut app = app_two_guilds(true);
    let both = emoji_results(&app, Place::Anywhere, "smile");
    assert!(has_unicode(&both));
    assert!(!custom_names(&both).is_empty());

    app.chat.settings.autocomplete_custom_emojis = false;
    let unicode = emoji_results(&app, Place::Anywhere, "smile");
    assert!(has_unicode(&unicode));
    assert!(custom_names(&unicode).is_empty(), "{unicode:?}");

    app.chat.settings.autocomplete_custom_emojis = true;
    app.chat.settings.autocomplete_default_emojis = false;
    let custom = emoji_results(&app, Place::Anywhere, "smile");
    assert!(!has_unicode(&custom), "{custom:?}");
    assert!(!custom_names(&custom).is_empty());

    app.chat.settings.autocomplete_custom_emojis = false;
    assert_eq!(emoji_results(&app, Place::Anywhere, "smile"), Vec::new());
}

#[test]
fn at_most_ten() {
    let app = app_two_guilds(true);
    for query in ["sm", "smile", "heart", "a"] {
        let items = emoji_items(&emoji_results(&app, Place::Anywhere, query));
        assert!(items.len() <= MAX_RESULTS, "{query}: {}", items.len());
    }
    assert_eq!(
        emoji_items(&emoji_results(&app, Place::Anywhere, "heart")).len(),
        MAX_RESULTS
    );
    // Nothing matches: no section at all.
    assert_eq!(
        emoji_results(&app, Place::Anywhere, "zzqqxxnothing"),
        Vec::new()
    );
    // Logged out: nothing.
    let logged_out = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert_eq!(
        emoji_results(&logged_out, Place::Anywhere, "smile"),
        Vec::new()
    );
}

#[test]
fn follow_resets_selection_and_dismissal() {
    let sm = Some(Trigger::Emoji("sm".to_owned()));
    let smi = Some(Trigger::Emoji("smi".to_owned()));
    let mut state = AutocompleteState::default();
    state.follow(sm.clone());
    assert_eq!(state.trigger, sm);
    assert_eq!(state.selected, 0);
    assert!(!state.dismissed);

    // The same trigger keeps the selection and the dismissal.
    state.selected = 3;
    state.dismissed = true;
    state.follow(sm.clone());
    assert_eq!((state.selected, state.dismissed), (3, true));

    // A new trigger selects the first result and opens again.
    state.follow(smi.clone());
    assert_eq!(state.trigger, smi);
    assert_eq!((state.selected, state.dismissed), (0, false));

    // No trigger: nothing to complete, nothing selected or dismissed.
    state.selected = 2;
    state.dismissed = true;
    state.follow(None);
    assert_eq!(state.trigger, None);
    assert_eq!((state.selected, state.dismissed), (0, false));
    assert_eq!(state.channel_id, None, "follow never sets a channel");
}

#[test]
fn channel_results_are_unchanged() {
    let app = app_two_guilds(true);
    // The composer's path and `emoji_results` with the channel agree.
    for query in ["smile", "smilewave", "heart"] {
        let composer = results(&app, TEXT, &Trigger::Emoji(query.to_owned()));
        assert_eq!(
            composer,
            emoji_results(&app, Place::Channel(TEXT), query),
            "{query}"
        );
    }
    // In a channel only that channel's guild's emoji are offered (premium not modelled).
    let names = custom_names(&emoji_results(&app, Place::Channel(TEXT), "smilewave"));
    assert_eq!(names, vec!["smilewave".to_owned()]);
    let names = custom_names(&emoji_results(
        &app,
        Place::Channel(OTHER_TEXT),
        "smilewave",
    ));
    assert_eq!(names, vec!["smilewave_other".to_owned()]);
}

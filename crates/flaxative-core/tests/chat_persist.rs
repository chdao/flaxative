//! The stored forms of the `[chat]` and `[navigation]` tables (Daily use plan, Task 7; spec
//! §3.1, §7): the chat settings value by value, the recent searches per scope, the search's
//! local UTC offset and the navigation the original keeps in `SelectedChannel`.

use flaxative_core::AccountLocal;
use flaxative_core::chat::search::{
    RECENT_SEARCHES_KEPT, RECENT_SEARCHES_SHOWN, RecentSearch, RecentSearchScope, SuggestionKind,
    parse, search_suggestions,
};
use flaxative_core::chat::{ChatSettings, SearchAction};
use flaxative_core::persist::{ChannelVisit, MAX_RECENTLY_VISITED_CHANNELS, NavigationStored};
use flaxative_core::voice::StoredValue;
use flaxative_core::{
    ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, PersistResult,
    UserAction,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use time::macros::{datetime, offset};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The guild of the `READY` fixture and two of its text channels.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// The DM with ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn local_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

/// Loaded from `settings`, logged in, `READY` received, `#general` selected.
fn app_loaded(settings: LocalSettings) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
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
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    // `#general` is opened in its guild: the last channel per guild is written when it
    // changes (Daily use 20), and this one is what is stored already.
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app
}

fn submit(app: &mut App, text: &str) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Search(SearchAction::Edit(
        text.to_owned(),
    ))));
    app.apply(CoreEvent::User(UserAction::Search(SearchAction::Submit)))
}

fn saved_settings(effects: &[Effect]) -> Vec<AccountLocal> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveAccountLocal(settings)) => {
                Some(settings.as_ref().clone())
            }
            _ => None,
        })
        .collect()
}

/// Every local chat setting away from its default.
fn every_field_changed() -> ChatSettings {
    let defaults = ChatSettings::default();
    ChatSettings {
        convert_emoticons: !defaults.convert_emoticons,
        scroll_to_bottom_on_send: !defaults.scroll_to_bottom_on_send,
        auto_send_gifs: !defaults.auto_send_gifs,
        save_gif_favorites_as_saved_media: !defaults.save_gif_favorites_as_saved_media,
        keep_attachments_on_empty_edit: !defaults.keep_attachments_on_empty_edit,
        message_double_click_actions: !defaults.message_double_click_actions,
        show_message_action_bar: !defaults.show_message_action_bar,
        show_message_action_bar_only_more: !defaults.show_message_action_bar_only_more,
        show_message_action_bar_quick_reactions: !defaults.show_message_action_bar_quick_reactions,
        show_message_action_bar_shift_expand: !defaults.show_message_action_bar_shift_expand,
        show_gif_button: !defaults.show_gif_button,
        show_memes_button: !defaults.show_memes_button,
        show_stickers_button: !defaults.show_stickers_button,
        show_emoji_button: !defaults.show_emoji_button,
        show_send_button: !defaults.show_send_button,
        show_gif_indicator: !defaults.show_gif_indicator,
        show_attachment_expiry_indicator: !defaults.show_attachment_expiry_indicator,
        show_media_delete_button: !defaults.show_media_delete_button,
        show_media_download_button: !defaults.show_media_download_button,
        show_media_favorite_button: !defaults.show_media_favorite_button,
        show_suppress_embeds_button: !defaults.show_suppress_embeds_button,
        autocomplete_default_emojis: !defaults.autocomplete_default_emojis,
        autocomplete_custom_emojis: !defaults.autocomplete_custom_emojis,
        autocomplete_stickers: !defaults.autocomplete_stickers,
        autocomplete_memes: !defaults.autocomplete_memes,
        skip_mark_all_read_confirmation: !defaults.skip_mark_all_read_confirmation,
        upload_attachments_before_sending: Some(false),
    }
}

#[test]
fn chat_settings_stored_round_trip_every_field() {
    let changed = every_field_changed();
    let stored = changed.stored();
    // One entry per setting, each under its own name.
    let mut names: Vec<&str> = stored.iter().map(|(name, _)| *name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), stored.len());
    assert_eq!(stored.len(), 27);
    assert_eq!(ChatSettings::from_stored(stored), changed);

    // The defaults round-trip too; "not chosen yet" is not written at all.
    let defaults = ChatSettings::default();
    let stored = defaults.stored();
    assert!(
        stored
            .iter()
            .all(|(name, _)| *name != "upload_attachments_before_sending")
    );
    assert_eq!(ChatSettings::from_stored(stored), defaults);
    let with_choice = ChatSettings {
        upload_attachments_before_sending: Some(true),
        ..ChatSettings::default()
    };
    assert_eq!(ChatSettings::from_stored(with_choice.stored()), with_choice);
}

#[test]
fn one_bad_value_keeps_the_rest() {
    let settings = ChatSettings::from_stored([
        ("show_send_button", StoredValue::Bool(true)),
        // The wrong type, an unknown name: each costs only itself.
        ("show_gif_button", StoredValue::Text("no".to_owned())),
        ("convert_emoticons", StoredValue::Int(1)),
        ("a_setting_from_the_future", StoredValue::Bool(true)),
        ("auto_send_gifs", StoredValue::Bool(false)),
    ]);
    assert_eq!(
        settings,
        ChatSettings {
            show_send_button: true,
            auto_send_gifs: false,
            ..ChatSettings::default()
        }
    );
}

#[test]
fn recent_searches_per_scope_10_kept_5_shown_dedup_front() {
    assert_eq!((RECENT_SEARCHES_KEPT, RECENT_SEARCHES_SHOWN), (10, 5));
    let mut app = app_loaded(local_settings());

    // A guild channel's searches are the guild's (`getChannelSearchContextId`).
    for n in 0..12 {
        submit(&mut app, &format!("query {n}"));
    }
    let guild = RecentSearchScope::Guild(GUILD);
    let queries = |app: &App, scope| -> Vec<String> {
        app.chat
            .search
            .recent
            .get(&scope)
            .map(|list: &Vec<RecentSearch>| list.iter().map(|entry| entry.query.clone()).collect())
            .unwrap_or_default()
    };
    let expected: Vec<String> = (2..12).rev().map(|n| format!("query {n}")).collect();
    assert_eq!(queries(&app, guild), expected);

    // A repeated query moves to the front, trimmed, without a duplicate.
    submit(&mut app, "  query 5 ");
    let list = queries(&app, guild);
    assert_eq!(list.len(), RECENT_SEARCHES_KEPT);
    assert_eq!(list[0], "query 5");
    assert_eq!(list.iter().filter(|query| *query == "query 5").count(), 1);

    // Another channel of the same guild shares the list; the suggestions show five.
    app.apply(CoreEvent::User(UserAction::SelectChannel(STAFF)));
    let sections = search_suggestions(&app, "", 0);
    let recent = sections
        .iter()
        .find(|section| section.kind == SuggestionKind::Recent)
        .expect("recent searches offered");
    assert_eq!(recent.items.len(), RECENT_SEARCHES_SHOWN);
    assert_eq!(recent.items[0].insert, "query 5");

    // A DM has its own list, keyed by the channel.
    app.apply(CoreEvent::User(UserAction::SelectGuild(None)));
    app.apply(CoreEvent::User(UserAction::SelectChannel(DM)));
    let sections = search_suggestions(&app, "", 0);
    assert!(
        sections
            .iter()
            .all(|section| section.kind != SuggestionKind::Recent)
    );
    let effects = submit(&mut app, "from:ada");
    assert_eq!(
        queries(&app, RecentSearchScope::Channel(DM)),
        vec!["from:ada".to_owned()]
    );
    assert_eq!(queries(&app, guild).len(), RECENT_SEARCHES_KEPT);

    // A submit is saved with the settings, both scopes in it.
    let saved = saved_settings(&effects);
    let last = saved.last().expect("the recent searches are saved");
    assert_eq!(last.recent_searches, app.chat.search.recent);
    assert!(last.recent_searches[&RecentSearchScope::Channel(DM)][0].ts > 0);

    // A restart brings them back, and a logout keeps them (they belong to the machine).
    let mut app = app_loaded(LocalSettings::join(
        app.machine.settings.clone().expect("loaded"),
        last.clone(),
    ));
    assert_eq!(app.chat.search.recent, last.recent_searches);
    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(app.chat.search.recent, last.recent_searches);
}

#[test]
fn loaded_recent_searches_are_trimmed_and_deduplicated() {
    let mut settings = local_settings();
    let entry = |query: &str, ts| RecentSearch {
        query: query.to_owned(),
        ts,
    };
    let mut list: Vec<RecentSearch> = (0..14).map(|n| entry(&format!("q{n}"), 100 - n)).collect();
    list.insert(3, entry("q0", 1));
    list.insert(4, entry("   ", 1));
    settings
        .chat
        .recent_searches
        .insert(RecentSearchScope::Guild(GUILD), list);
    let app = app_loaded(settings);
    let kept: Vec<&str> = app.chat.search.recent[&RecentSearchScope::Guild(GUILD)]
        .iter()
        .map(|entry| entry.query.as_str())
        .collect();
    assert_eq!(
        kept,
        vec!["q0", "q1", "q2", "q3", "q4", "q5", "q6", "q7", "q8", "q9"]
    );
}

#[test]
fn search_dates_use_local_offset() {
    let mut settings = local_settings();
    // Five hours west of UTC, as `flaxative-platform` computes it at load (#315).
    settings.utc_offset_minutes = -300;
    assert_eq!(settings.utc_offset(), offset!(-5));
    let mut app = app_loaded(settings);
    assert_eq!(app.chat.search.utc_offset, offset!(-5));

    submit(&mut app, "on:2024-05-01");
    let query = app.chat.search.query.clone().expect("a query");
    assert_eq!(query, parse("on:2024-05-01", offset!(-5)));
    assert_ne!(
        query.id_bounds(None),
        parse("on:2024-05-01", offset!(UTC)).id_bounds(None)
    );

    // The offset belongs to the machine: a logout keeps it.
    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(app.chat.search.utc_offset, offset!(-5));

    // An offset no time zone has is UTC.
    let mut settings = local_settings();
    settings.utc_offset_minutes = i16::MAX;
    assert_eq!(settings.utc_offset(), offset!(UTC));
}

#[test]
fn the_system_offset_is_the_stores_and_follows_the_runtime() {
    // Before the startup load (and in tests that load nothing) times are in UTC.
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert_eq!(app.utc_offset(), offset!(UTC));

    let mut settings = local_settings();
    settings.utc_offset_minutes = 120;
    let mut app = app_loaded(settings);
    assert_eq!(app.utc_offset(), offset!(+2));
    assert_eq!(app.chat.search.utc_offset, offset!(+2));
    let late: Timestamp = "2026-11-10T23:30:00Z".parse().expect("timestamp");
    assert_eq!(app.local(late), datetime!(2026-11-11 01:30 +2));

    // Daylight saving time ends while the client runs: the runtime reports the new offset
    // and everything follows it, the search included (#1001).
    app.apply(CoreEvent::SystemUtcOffset { minutes: 60 });
    assert_eq!(app.utc_offset(), offset!(+1));
    assert_eq!(app.chat.search.utc_offset, offset!(+1));
    assert_eq!(
        app.machine
            .settings
            .as_ref()
            .map(|settings| settings.utc_offset_minutes),
        Some(60)
    );
    assert_eq!(app.local(late), datetime!(2026-11-11 00:30 +1));

    // A logout keeps it: it belongs to the machine.
    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(app.utc_offset(), offset!(+1));

    // One no time zone has is UTC; so is an instant the offset would push out of range.
    app.apply(CoreEvent::SystemUtcOffset { minutes: i16::MAX });
    assert_eq!(app.utc_offset(), offset!(UTC));
    app.apply(CoreEvent::SystemUtcOffset { minutes: 600 });
    let last: Timestamp = "9999-12-31T23:00:00Z".parse().expect("timestamp");
    assert_eq!(app.local(last), datetime!(9999-12-31 23:00 UTC));
}

#[test]
fn navigation_round_trip_and_20_visits_kept() {
    assert_eq!(MAX_RECENTLY_VISITED_CHANNELS, 20);
    let visit = |n: u64, ts| ChannelVisit {
        channel_id: Snowflake(1000 + n),
        guild_id: n.is_multiple_of(2).then_some(GUILD),
        ts,
    };
    let mut stored = NavigationStored::default();
    stored.selected_channels.insert(Some(GUILD), GENERAL);
    stored.selected_channels.insert(None, DM);
    // Oldest first and one too many: normalised newest first, 20 kept.
    stored.recent_visits = (0..25).map(|n| visit(n, 10 + n)).collect();
    // The same channel twice: the newer visit stays.
    stored.recent_visits.push(visit(24, 5));
    let normalized = stored.clone().normalized();
    assert_eq!(
        normalized.recent_visits.len(),
        MAX_RECENTLY_VISITED_CHANNELS
    );
    assert_eq!(normalized.recent_visits[0], visit(24, 34));
    assert_eq!(normalized.recent_visits[19], visit(5, 15));
    assert_eq!(normalized.selected_channels, stored.selected_channels);
    assert_eq!(normalized.clone().normalized(), normalized);

    // Loaded with the rest of the settings and kept by the store as loaded.
    let mut settings = local_settings();
    *settings.navigation = stored;
    let mut app = app_loaded(settings);
    let loaded = app.local.as_ref().expect("loaded");
    assert_eq!(
        loaded.navigation.selected_channels,
        normalized.selected_channels
    );
    // Opening `#general` is a visit (Daily use 19): it comes first, the oldest one goes.
    assert_eq!(loaded.navigation.recent_visits[0].channel_id, GENERAL);
    assert_eq!(
        loaded.navigation.recent_visits[1..],
        normalized.recent_visits[..MAX_RECENTLY_VISITED_CHANNELS - 1]
    );

    // A change is written as its own operation, and the next settings write carries it.
    // (The visits: the last channels follow the store's selection, Daily use 20.)
    let mut changed = (*app.local.as_ref().expect("loaded").navigation).clone();
    changed.recent_visits.pop();
    let settings = app.local.as_mut().expect("loaded");
    let op = settings.set_navigation(changed.clone());
    assert!(matches!(op, Some(PersistOp::Navigation(ref nav)) if *nav == changed));
    assert_eq!(*settings.navigation, changed);
    assert!(settings.set_navigation(changed.clone()).is_none());
    let effects = app.apply(CoreEvent::User(UserAction::SetNotificationsEnabled(false)));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Persist(PersistOp::SaveMachineSettings(_))))
    );
    assert_eq!(*app.local_settings().expect("loaded").navigation, changed);
}

#[test]
fn old_settings_have_no_navigation_and_utc() {
    let settings = local_settings();
    assert_eq!(*settings.navigation, NavigationStored::default());
    assert_eq!(settings.utc_offset_minutes, 0);
    assert!(settings.chat.recent_searches.is_empty());
}

//! The `[chat]` and `[navigation]` tables of `settings.toml` (Daily use plan, Task 7; spec
//! §7, #371, #315), in a temporary directory.

use std::collections::BTreeMap;
use std::fs;

use flaxative_core::chat::search::{RecentSearch, RecentSearchScope};
use flaxative_core::chat::{ArchivedFilter, ChatSettings, FORUM_FILTERS_MAX, ForumFilters};
use flaxative_core::persist::{ChannelVisit, LastLocation, NavigationStored};
use flaxative_platform::{Paths, settings};
use fluxer_proto::Snowflake;

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

fn paths(dir: &tempfile::TempDir) -> Paths {
    Paths::under(dir.path())
}

fn write(paths: &Paths, text: &str) {
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(settings::file(paths), text).expect("write");
}

fn no_bad_file(paths: &Paths) {
    assert!(
        !settings::file(paths).with_extension("toml.bad").exists(),
        "the file was set aside"
    );
}

fn search(query: &str, ts: u64) -> RecentSearch {
    RecentSearch {
        query: query.to_owned(),
        ts,
    }
}

#[test]
fn chat_settings_stored_round_trip_every_field() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let mut local = settings::load(&paths);
    let defaults = ChatSettings::default();
    local.chat.settings = ChatSettings {
        convert_emoticons: !defaults.convert_emoticons,
        scroll_to_bottom_on_send: !defaults.scroll_to_bottom_on_send,
        show_send_button: !defaults.show_send_button,
        show_media_delete_button: !defaults.show_media_delete_button,
        autocomplete_memes: !defaults.autocomplete_memes,
        upload_attachments_before_sending: Some(false),
        ..defaults
    };
    local.chat.hide_crosspost_nudge = true;
    local.chat.trusted_domains = vec!["example.org".to_owned(), "*.fluxer.dev".to_owned()];
    local.chat.drafts.insert(GENERAL, "hello".to_owned());
    local.chat.recent_searches.insert(
        RecentSearchScope::Guild(GUILD),
        vec![search("from:ada", 1_700_000_000_000), search("has:link", 5)],
    );
    local.chat.recent_searches.insert(
        RecentSearchScope::Channel(DM),
        vec![search("in:dm \"x\"", 0)],
    );

    settings::save(&paths, &local).expect("save");
    let text = fs::read_to_string(settings::file(&paths)).expect("read");
    assert!(text.contains("[chat.settings]"), "{text}");
    assert!(text.contains("show_send_button = true"), "{text}");
    assert_eq!(settings::load(&paths), local);
    no_bad_file(&paths);
}

#[test]
fn one_bad_value_keeps_the_rest() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    write(
        &paths,
        r#"sidebar_width = 300

[chat]
hide_crosspost_nudge = "yes"
trusted_domains = ["example.org", 7, "fluxer.dev"]

[chat.drafts]
1554245923565993984 = "kept"
not-a-channel = "dropped"
1554246065299914752 = 12

[chat.settings]
show_send_button = true
show_gif_button = "no"
convert_emoticons = 1
from_the_future = true

[chat.recent_searches]
"guild:1554245914976059392" = [{ query = "kept", ts = 9 }, { query = 3, ts = 1 }, { ts = 2 }, { query = "no ts" }]
"elsewhere:1" = [{ query = "dropped", ts = 1 }]
"channel:1554246065299914752" = "not a list"
"#,
    );

    let loaded = settings::load(&paths);
    no_bad_file(&paths);
    assert_eq!(loaded.sidebar_width, 300);
    assert!(!loaded.chat.hide_crosspost_nudge);
    assert_eq!(
        loaded.chat.trusted_domains,
        vec!["example.org".to_owned(), "fluxer.dev".to_owned()]
    );
    assert_eq!(
        loaded.chat.drafts,
        BTreeMap::from([(GENERAL, "kept".to_owned())])
    );
    assert_eq!(
        loaded.chat.settings,
        ChatSettings {
            show_send_button: true,
            ..ChatSettings::default()
        }
    );
    assert_eq!(
        loaded.chat.recent_searches,
        BTreeMap::from([(
            RecentSearchScope::Guild(GUILD),
            vec![search("kept", 9), search("no ts", 0)]
        )])
    );

    // A `[chat]` that is not a table costs only itself.
    write(
        &paths,
        "sidebar_width = 300\nchat = 5\nnavigation = \"x\"\n",
    );
    let loaded = settings::load(&paths);
    no_bad_file(&paths);
    assert_eq!(loaded.sidebar_width, 300);
    assert_eq!(*loaded.chat, Default::default());
    assert_eq!(*loaded.navigation, NavigationStored::default());
}

#[test]
fn drafts_round_trip_with_unicode_and_newlines() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let mut local = settings::load(&paths);
    let drafts = [
        (
            GENERAL,
            "line one\nline two\r\n\ttabbed \"quoted\" \\ back'slash",
        ),
        (DM, "héllo 🦀 世界 \u{200d} \u{1F468}\u{200D}\u{1F469}"),
        (Snowflake(u64::MAX), "'''\"\"\" ]] [[ = #not a comment"),
    ];
    for (channel, text) in drafts {
        local.chat.drafts.insert(channel, text.to_owned());
    }
    settings::save(&paths, &local).expect("save");
    let loaded = settings::load(&paths);
    assert_eq!(loaded.chat.drafts, local.chat.drafts);
    assert_eq!(loaded, local);
    no_bad_file(&paths);
}

#[test]
fn recent_searches_per_scope_10_kept_5_shown_dedup_front() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    // A hand-edited file: twelve entries and a duplicate; the store's rules hold on load.
    let mut text = String::from("[chat.recent_searches]\n\"guild:1554245914976059392\" = [\n");
    for n in 0..12 {
        text.push_str(&format!("  {{ query = \"q{n}\", ts = {} }},\n", 100 - n));
    }
    text.push_str("  { query = \"q0\", ts = 1 },\n]\n");
    write(&paths, &text);
    let loaded = settings::load(&paths);
    let kept: Vec<&str> = loaded.chat.recent_searches[&RecentSearchScope::Guild(GUILD)]
        .iter()
        .map(|entry| entry.query.as_str())
        .collect();
    assert_eq!(
        kept,
        vec!["q0", "q1", "q2", "q3", "q4", "q5", "q6", "q7", "q8", "q9"]
    );
}

#[test]
fn navigation_round_trip_and_20_visits_kept() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let mut local = settings::load(&paths);
    local
        .navigation
        .selected_channels
        .insert(Some(GUILD), GENERAL);
    local.navigation.selected_channels.insert(None, DM);
    local.navigation.recent_visits = (0..20)
        .map(|n| ChannelVisit {
            channel_id: Snowflake(5000 - n),
            guild_id: (!n.is_multiple_of(3)).then_some(GUILD),
            ts: 1_700_000_000_000 - n,
        })
        .collect();
    settings::save(&paths, &local).expect("save");
    let text = fs::read_to_string(settings::file(&paths)).expect("read");
    assert!(text.contains("[navigation"), "{text}");
    assert!(text.contains("\"@me\""), "{text}");
    assert_eq!(settings::load(&paths), local);

    // Too many visits, oldest first, in a hand-edited file: newest first, 20 kept.
    let mut text = String::from("[navigation]\nrecent_visits = [\n");
    for n in 0..25 {
        text.push_str(&format!(
            "  {{ channel_id = \"{}\", guild_id = \"@me\", ts = {n} }},\n",
            100 + n
        ));
    }
    text.push_str("]\n");
    write(&paths, &text);
    let loaded = settings::load(&paths);
    assert_eq!(loaded.navigation.recent_visits.len(), 20);
    assert_eq!(
        loaded.navigation.recent_visits[0].channel_id,
        Snowflake(124)
    );
    assert_eq!(
        loaded.navigation.recent_visits[19].channel_id,
        Snowflake(105)
    );
    assert!(
        loaded
            .navigation
            .recent_visits
            .iter()
            .all(|visit| visit.guild_id.is_none())
    );

    // The navigation alone is written by `PersistOp::Navigation`; the rest of the file stays.
    let mut local = settings::load(&paths);
    local.sidebar_width = 400;
    settings::save(&paths, &local).expect("save");
    let mut navigation = NavigationStored::default();
    navigation.selected_channels.insert(Some(GUILD), GENERAL);
    settings::save_navigation(&paths, &navigation).expect("save the navigation");
    let loaded = settings::load(&paths);
    assert_eq!(*loaded.navigation, navigation);
    assert_eq!(loaded.sidebar_width, 400);
    assert_eq!(loaded.installation_id, local.installation_id);
}

#[test]
fn last_location_round_trip() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    assert_eq!(
        settings::load(&paths).navigation.last_location,
        None,
        "a fresh profile has no place"
    );
    for place in [
        LastLocation {
            guild_id: Some(GUILD),
            channel_id: Some(GENERAL),
        },
        LastLocation {
            guild_id: None,
            channel_id: Some(DM),
        },
        LastLocation {
            guild_id: None,
            channel_id: None,
        },
        LastLocation {
            guild_id: Some(GUILD),
            channel_id: None,
        },
    ] {
        let navigation = NavigationStored {
            last_location: Some(place),
            ..NavigationStored::default()
        };
        settings::save_navigation(&paths, &navigation).expect("save the navigation");
        let text = fs::read_to_string(settings::file(&paths)).expect("read");
        assert!(text.contains("last_location"), "{text}");
        assert_eq!(
            settings::load(&paths).navigation.last_location,
            Some(place),
            "{text}"
        );
    }

    // A place that cannot be read is no place; the rest of the table stays.
    for bad in [
        r#"last_location = { guild_id = "not a guild", channel_id = "1" }"#,
        r#"last_location = { channel_id = "1554245923565993984" }"#,
        r#"last_location = { guild_id = "@me", channel_id = 5 }"#,
        r#"last_location = "/channels/@me""#,
    ] {
        write(
            &paths,
            &format!(
                "[navigation]\n{bad}\n\n[navigation.selected_channels]\n\"@me\" = \"1554246065299914752\"\n"
            ),
        );
        let loaded = settings::load(&paths);
        no_bad_file(&paths);
        assert_eq!(loaded.navigation.last_location, None, "{bad}");
        assert_eq!(
            loaded.navigation.selected_channels,
            BTreeMap::from([(None, DM)])
        );
    }
}

#[test]
fn bad_navigation_entry_dropped_rest_kept() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    write(
        &paths,
        r#"[navigation]
recent_visits = [
  { channel_id = "1554245923565993984", guild_id = "1554245914976059392", ts = 30 },
  { channel_id = "not an id", guild_id = "@me", ts = 20 },
  { channel_id = "1554246065299914752", guild_id = "@me", ts = 10 },
  { channel_id = "7", guild_id = "@me" },
  { channel_id = "8", guild_id = 5, ts = 9 },
  "a string",
]

[navigation.selected_channels]
"@me" = "1554246065299914752"
1554245914976059392 = "1554245923565993984"
"not a guild" = "1"
"2" = 3
"#,
    );
    let loaded = settings::load(&paths);
    no_bad_file(&paths);
    assert_eq!(
        loaded.navigation.selected_channels,
        BTreeMap::from([(None, DM), (Some(GUILD), GENERAL)])
    );
    assert_eq!(
        loaded.navigation.recent_visits,
        vec![
            ChannelVisit {
                channel_id: GENERAL,
                guild_id: Some(GUILD),
                ts: 30
            },
            ChannelVisit {
                channel_id: DM,
                guild_id: None,
                ts: 10
            },
        ]
    );
}

#[test]
fn old_file_without_chat_or_navigation_loads_defaults() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    // A file as the previous version wrote it.
    write(
        &paths,
        r#"instance_url = "https://fluxer.forked.io/"
installation_id = "0b0e6f0e-6a53-4c0e-9d0a-3f1f8f1d2c3b"
sidebar_width = 320
notifications_enabled = true

[window]
w = 1280
h = 720
maximized = false

[status_api]
enabled = false
token = "abcdefghijklmnopqrstuvwxyz012345"

[voice]
self_mute = false
self_deaf = false

[media]
volume = 0.5
muted = false

[update]
automatic = true
"#,
    );
    let loaded = settings::load(&paths);
    no_bad_file(&paths);
    assert_eq!(
        loaded.installation_id.to_string(),
        "0b0e6f0e-6a53-4c0e-9d0a-3f1f8f1d2c3b"
    );
    assert_eq!(*loaded.chat, Default::default());
    assert_eq!(*loaded.navigation, NavigationStored::default());
}

#[test]
fn new_file_loads_in_previous_settings_file_shape() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let mut local = settings::load(&paths);
    local.sidebar_width = 333;
    local.chat.settings.show_send_button = true;
    local.chat.drafts.insert(GENERAL, "draft".to_owned());
    local
        .chat
        .recent_searches
        .insert(RecentSearchScope::Guild(GUILD), vec![search("from:ada", 1)]);
    local
        .navigation
        .selected_channels
        .insert(Some(GUILD), GENERAL);
    local.navigation.recent_visits.push(ChannelVisit {
        channel_id: DM,
        guild_id: None,
        ts: 1,
    });
    settings::save(&paths, &local).expect("save");

    // The previous version reads the file with its own `SettingsFile`, which knows neither
    // table: they are ignored, and everything it knows is there.
    let text = fs::read_to_string(settings::file(&paths)).expect("read");
    let previous: previous::SettingsFile =
        toml::from_str(&text).expect("the previous version reads it");
    assert_eq!(previous.sidebar_width, Some(333));
    assert_eq!(
        previous.installation_id.as_deref(),
        Some(local.installation_id.to_string().as_str())
    );
    assert_eq!(
        previous.status_api.token.as_deref(),
        Some(local.status_api.token.as_str())
    );
    assert_eq!(previous.update.automatic, Some(toml::Value::Boolean(true)));
}

#[test]
fn search_dates_use_local_offset() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let loaded = settings::load(&paths);
    // Computed at load, from the system's time zone.
    assert_eq!(
        i32::from(loaded.utc_offset_minutes),
        settings::local_utc_offset_minutes()
    );
    assert!(loaded.utc_offset_minutes.abs() <= 26 * 60);
    // Never saved.
    let text = fs::read_to_string(settings::file(&paths)).expect("read");
    assert!(!text.contains("utc_offset"), "{text}");
}

/// A copy of `SettingsFile` as it was before the `[chat]` and `[navigation]` tables
/// (`flaxative-platform/src/settings.rs` at f2de7cd), deserialising only.
#[allow(
    dead_code,
    reason = "a copy of the previous shape; only parsing matters"
)]
mod previous {
    use std::collections::BTreeMap;

    use serde::Deserialize;

    #[derive(Debug, Default, Deserialize)]
    pub struct SettingsFile {
        pub instance_url: Option<String>,
        pub installation_id: Option<String>,
        pub sidebar_width: Option<u32>,
        pub notifications_enabled: Option<bool>,
        #[serde(default)]
        pub window: WindowFile,
        #[serde(default)]
        pub status_api: StatusApiFile,
        #[serde(default)]
        pub voice: VoiceFile,
        #[serde(default)]
        pub media: MediaFile,
        #[serde(default)]
        pub update: UpdateFile,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct UpdateFile {
        pub channel: Option<toml::Value>,
        pub automatic: Option<toml::Value>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct MediaFile {
        pub volume: Option<toml::Value>,
        pub muted: Option<toml::Value>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct WindowFile {
        pub x: Option<i32>,
        pub y: Option<i32>,
        pub w: Option<u32>,
        pub h: Option<u32>,
        pub maximized: Option<bool>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct StatusApiFile {
        pub enabled: Option<bool>,
        pub token: Option<String>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct VoiceFile {
        pub self_mute: Option<bool>,
        pub self_deaf: Option<bool>,
        #[serde(default)]
        pub local_mutes: Vec<String>,
        #[serde(default)]
        pub volumes: BTreeMap<String, i64>,
        #[serde(default)]
        pub settings: BTreeMap<String, toml::Value>,
        #[serde(default)]
        pub soundboard: SoundboardFile,
        #[serde(default)]
        pub entrance: EntranceFile,
        #[serde(default)]
        pub stream_audio: StreamAudioFile,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct StreamAudioFile {
        pub clock_secs: Option<u64>,
        #[serde(default)]
        pub entries: BTreeMap<String, StreamAudioEntryFile>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct StreamAudioEntryFile {
        pub volume: Option<i64>,
        pub muted: Option<bool>,
        pub last_used_secs: Option<u64>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct EntranceFile {
        #[serde(default)]
        pub mutes: Vec<String>,
        #[serde(default)]
        pub volumes: BTreeMap<String, i64>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct SoundboardFile {
        #[serde(default)]
        pub favourites: Vec<String>,
        #[serde(default)]
        pub listener_mutes: Vec<String>,
        #[serde(default)]
        pub synced: bool,
    }
}

/// The forums' archived-post filters (#780): kept in `[chat]`, most recent first, read entry
/// by entry; a forum on the default is not written, and the list is capped.
#[test]
fn forum_filters_round_trip_capped_and_bad_entries_dropped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let mut local = settings::load(&paths);
    let ideas = Snowflake(1_569_950_000_000_000_001);
    let gallery = Snowflake(1_569_950_000_000_000_002);
    local.chat.forum_filters = ForumFilters::from_entries([
        (ideas, ArchivedFilter::All),
        (gallery, ArchivedFilter::Archived),
        (GENERAL, ArchivedFilter::Active),
    ]);
    settings::save(&paths, &local).expect("save");
    let text = fs::read_to_string(settings::file(&paths)).expect("read");
    assert!(text.contains("forum_filters"), "{text}");
    assert!(text.contains("\"archived\""), "{text}");
    assert!(
        !text.contains("\"active\""),
        "the default is not written: {text}"
    );
    let loaded = settings::load(&paths);
    assert_eq!(loaded, local);
    assert_eq!(
        loaded.chat.forum_filters.entries(),
        [
            (ideas, ArchivedFilter::All),
            (gallery, ArchivedFilter::Archived)
        ]
    );
    assert_eq!(
        loaded.chat.forum_filters.get(GENERAL),
        ArchivedFilter::Active
    );

    // A hand-edited file: unknown names, bad ids and repeats are dropped; past the cap the
    // oldest choices go.
    let mut file = String::from("[chat]\nforum_filters = [\n");
    file.push_str("  { channel_id = \"1\", filter = \"sideways\" },\n");
    file.push_str("  { channel_id = \"x\", filter = \"all\" },\n");
    file.push_str("  { channel_id = \"2\" },\n");
    for id in 10..(10 + FORUM_FILTERS_MAX as u64 + 5) {
        file.push_str(&format!(
            "  {{ channel_id = \"{id}\", filter = \"archived\" }},\n"
        ));
    }
    file.push_str("  { channel_id = \"10\", filter = \"all\" },\n]\n");
    write(&paths, &file);
    let loaded = settings::load(&paths);
    no_bad_file(&paths);
    let entries = loaded.chat.forum_filters.entries();
    assert_eq!(entries.len(), FORUM_FILTERS_MAX);
    assert_eq!(entries[0], (Snowflake(10), ArchivedFilter::Archived));
    assert_eq!(
        loaded.chat.forum_filters.get(Snowflake(1)),
        ArchivedFilter::Active
    );
    assert_eq!(
        loaded
            .chat
            .forum_filters
            .get(Snowflake(10 + FORUM_FILTERS_MAX as u64)),
        ArchivedFilter::Active,
        "past the cap"
    );
}

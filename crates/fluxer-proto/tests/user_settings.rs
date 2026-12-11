//! Typed user settings (Settings Task 1; spec §5.1, D5).

use std::path::{Path, PathBuf};

use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::{
    FriendSourceFlags, GroupDmAddFlags, IncomingCallFlags, ProfilePrivacy, RegionalFormat,
    Snowflake, Theme, TimeFormat, TimestampFormat, UserSettings,
};
use serde_json::{Value, json};

/// The members of `UserSettingsUpdateRequest`, in the order of
/// `sch/domains/user/UserRequestSchemas.ts:347-463` (upstream 45cc79a94).
const SCHEMA_MEMBERS: &[&str] = &[
    "flags",
    "status",
    "status_resets_at",
    "status_resets_to",
    "theme",
    "guild_positions",
    "locale",
    "regional_format",
    "restricted_guilds",
    "bot_restricted_guilds",
    "default_guilds_restricted",
    "bot_default_guilds_restricted",
    "inline_attachment_media",
    "inline_embed_media",
    "gif_auto_play",
    "render_embeds",
    "render_reactions",
    "animate_emoji",
    "animate_stickers",
    "render_spoilers",
    "message_display_compact",
    "friend_source_flags",
    "incoming_call_flags",
    "group_dm_add_permission_flags",
    "guild_folders",
    "custom_status",
    "afk_timeout",
    "time_format",
    "timestamp_format",
    "developer_mode",
    "trusted_domains",
    "default_hide_muted_channels",
    "sensitive_content_friend_dm_filter",
    "sensitive_content_non_friend_dm_filter",
    "sensitive_content_guild_filter",
    "allow_mature_content_on_ios",
    "suppress_unprivileged_self_mentions",
    "suppress_unprivileged_self_mentions_bypass_user_ids",
    "staff_dm_access_user_ids",
    "profile_privacy",
    "default_share_voice_activity",
    "privacy_setup_version",
    "synced_preferences",
    "synced_preferences_base_hash",
];

fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rest")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture")).expect("json")
}

fn settings(value: Value) -> UserSettings {
    UserSettings::from(value)
}

/// What the accessor of `member` reads, as text; `None` when the member has no accessor.
fn read(settings: &UserSettings, member: &str) -> Option<String> {
    let text = match member {
        "status" => format!("{:?}", settings.status()),
        "status_resets_at" => format!("{:?}", settings.status_resets_at()),
        "status_resets_to" => format!("{:?}", settings.status_resets_to()),
        "theme" => format!("{:?}", settings.theme()),
        "guild_positions" => format!("{:?}", settings.guild_positions()),
        "locale" => format!("{:?}", settings.locale()),
        "regional_format" => format!("{:?}", settings.regional_format()),
        "restricted_guilds" => format!("{:?}", settings.restricted_guilds()),
        "bot_restricted_guilds" => format!("{:?}", settings.bot_restricted_guilds()),
        "default_guilds_restricted" => format!(
            "{:?}",
            (
                settings.default_guilds_restricted(false),
                settings.default_guilds_restricted(true)
            )
        ),
        "bot_default_guilds_restricted" => {
            format!("{:?}", settings.bot_default_guilds_restricted())
        }
        "inline_attachment_media" => format!("{:?}", settings.inline_attachment_media()),
        "inline_embed_media" => format!("{:?}", settings.inline_embed_media()),
        "gif_auto_play" => format!("{:?}", settings.gif_auto_play()),
        "render_embeds" => format!("{:?}", settings.render_embeds()),
        "render_reactions" => format!("{:?}", settings.render_reactions()),
        "animate_emoji" => format!("{:?}", settings.animate_emoji()),
        "animate_stickers" => format!("{:?}", settings.animate_stickers()),
        "render_spoilers" => format!("{:?}", settings.render_spoilers()),
        "message_display_compact" => format!("{:?}", settings.message_display_compact()),
        "friend_source_flags" => format!(
            "{:?}",
            (
                settings.friend_source_flags(false),
                settings.friend_source_flags(true)
            )
        ),
        "incoming_call_flags" => format!("{:?}", settings.incoming_call_flags()),
        "group_dm_add_permission_flags" => {
            format!("{:?}", settings.group_dm_add_permission_flags())
        }
        "custom_status" => format!("{:?}", settings.custom_status()),
        "afk_timeout" => format!("{:?}", settings.afk_timeout()),
        "time_format" => format!("{:?}", settings.time_format()),
        "timestamp_format" => format!("{:?}", settings.timestamp_format()),
        "developer_mode" => format!("{:?}", settings.developer_mode()),
        "trusted_domains" => format!("{:?}", settings.trusted_domains()),
        "default_hide_muted_channels" => format!("{:?}", settings.default_hide_muted_channels()),
        "profile_privacy" => format!("{:?}", settings.profile_privacy()),
        "default_share_voice_activity" => format!("{:?}", settings.default_share_voice_activity()),
        "synced_preferences" => format!("{:?}", settings.synced_preferences()),
        _ => return None,
    };
    Some(text)
}

#[test]
fn every_schema_member_is_read_or_listed_as_unread() {
    let full = fixture("user_settings_full.json");
    let empty = settings(json!({}));
    for member in SCHEMA_MEMBERS {
        if UserSettings::NOT_READ.contains(member) {
            assert!(
                read(&empty, member).is_none(),
                "{member} is listed as not read but has an accessor"
            );
            continue;
        }
        let missing = read(&empty, member)
            .unwrap_or_else(|| panic!("{member} has neither an accessor nor a NOT_READ line"));
        // The accessor reads this very member: given only it, with the full fixture's value
        // (never the default), the answer changes.
        let value = full.get(*member).cloned().unwrap_or_else(|| match *member {
            "guild_positions" => json!(["1533494601170563073"]),
            other => panic!("the full fixture lacks {other}"),
        });
        let alone = settings(json!({ *member: value }));
        assert_ne!(
            read(&alone, member).as_deref(),
            Some(missing.as_str()),
            "{member}: the accessor does not read the member"
        );
    }
    for member in UserSettings::NOT_READ {
        assert!(
            SCHEMA_MEMBERS.contains(member),
            "{member} is not a member of the schema"
        );
    }
}

#[test]
fn defaults_when_missing_are_the_servers() {
    // `api/models/UserSettings.ts:186-257`.
    let empty = settings(json!({}));
    assert_eq!(empty.theme(), Theme::Dark);
    assert_eq!(empty.time_format(), TimeFormat::Auto);
    assert_eq!(empty.timestamp_format(), TimestampFormat::Auto);
    assert!(!empty.developer_mode());
    assert_eq!(empty.profile_privacy(), ProfilePrivacy::AllGuilds);
    assert_eq!(
        empty.friend_source_flags(false),
        FriendSourceFlags::MUTUAL_FRIENDS | FriendSourceFlags::MUTUAL_GUILDS
    );
    assert_eq!(
        empty.friend_source_flags(true),
        FriendSourceFlags::MUTUAL_FRIENDS
            | FriendSourceFlags::MUTUAL_GUILDS
            | FriendSourceFlags::NO_RELATION
    );
    assert_eq!(empty.incoming_call_flags(), IncomingCallFlags::FRIENDS_ONLY);
    assert_eq!(
        empty.group_dm_add_permission_flags(),
        GroupDmAddFlags::FRIENDS_ONLY
    );
    assert!(empty.default_guilds_restricted(false));
    assert!(!empty.default_guilds_restricted(true));
    assert!(!empty.bot_default_guilds_restricted());
    assert!(empty.restricted_guilds().is_empty());
    assert!(empty.bot_restricted_guilds().is_empty());
    assert!(empty.default_share_voice_activity());
    assert!(empty.animate_emoji());
    assert!(empty.gif_auto_play());
    assert_eq!(empty.animate_stickers(), 0);
    assert!(!empty.message_display_compact());
    assert_eq!(empty.locale(), None);

    // The server sends `null` for an empty guild list (`UserSettings.ts:156-157`).
    let nulls = settings(json!({"restricted_guilds": null, "bot_restricted_guilds": null}));
    assert!(nulls.restricted_guilds().is_empty());
    assert!(nulls.bot_restricted_guilds().is_empty());

    // Wrong types read as the default too.
    let odd = settings(json!({
        "theme": 3,
        "developer_mode": "yes",
        "incoming_call_flags": "8",
        "friend_source_flags": -1,
        "group_dm_add_permission_flags": 4_294_967_296_u64,
        "animate_stickers": 9,
        "restricted_guilds": ["not an id", "1533494601170563073"],
    }));
    assert_eq!(odd.theme(), Theme::Dark);
    assert!(!odd.developer_mode());
    assert_eq!(odd.incoming_call_flags(), IncomingCallFlags::FRIENDS_ONLY);
    assert_eq!(
        odd.friend_source_flags(false),
        FriendSourceFlags::server_default(false)
    );
    assert_eq!(
        odd.group_dm_add_permission_flags(),
        GroupDmAddFlags::FRIENDS_ONLY
    );
    assert_eq!(odd.animate_stickers(), 0);
    assert_eq!(
        odd.restricted_guilds(),
        vec![Snowflake::from(1_533_494_601_170_563_073_u64)]
    );

    // Not an object at all.
    let garbage = settings(json!("garbage"));
    assert_eq!(garbage.theme(), Theme::Dark);
    assert!(garbage.default_share_voice_activity());
}

#[test]
fn unknown_theme_reads_as_dark() {
    for (wire, theme) in [
        ("dark", Theme::Dark),
        ("dark_legacy", Theme::DarkLegacy),
        ("coal", Theme::Coal),
        ("light", Theme::Light),
        ("system", Theme::System),
        ("aurora", Theme::Dark),
        ("", Theme::Dark),
        ("Light", Theme::Dark),
    ] {
        assert_eq!(settings(json!({ "theme": wire })).theme(), theme, "{wire}");
        assert_eq!(Theme::from_wire(wire), theme, "{wire}");
    }
    for theme in Theme::ALL {
        assert_eq!(Theme::from_wire(theme.as_str()), theme);
        assert_eq!(serde_json::to_value(theme).unwrap(), json!(theme.as_str()));
    }
    let unknown = settings(fixture("user_settings_unknown_members.json"));
    assert_eq!(unknown.theme(), Theme::Dark);
}

#[test]
fn flag_bits_match_the_constants() {
    // `const/UserConstants.ts:308-312`.
    assert_eq!(FriendSourceFlags::MUTUAL_FRIENDS.bits(), 1);
    assert_eq!(FriendSourceFlags::MUTUAL_GUILDS.bits(), 2);
    assert_eq!(FriendSourceFlags::NO_RELATION.bits(), 4);
    // `UserConstants.ts:318-325`.
    assert_eq!(IncomingCallFlags::FRIENDS_OF_FRIENDS.bits(), 1);
    assert_eq!(IncomingCallFlags::GUILD_MEMBERS.bits(), 2);
    assert_eq!(IncomingCallFlags::EVERYONE.bits(), 4);
    assert_eq!(IncomingCallFlags::FRIENDS_ONLY.bits(), 8);
    assert_eq!(IncomingCallFlags::NOBODY.bits(), 16);
    assert_eq!(IncomingCallFlags::SILENT_EVERYONE.bits(), 32);
    // `UserConstants.ts:334-340`.
    assert_eq!(GroupDmAddFlags::FRIENDS_OF_FRIENDS.bits(), 1);
    assert_eq!(GroupDmAddFlags::GUILD_MEMBERS.bits(), 2);
    assert_eq!(GroupDmAddFlags::EVERYONE.bits(), 4);
    assert_eq!(GroupDmAddFlags::FRIENDS_ONLY.bits(), 8);
    assert_eq!(GroupDmAddFlags::NOBODY.bits(), 16);

    // Read from the wire, with bits this client does not know kept.
    let full = settings(fixture("user_settings_full.json"));
    assert_eq!(
        full.friend_source_flags(false),
        FriendSourceFlags::NO_RELATION
    );
    assert_eq!(
        full.incoming_call_flags(),
        IncomingCallFlags::GUILD_MEMBERS | IncomingCallFlags::SILENT_EVERYONE
    );
    assert_eq!(
        full.group_dm_add_permission_flags(),
        GroupDmAddFlags::NOBODY
    );
    let unknown = settings(fixture("user_settings_unknown_members.json"));
    assert_eq!(unknown.friend_source_flags(false).bits(), 4103);
    assert_eq!(unknown.incoming_call_flags().bits(), 1032);
    assert_eq!(unknown.group_dm_add_permission_flags().bits(), 520);
    assert_eq!(
        serde_json::to_value(unknown.incoming_call_flags()).unwrap(),
        json!(1032)
    );
}

#[test]
fn out_of_range_formats_read_as_auto() {
    for value in [
        json!(3),
        json!(7),
        json!(-1),
        json!(1.5),
        json!("1"),
        json!(null),
    ] {
        let settings = settings(json!({ "time_format": value, "timestamp_format": value }));
        assert_eq!(settings.time_format(), TimeFormat::Auto, "{value}");
        if value != json!(3) {
            assert_eq!(
                settings.timestamp_format(),
                TimestampFormat::Auto,
                "{value}"
            );
        }
    }
    assert_eq!(
        settings(json!({"timestamp_format": 4})).timestamp_format(),
        TimestampFormat::Auto
    );
    assert_eq!(
        settings(json!({"profile_privacy": 3})).profile_privacy(),
        ProfilePrivacy::AllGuilds
    );
    for (wire, format) in [
        (0, TimeFormat::Auto),
        (1, TimeFormat::TwelveHour),
        (2, TimeFormat::TwentyFourHour),
    ] {
        assert_eq!(
            settings(json!({ "time_format": wire })).time_format(),
            format
        );
        assert_eq!(format.to_wire(), wire);
    }
    for (wire, format) in [
        (0, TimestampFormat::Auto),
        (1, TimestampFormat::Iso8601),
        (2, TimestampFormat::DayMonthYear),
        (3, TimestampFormat::MonthDayYear),
    ] {
        assert_eq!(
            settings(json!({ "timestamp_format": wire })).timestamp_format(),
            format
        );
        assert_eq!(format.to_wire(), wire);
    }
    for (wire, privacy) in [
        (0, ProfilePrivacy::AllGuilds),
        (1, ProfilePrivacy::SmallGuildsOnly),
        (2, ProfilePrivacy::FriendsOnly),
    ] {
        assert_eq!(
            settings(json!({ "profile_privacy": wire })).profile_privacy(),
            privacy
        );
    }
    let unknown = settings(fixture("user_settings_unknown_members.json"));
    assert_eq!(unknown.time_format(), TimeFormat::Auto);
    assert_eq!(unknown.timestamp_format(), TimestampFormat::Auto);
    assert_eq!(unknown.profile_privacy(), ProfilePrivacy::AllGuilds);
}

#[test]
fn patch_serialises_only_set_members() {
    assert_eq!(
        serde_json::to_value(UserSettingsPatch::default()).unwrap(),
        json!({})
    );
    let patch = UserSettingsPatch {
        theme: Some(Theme::DarkLegacy),
        time_format: Some(TimeFormat::TwentyFourHour),
        timestamp_format: Some(TimestampFormat::Iso8601),
        developer_mode: Some(false),
        profile_privacy: Some(ProfilePrivacy::SmallGuildsOnly),
        friend_source_flags: Some(
            FriendSourceFlags::MUTUAL_FRIENDS | FriendSourceFlags::NO_RELATION,
        ),
        incoming_call_flags: Some(IncomingCallFlags::EVERYONE | IncomingCallFlags::SILENT_EVERYONE),
        group_dm_add_permission_flags: Some(GroupDmAddFlags::NOBODY),
        default_guilds_restricted: Some(true),
        bot_default_guilds_restricted: Some(false),
        restricted_guilds: Some(vec![Snowflake::from(1_533_494_601_170_563_073_u64)]),
        bot_restricted_guilds: Some(vec![]),
        ..UserSettingsPatch::default()
    };
    let body = serde_json::to_value(&patch).unwrap();
    assert_eq!(
        body,
        json!({
            "theme": "dark_legacy",
            "time_format": 2,
            "timestamp_format": 1,
            "developer_mode": false,
            "profile_privacy": 1,
            "friend_source_flags": 5,
            "incoming_call_flags": 36,
            "group_dm_add_permission_flags": 16,
            "default_guilds_restricted": true,
            "bot_default_guilds_restricted": false,
            "restricted_guilds": ["1533494601170563073"],
            "bot_restricted_guilds": [],
        })
    );
    // Every member the patch writes is a member of the schema.
    let all = UserSettingsPatch {
        theme: Some(Theme::Light),
        ..patch
    };
    for member in serde_json::to_value(&all)
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
    {
        assert!(SCHEMA_MEMBERS.contains(&member.as_str()), "{member}");
    }
    // It reads back the same.
    let back: UserSettingsPatch = serde_json::from_value(body).unwrap();
    assert_eq!(back.theme, Some(Theme::DarkLegacy));
    assert_eq!(back.incoming_call_flags.map(|flags| flags.bits()), Some(36));
}

#[test]
fn unknown_members_survive_a_round_trip() {
    for name in [
        "user_settings_unknown_members.json",
        "user_settings_full.json",
    ] {
        let raw = fixture(name);
        let settings: UserSettings = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(serde_json::to_value(&settings).unwrap(), raw, "{name}");
    }

    // Applying a patch changes the members it sets and nothing else.
    let raw = fixture("user_settings_unknown_members.json");
    let mut settings: UserSettings = serde_json::from_value(raw.clone()).unwrap();
    settings.apply(&UserSettingsPatch {
        theme: Some(Theme::Coal),
        time_format: Some(TimeFormat::TwelveHour),
        ..UserSettingsPatch::default()
    });
    assert_eq!(settings.theme(), Theme::Coal);
    assert_eq!(settings.time_format(), TimeFormat::TwelveHour);
    let mut expected = raw;
    expected["theme"] = json!("coal");
    expected["time_format"] = json!(1);
    assert_eq!(serde_json::to_value(&settings).unwrap(), expected);

    // A member the patch clears becomes `null`, as in the server's answer.
    let mut cleared = UserSettings::from(json!({"custom_status": {"text": "an example"}}));
    cleared.apply(&UserSettingsPatch {
        custom_status: Some(None),
        ..UserSettingsPatch::default()
    });
    assert_eq!(
        serde_json::to_value(&cleared).unwrap(),
        json!({"custom_status": null})
    );
    assert!(cleared.custom_status().is_none());

    // Settings that were not an object become one.
    let mut garbage = UserSettings::from(json!([1, 2]));
    garbage.apply(&UserSettingsPatch {
        developer_mode: Some(true),
        ..UserSettingsPatch::default()
    });
    assert!(garbage.developer_mode());
}

/// The wrapper's JSON is private (a `compile_fail` doctest on `UserSettings` proves that
/// `settings.0` does not compile outside this crate). This guards the other half: no source
/// file outside `fluxer-proto` builds the wrapper by its tuple constructor or reaches into
/// its JSON.
#[test]
fn nothing_outside_proto_needs_the_raw_value() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root");
    let mut files = Vec::new();
    for dir in ["crates", "apps", "xtask"] {
        collect_rust_files(&root.join(dir), &mut files);
    }
    assert!(!files.is_empty());
    let mut offenders = Vec::new();
    for file in files {
        if file
            .components()
            .any(|part| part.as_os_str() == "fluxer-proto")
        {
            continue;
        }
        let text = std::fs::read_to_string(&file).expect("source");
        for (number, line) in text.lines().enumerate() {
            if tuple_constructor(line) {
                offenders.push(format!(
                    "{}:{}: {}",
                    file.display(),
                    number + 1,
                    line.trim()
                ));
            }
        }
        // `settings.0`, also when rustfmt split it over lines (`settings\n    .0\n    .get`).
        let joined: String = text.split_whitespace().collect();
        if joined.contains("settings.0.") || joined.contains("settings.0[") {
            offenders.push(format!("{}: indexes the settings JSON", file.display()));
        }
    }
    assert!(offenders.is_empty(), "{offenders:#?}");
}

/// `UserSettings(` not preceded by an identifier character (so `PatchUserSettings(` is not
/// one).
fn tuple_constructor(line: &str) -> bool {
    line.match_indices("UserSettings(").any(|(at, _)| {
        line[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !(before.is_alphanumeric() || before == '_'))
    })
}

fn collect_rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            collect_rust_files(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
}

// i18n Task 5 (#1240): the interface language and the regional format (spec §3.3, §3.4).

#[test]
fn regional_format_reads_null_system_and_tag() {
    // `UserSettings.ts:244`: `null` is the server's default, "Same as language".
    for value in [json!({}), json!({"regional_format": null})] {
        assert_eq!(
            settings(value).regional_format(),
            RegionalFormat::SameAsLanguage
        );
    }
    assert_eq!(
        settings(json!({"regional_format": "system"})).regional_format(),
        RegionalFormat::System
    );
    for tag in ["fr-CA", "es-419", "fil-PH", "en-US"] {
        assert_eq!(
            settings(json!({"regional_format": tag})).regional_format(),
            RegionalFormat::Tag(tag.to_owned())
        );
    }
    // The full fixture's value, through the accessor.
    assert_eq!(
        settings(fixture("user_settings_full.json")).regional_format(),
        RegionalFormat::Tag("fr-CA".to_owned())
    );
    // The pattern is the server's, verbatim (`Locales.ts:78`).
    assert_eq!(
        RegionalFormat::PATTERN,
        r"^(?:system|[a-z]{2,3}-(?:[A-Z]{2}|\d{3}))$"
    );
}

#[test]
fn an_invalid_regional_format_is_same_as_language() {
    // What the server's pattern refuses (`UserSettingsValidation.test.ts:58-60` refuses "de"
    // and "de-de"), and values that are not strings, read as the default.
    for value in [
        json!("de"),
        json!("de-de"),
        json!("DE-DE"),
        json!("fr_CA"),
        json!("fr-CAN"),
        json!("fr-1234"),
        json!("abcd-US"),
        json!("x-US"),
        json!("System"),
        json!(" fr-CA"),
        json!("fr-CA "),
        json!("ér-CA"),
        json!(""),
        json!(42),
        json!(true),
        json!(["fr-CA"]),
    ] {
        assert_eq!(
            settings(json!({"regional_format": value.clone()})).regional_format(),
            RegionalFormat::SameAsLanguage,
            "{value}"
        );
    }
    assert_eq!(RegionalFormat::from_wire("de"), None);
    assert!(serde_json::from_value::<RegionalFormat>(json!("de")).is_err());
}

#[test]
fn patch_sends_only_the_members_set() {
    // The language alone: one member, nothing else.
    let language = UserSettingsPatch {
        locale: Some("fr".to_owned()),
        ..UserSettingsPatch::default()
    };
    assert_eq!(
        serde_json::to_value(&language).unwrap(),
        json!({"locale": "fr"})
    );
    // Each regional format alone, "Same as language" as `null` (`LanguageTab.tsx:464`).
    for (format, wire) in [
        (RegionalFormat::SameAsLanguage, Value::Null),
        (RegionalFormat::System, json!("system")),
        (RegionalFormat::Tag("fr-CA".to_owned()), json!("fr-CA")),
    ] {
        let patch = UserSettingsPatch {
            regional_format: Some(format.clone()),
            ..UserSettingsPatch::default()
        };
        let body = serde_json::to_value(&patch).unwrap();
        assert_eq!(body, json!({ "regional_format": wire }));
        // It reads back the same, `null` included.
        let back: UserSettingsPatch = serde_json::from_value(body).unwrap();
        assert_eq!(back, patch);
    }
    // Absent stays absent.
    let back: UserSettingsPatch = serde_json::from_value(json!({"theme": "dark"})).unwrap();
    assert_eq!(back.regional_format, None);
    assert_eq!(back.locale, None);
    // Both members are members of the schema.
    for member in ["locale", "regional_format"] {
        assert!(SCHEMA_MEMBERS.contains(&member));
    }
    // Applied to stored settings, the other members are kept.
    let mut stored =
        settings(json!({"theme": "light", "locale": "en-US", "regional_format": "de-DE"}));
    stored.apply(&UserSettingsPatch {
        locale: Some("fr".to_owned()),
        regional_format: Some(RegionalFormat::SameAsLanguage),
        ..UserSettingsPatch::default()
    });
    assert_eq!(stored.locale(), Some("fr"));
    assert_eq!(stored.regional_format(), RegionalFormat::SameAsLanguage);
    assert_eq!(stored.theme(), Theme::Light);
    assert_eq!(
        serde_json::to_value(&stored).unwrap(),
        json!({"theme": "light", "locale": "fr", "regional_format": null})
    );
}

//! Tests for the `fluxer-proto` primitives: snowflakes, timestamps, permissions and the wire
//! enums with `Unknown` fallbacks (Foundation plan, Task 2).

use fluxer_proto::{
    ChannelType, FLUXER_EPOCH, MessageType, Permissions, Snowflake, Timestamp, UserStatus,
};
use proptest::prelude::*;
use serde_json::json;

const SAMPLE_ID: &str = "1554245914976059392";

#[test]
fn snowflake_roundtrips_as_string() {
    let parsed: Snowflake = serde_json::from_str(&format!("\"{SAMPLE_ID}\"")).unwrap();
    assert_eq!(parsed, Snowflake(1_554_245_914_976_059_392));
    assert_eq!(
        serde_json::to_string(&parsed).unwrap(),
        format!("\"{SAMPLE_ID}\"")
    );

    // `FromStr` / `Display` agree with serde.
    let from_str: Snowflake = SAMPLE_ID.parse().unwrap();
    assert_eq!(from_str, parsed);
    assert_eq!(from_str.to_string(), SAMPLE_ID);

    // Not a decimal integer → error, never a panic.
    assert!("abc".parse::<Snowflake>().is_err());
    assert!("".parse::<Snowflake>().is_err());
    assert!("-1".parse::<Snowflake>().is_err());
    assert!(serde_json::from_str::<Snowflake>("\"18446744073709551616\"").is_err());
}

#[test]
fn snowflake_accepts_json_integers_too() {
    // Tolerance: a server that sent a bare number must not break the client.
    let parsed: Snowflake = serde_json::from_value(json!(1024)).unwrap();
    assert_eq!(parsed, Snowflake(1024));
    // But it always serializes as a string, like the fork does.
    assert_eq!(serde_json::to_value(parsed).unwrap(), json!("1024"));
}

#[test]
fn snowflake_timestamp_uses_fluxer_epoch() {
    assert_eq!(FLUXER_EPOCH, 1_420_070_400_000);

    // The epoch itself: a snowflake with no time bits set.
    assert_eq!(Snowflake(0).timestamp().unix_millis(), 1_420_070_400_000);
    assert_eq!(
        Snowflake(0).timestamp().to_string(),
        "2015-01-01T00:00:00.000Z"
    );

    // One millisecond after the epoch is the lowest time bit (bit 22).
    assert_eq!(
        Snowflake(1 << 22).timestamp().unix_millis(),
        FLUXER_EPOCH as i64 + 1
    );
    assert_eq!(Snowflake(1 << 22).timestamp_millis(), FLUXER_EPOCH + 1);
    // Worker and sequence bits do not move the timestamp.
    assert_eq!(Snowflake((1 << 22) - 1).timestamp_millis(), FLUXER_EPOCH);

    // The sample id from the plan: 1554245914976059392 >> 22 = 370_561_102_623 ms after the
    // epoch → 1_790_631_502_623 ms since the Unix epoch (2026-09-28T21:38:22.623Z).
    let id: Snowflake = SAMPLE_ID.parse().unwrap();
    assert_eq!(id.timestamp_millis(), 1_790_631_502_623);
    assert_eq!(id.timestamp().to_string(), "2026-09-28T21:38:22.623Z");

    // The largest possible snowflake still has a representable timestamp (year 2154).
    let max = Snowflake(u64::MAX).timestamp();
    assert!(max.to_string().starts_with("2154-"));
}

#[test]
fn timestamp_roundtrips_rfc3339() {
    // The server is JavaScript: it emits `Date#toISOString()` strings.
    let wire = "\"2026-09-28T19:17:20.326Z\"";
    let ts: Timestamp = serde_json::from_str(wire).unwrap();
    assert_eq!(ts.unix_millis(), 1_790_623_040_326);
    assert_eq!(serde_json::to_string(&ts).unwrap(), wire);

    // Offsets and other fractional precisions are accepted and normalised to UTC millis.
    let with_offset: Timestamp = "2026-09-28T21:17:20.3+02:00".parse().unwrap();
    assert_eq!(with_offset.to_string(), "2026-09-28T19:17:20.300Z");
    let no_fraction: Timestamp = "2026-09-28T19:17:20Z".parse().unwrap();
    assert_eq!(no_fraction.to_string(), "2026-09-28T19:17:20.000Z");

    assert!("yesterday".parse::<Timestamp>().is_err());
    assert!(serde_json::from_str::<Timestamp>("1790627840326").is_err());

    // Ordering follows time.
    assert!(no_fraction < with_offset);
    assert_eq!(Timestamp::from_unix_millis(1_790_623_040_326), Some(ts));
}

#[test]
fn timestamp_out_of_range_is_error_not_panic() {
    // The local date-time is valid but the UTC instant is past year 9999: the server must
    // not be able to panic the client with it.
    for input in [
        "9999-12-31T23:59:59-23:59",
        "9999-12-31T23:59:59.999-00:01",
        "0000-01-01T00:00:00+00:01",
        "0000-01-01T00:00:00.000+23:59",
    ] {
        assert!(input.parse::<Timestamp>().is_err(), "{input}");
        assert!(
            serde_json::from_value::<Timestamp>(json!(input)).is_err(),
            "{input}"
        );
    }

    // The same through the `time` conversion.
    let past_the_end = time::macros::datetime!(9999-12-31 23:59:59 -23:59);
    assert_eq!(Timestamp::from_offset_date_time(past_the_end), None);
    assert!(Timestamp::try_from(past_the_end).is_err());

    // Unix milliseconds obey the same range (years 0000-9999).
    assert_eq!(Timestamp::from_unix_millis(253_402_300_800_000), None);
    assert_eq!(Timestamp::from_unix_millis(-62_167_219_200_001), None);
    assert_eq!(Timestamp::from_unix_millis(i64::MAX), None);
    assert_eq!(Timestamp::from_unix_millis(i64::MIN), None);
    assert_eq!(
        Timestamp::from_unix_millis(253_402_300_799_999).map(|ts| ts.to_string()),
        Some("9999-12-31T23:59:59.999Z".to_owned())
    );
    assert_eq!(
        Timestamp::from_unix_millis(-62_167_219_200_000).map(|ts| ts.to_string()),
        Some("0000-01-01T00:00:00.000Z".to_owned())
    );

    // The edges of the range still parse.
    let last: Timestamp = "9999-12-31T23:59:59.999Z".parse().unwrap();
    assert_eq!(last.to_string(), "9999-12-31T23:59:59.999Z");
    let last_with_offset: Timestamp = "9999-12-31T22:59:59.999999-01:00".parse().unwrap();
    assert_eq!(last_with_offset, last);
    let first: Timestamp = "0000-01-01T00:00:00Z".parse().unwrap();
    assert_eq!(first.to_string(), "0000-01-01T00:00:00.000Z");
    let in_range = time::macros::datetime!(2026-09-28 21:17:20.3004 +02:00);
    assert_eq!(
        Timestamp::from_offset_date_time(in_range).map(|ts| ts.to_string()),
        Some("2026-09-28T19:17:20.300Z".to_owned())
    );
}

#[test]
fn timestamp_output_is_normalised_to_to_iso_string_form() {
    // Whatever RFC 3339 spelling comes in, `YYYY-MM-DDTHH:MM:SS.mmmZ` goes out. A fixture
    // only round-trips byte-for-byte when it is already in that form.
    let canonical = "2026-09-28T19:17:20.326Z";
    for input in [
        canonical,
        "2026-09-28T19:17:20.326z",
        "2026-09-28t19:17:20.326Z",
        "2026-09-28 19:17:20.326Z",
        "2026-09-28T19:17:20.326000+00:00",
        "2026-09-28T19:17:20.326999Z",
        "2026-09-28T21:17:20.326+02:00",
    ] {
        let ts: Timestamp = input.parse().unwrap_or_else(|e| panic!("{input}: {e}"));
        assert_eq!(ts.to_string(), canonical, "{input}");
    }
    // A leap second is accepted and clamped to the last millisecond of that minute.
    let leap: Timestamp = "2016-12-31T23:59:60Z".parse().unwrap();
    assert_eq!(leap.to_string(), "2016-12-31T23:59:59.999Z");
}

#[test]
fn permissions_parse_decimal_string_bitfield() {
    let perms: Permissions = serde_json::from_str("\"1024\"").unwrap();
    assert!(perms.contains(Permissions::VIEW_CHANNEL));
    assert!(!perms.contains(Permissions::SEND_MESSAGES));
    assert_eq!(perms, Permissions::VIEW_CHANNEL);
    assert_eq!(serde_json::to_string(&perms).unwrap(), "\"1024\"");

    // Fork-specific bits (packages/constants/src/ChannelConstants.ts).
    assert_eq!(Permissions::VIEW_CHANNEL.bits(), 1 << 10);
    assert_eq!(Permissions::USE_SOUNDBOARD.bits(), 1 << 42);
    assert_eq!(Permissions::USE_EXTERNAL_SOUNDS.bits(), 1 << 45);
    assert_eq!(Permissions::VIEW_CHANNEL_MEMBERS.bits(), 1 << 54);

    // Large values round-trip through the string form without precision loss.
    let all: Permissions = serde_json::from_str("\"18014398509481984\"").unwrap();
    assert_eq!(all, Permissions::VIEW_CHANNEL_MEMBERS);

    // Unknown bits are preserved, not dropped: a newer server must not lose data here.
    let future: Permissions = serde_json::from_str("\"9223372036854775808\"").unwrap();
    assert_eq!(future.bits(), 1 << 63);
    assert_eq!(
        serde_json::to_string(&future).unwrap(),
        "\"9223372036854775808\""
    );

    // Bare integers are tolerated on input.
    let from_number: Permissions = serde_json::from_value(json!(8)).unwrap();
    assert_eq!(from_number, Permissions::ADMINISTRATOR);

    assert!(serde_json::from_str::<Permissions>("\"nope\"").is_err());
    assert_eq!(Permissions::empty().to_string(), "0");
}

#[test]
fn channel_type_unknown_value_preserved() {
    let unknown: ChannelType = serde_json::from_value(json!(777)).unwrap();
    assert_eq!(unknown, ChannelType::Unknown(777));
    assert_eq!(serde_json::to_value(unknown).unwrap(), json!(777));
    assert_eq!(ChannelType::from(777), ChannelType::Unknown(777));
    assert_eq!(u16::from(unknown), 777);

    // Every known value maps to its variant and back.
    let known = [
        (0, ChannelType::GuildText),
        (1, ChannelType::Dm),
        (2, ChannelType::GuildVoice),
        (3, ChannelType::GroupDm),
        (4, ChannelType::GuildCategory),
        (5, ChannelType::GuildAnnouncement),
        (10, ChannelType::AnnouncementThread),
        (11, ChannelType::PublicThread),
        (12, ChannelType::PrivateThread),
        (15, ChannelType::GuildForum),
        (16, ChannelType::GuildMedia),
        (998, ChannelType::GuildLink),
        (999, ChannelType::DmPersonalNotes),
    ];
    for (value, variant) in known {
        assert_eq!(ChannelType::from(value), variant, "value {value}");
        assert_eq!(u16::from(variant), value, "{variant:?}");
        let parsed: ChannelType = serde_json::from_value(json!(value)).unwrap();
        assert_eq!(parsed, variant);
        assert_eq!(serde_json::to_value(variant).unwrap(), json!(value));
    }
    // The fallback is never used for a known value.
    assert_ne!(ChannelType::from(0), ChannelType::Unknown(0));

    // Non-integer input is an error, not a panic.
    assert!(serde_json::from_value::<ChannelType>(json!("text")).is_err());
    assert!(serde_json::from_value::<ChannelType>(json!(70_000)).is_err());
    assert!(serde_json::from_value::<ChannelType>(json!(-1)).is_err());
}

#[test]
fn message_type_known_values_and_unknown_fallback() {
    let known = [
        (0, MessageType::Default),
        (1, MessageType::RecipientAdd),
        (2, MessageType::RecipientRemove),
        (3, MessageType::Call),
        (4, MessageType::ChannelNameChange),
        (5, MessageType::ChannelIconChange),
        (6, MessageType::ChannelPinnedMessage),
        (7, MessageType::UserJoin),
        (12, MessageType::ChannelFollowAdd),
        (18, MessageType::ThreadCreated),
        (19, MessageType::Reply),
        (21, MessageType::ThreadStarterMessage),
        (99, MessageType::ClientSystem),
    ];
    for (value, variant) in known {
        assert_eq!(MessageType::from(value), variant, "value {value}");
        assert_eq!(u16::from(variant), value, "{variant:?}");
        let parsed: MessageType = serde_json::from_value(json!(value)).unwrap();
        assert_eq!(parsed, variant);
        assert_eq!(serde_json::to_value(variant).unwrap(), json!(value));
    }
    let unknown: MessageType = serde_json::from_value(json!(42)).unwrap();
    assert_eq!(unknown, MessageType::Unknown(42));
    assert_eq!(serde_json::to_value(unknown).unwrap(), json!(42));
}

#[test]
fn user_status_strings_and_unknown_fallback() {
    let known = [
        ("online", UserStatus::Online),
        ("idle", UserStatus::Idle),
        ("dnd", UserStatus::Dnd),
        ("offline", UserStatus::Offline),
        ("invisible", UserStatus::Invisible),
    ];
    for (value, variant) in known {
        let parsed: UserStatus = serde_json::from_value(json!(value)).unwrap();
        assert_eq!(parsed, variant, "value {value}");
        assert_eq!(serde_json::to_value(&variant).unwrap(), json!(value));
        assert_eq!(variant.as_str(), value);
        assert_eq!(UserStatus::from(value), variant);
    }
    let unknown: UserStatus = serde_json::from_value(json!("streaming")).unwrap();
    assert_eq!(unknown, UserStatus::Unknown("streaming".to_owned()));
    assert_eq!(unknown.as_str(), "streaming");
    assert_eq!(serde_json::to_value(&unknown).unwrap(), json!("streaming"));
    assert!(serde_json::from_value::<UserStatus>(json!(1)).is_err());
}

proptest! {
    #[test]
    fn snowflake_string_roundtrip(id in any::<u64>()) {
        let snowflake = Snowflake(id);
        let text = snowflake.to_string();
        prop_assert_eq!(text.parse::<Snowflake>().unwrap(), snowflake);
        let json = serde_json::to_string(&snowflake).unwrap();
        prop_assert_eq!(&json, &format!("\"{id}\""));
        prop_assert_eq!(serde_json::from_str::<Snowflake>(&json).unwrap(), snowflake);
        // The timestamp is monotonic in the id and never panics.
        prop_assert!(snowflake.timestamp_millis() >= FLUXER_EPOCH);
        prop_assert_eq!(snowflake.timestamp().unix_millis(), snowflake.timestamp_millis() as i64);
    }

    #[test]
    fn permissions_string_roundtrip(bits in any::<u64>()) {
        let perms = Permissions::from_bits_retain(bits);
        let json = serde_json::to_string(&perms).unwrap();
        prop_assert_eq!(&json, &format!("\"{bits}\""));
        prop_assert_eq!(serde_json::from_str::<Permissions>(&json).unwrap().bits(), bits);
    }

    #[test]
    fn timestamp_millis_roundtrip(millis in 0i64..=4_102_444_800_000) {
        let ts = Timestamp::from_unix_millis(millis).unwrap();
        prop_assert_eq!(ts.unix_millis(), millis);
        let text = ts.to_string();
        prop_assert_eq!(text.parse::<Timestamp>().unwrap(), ts);
        let json = serde_json::to_string(&ts).unwrap();
        prop_assert_eq!(serde_json::from_str::<Timestamp>(&json).unwrap(), ts);
    }

    #[test]
    fn channel_type_u16_roundtrip(value in any::<u16>()) {
        let ty = ChannelType::from(value);
        prop_assert_eq!(u16::from(ty), value);
        let json = serde_json::to_string(&ty).unwrap();
        prop_assert_eq!(serde_json::from_str::<ChannelType>(&json).unwrap(), ty);
    }

    #[test]
    fn message_type_u16_roundtrip(value in any::<u16>()) {
        let ty = MessageType::from(value);
        prop_assert_eq!(u16::from(ty), value);
        let json = serde_json::to_string(&ty).unwrap();
        prop_assert_eq!(serde_json::from_str::<MessageType>(&json).unwrap(), ty);
    }
}

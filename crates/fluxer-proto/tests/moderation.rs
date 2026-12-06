//! Members, bans, member search, invite events and the error codes of server administration
//! (Server administration Task 3; spec §3.5, §3.9, §5), against the fixtures in
//! `fixtures/rest` and `fixtures/gateway`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use fluxer_proto::errors::{self, ApiErrorBody};
use fluxer_proto::gateway::{Envelope, GatewayEvent};
use fluxer_proto::models::{
    BanCreateRequest, GuildBan, JoinSourceType, MemberSearchRequest, MemberSearchResponse,
    MemberSearchResult, MemberSort, MemberUpdateRequest, SortOrder,
};
use fluxer_proto::{Snowflake, Timestamp};
use proptest::prelude::*;
use serde_json::{Value, json};

fn rest(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rest")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture")).expect("json")
}

fn dispatch(name: &str) -> GatewayEvent {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/gateway")
        .join(format!("{name}.json"));
    let envelope: Envelope =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture")).expect("json");
    let t = envelope.t.expect("a dispatch has t");
    GatewayEvent::from_dispatch(&t, envelope.d.unwrap_or(Value::Null)).expect("typed")
}

fn sf(id: u64) -> Snowflake {
    Snowflake(id)
}

fn ts(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

#[test]
fn member_update_nick_null_clears() {
    // `PATCH /guilds/{g}/members/{u}` (or `@me`) with `{nick}`; an empty field clears it with
    // `null` (spec §3.5, "empty clears").
    let bodies = [
        MemberUpdateRequest::nick("Ada"),
        MemberUpdateRequest::nick(""),
    ];
    assert_eq!(
        serde_json::to_value(bodies).unwrap(),
        rest("member_update_nick.json")
    );
    assert_eq!(
        serde_json::to_value(MemberUpdateRequest::nick("   ")).unwrap(),
        json!({"nick": null})
    );
    // Absent and `null` are different requests: absent leaves the nickname alone.
    assert_eq!(
        serde_json::to_value(MemberUpdateRequest::default()).unwrap(),
        json!({})
    );
    let read: Vec<MemberUpdateRequest> =
        serde_json::from_value(rest("member_update_nick.json")).unwrap();
    assert_eq!(read[0].nick, Some(Some("Ada".to_owned())));
    assert_eq!(read[1].nick, Some(None));
    let absent: MemberUpdateRequest = serde_json::from_value(json!({})).unwrap();
    assert_eq!(absent.nick, None);
    // Roles: the whole list.
    assert_eq!(
        serde_json::to_value(MemberUpdateRequest::roles(vec![sf(7), sf(8)])).unwrap(),
        json!({"roles": ["7", "8"]})
    );
    assert_eq!(MemberUpdateRequest::NICK_MAX, 32);
}

#[test]
fn timeout_and_remove_timeout_bodies() {
    // `GuildMemberCommands.ts` `timeoutPatch`: the reason travels only when there is one.
    let bodies = [
        MemberUpdateRequest::timeout(
            ts("2026-11-15T13:00:00.000Z"),
            Some("Flooding #general".to_owned()),
        ),
        MemberUpdateRequest::timeout(ts("2026-11-15T12:01:00Z"), Some(String::new())),
        MemberUpdateRequest::remove_timeout(),
    ];
    assert_eq!(
        serde_json::to_value(bodies).unwrap(),
        rest("member_update_timeout.json")
    );
    let read: Vec<MemberUpdateRequest> =
        serde_json::from_value(rest("member_update_timeout.json")).unwrap();
    assert_eq!(
        read[0].communication_disabled_until,
        Some(Some(ts("2026-11-15T13:00:00.000Z")))
    );
    assert_eq!(read[0].timeout_reason.as_deref(), Some("Flooding #general"));
    assert_eq!(read[2].communication_disabled_until, Some(None));
    assert_eq!(MemberUpdateRequest::TIMEOUT_REASON_MAX, 512);
    assert_eq!(MemberUpdateRequest::TIMEOUT_MAX_SECONDS, 365 * 24 * 3600);
}

#[test]
fn ban_body_as_the_original() {
    // `GuildCommands.ts` `banMemberRequest`: `delete_message_seconds` and `reason` (null when
    // empty) always, `ban_duration_seconds` 0 for permanent.
    let body = BanCreateRequest {
        delete_message_seconds: 86_400,
        reason: None,
        ban_duration_seconds: 0,
    };
    assert_eq!(
        serde_json::to_value(&body).unwrap(),
        rest("ban_create.json")
    );
    assert_eq!(
        serde_json::to_value(BanCreateRequest {
            delete_message_seconds: 0,
            reason: Some("Scam links".to_owned()),
            ban_duration_seconds: 3600,
        })
        .unwrap(),
        json!({"delete_message_seconds": 0, "reason": "Scam links", "ban_duration_seconds": 3600})
    );
    let read: BanCreateRequest = serde_json::from_value(rest("ban_create.json")).unwrap();
    assert_eq!(read, body);
    assert_eq!(BanCreateRequest::MAX_DELETE_MESSAGE_SECONDS, 604_800);
    assert_eq!(BanCreateRequest::MIN_TEMP_BAN_SECONDS, 60);
    assert_eq!(BanCreateRequest::MAX_TEMP_BAN_SECONDS, 63_072_000);
    assert_eq!(BanCreateRequest::REASON_MAX, 512);
}

#[test]
fn bans_parse_with_and_without_expiry() {
    let bans: Vec<GuildBan> = serde_json::from_value(rest("bans.json")).unwrap();
    assert_eq!(bans.len(), 2);
    assert_eq!(bans[0].user.id, sf(1_554_240_000_000_000_004));
    assert_eq!(bans[0].reason.as_deref(), Some("Posting scam links"));
    assert_eq!(bans[0].moderator_id, sf(1_554_240_000_000_000_001));
    assert_eq!(bans[0].banned_at, ts("2026-11-14T09:30:00.000Z"));
    assert_eq!(bans[0].expires_at, None);
    assert_eq!(bans[1].reason, None);
    assert_eq!(bans[1].expires_at, Some(ts("2026-11-16T10:00:00.000Z")));
    // Absent and null mean the same.
    let mut sparse = rest("bans.json")[0].clone();
    let object = sparse.as_object_mut().unwrap();
    object.remove("reason");
    object.remove("expires_at");
    let ban: GuildBan = serde_json::from_value(sparse).unwrap();
    assert_eq!((ban.reason, ban.expires_at), (None, None));
    // The list is read leniently: an entry that does not parse costs only itself.
    let mut noisy = rest("bans.json");
    noisy.as_array_mut().unwrap().push(json!({"user": 3}));
    let list = GuildBan::list_from_value(noisy);
    assert_eq!(list.len(), 2);
    assert!(GuildBan::list_from_value(json!({"not": "a list"})).is_empty());
}

#[test]
fn member_search_request_only_set_fields() {
    // `SearchApi.ts` `buildMemberSearchParams`: limit, offset, sort always; the filters only
    // when set.
    let plain = MemberSearchRequest::default();
    assert_eq!(
        serde_json::to_value(&plain).unwrap(),
        json!({"limit": 25, "offset": 0, "sort_by": "joinedAt", "sort_order": "desc"})
    );
    let filtered = MemberSearchRequest {
        query: Some("ada".to_owned()),
        limit: 25,
        offset: 25,
        role_ids: vec![sf(1_533_504_967_690_694_662)],
        joined_at_gte: Some(1_763_078_400),
        joined_at_lte: Some(1_763_164_800),
        sort_by: MemberSort::JoinedAt,
        sort_order: SortOrder::Desc,
        ..MemberSearchRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&filtered).unwrap(),
        rest("member_search_request.json")
    );
    let read: MemberSearchRequest =
        serde_json::from_value(rest("member_search_request.json")).unwrap();
    assert_eq!(read, filtered);
    // Oldest first, relevance, and the filters the original also sends.
    let other = MemberSearchRequest {
        sort_by: MemberSort::Relevance,
        sort_order: SortOrder::Asc,
        user_created_at_gte: Some(1),
        user_created_at_lte: Some(2),
        join_source_type: vec![JoinSourceType::InstantInvite],
        source_invite_code: vec!["Xk3mQ9aB".to_owned()],
        ..MemberSearchRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&other).unwrap(),
        json!({
            "limit": 25, "offset": 0, "sort_by": "relevance", "sort_order": "asc",
            "user_created_at_gte": 1, "user_created_at_lte": 2,
            "join_source_type": [1], "source_invite_code": ["Xk3mQ9aB"]
        })
    );
    assert_eq!(MemberSearchRequest::QUERY_MAX, 100);
    assert_eq!(MemberSearchRequest::ROLE_IDS_MAX, 10);
}

#[test]
fn member_search_response_and_indexing() {
    let page: MemberSearchResponse =
        serde_json::from_value(rest("member_search_response.json")).unwrap();
    assert_eq!(page.guild_id, sf(1_533_494_601_170_563_073));
    assert_eq!(page.members.len(), 3);
    assert_eq!(page.page_result_count, 3);
    assert_eq!(page.total_result_count, 28);
    assert!(!page.indexing);
    let charlie = &page.members[0];
    assert_eq!(charlie.user_id, sf(1_554_240_000_000_000_001));
    assert_eq!(charlie.global_name.as_deref(), Some("Charlie"));
    assert_eq!(charlie.nickname, None);
    assert_eq!(charlie.role_ids, vec![sf(1_533_504_967_690_694_662)]);
    assert_eq!(charlie.joined_at, 1_762_000_000);
    assert_eq!(
        charlie.supplemental.join_source_type,
        Some(JoinSourceType::Creator)
    );
    // "Joined Fluxer" is the user id's creation time.
    assert_eq!(charlie.user_created_at(), charlie.user_id.timestamp());
    let ada = &page.members[1];
    assert_eq!(ada.nickname.as_deref(), Some("Ada L."));
    assert_eq!(
        ada.supplemental.join_source_type,
        Some(JoinSourceType::InstantInvite)
    );
    assert_eq!(
        ada.supplemental.source_invite_code.as_deref(),
        Some("Xk3mQ9aB")
    );
    assert_eq!(
        ada.supplemental.inviter_id,
        Some(sf(1_554_240_000_000_000_001))
    );
    assert!(page.members[2].is_bot);
    assert_eq!(page.members[2].supplemental.join_source_type, None);

    let indexing: MemberSearchResponse =
        serde_json::from_value(rest("member_search_indexing.json")).unwrap();
    assert!(indexing.indexing);
    assert!(indexing.members.is_empty());

    // A member that does not parse costs only itself; a fractional join time is truncated.
    let mut noisy = rest("member_search_response.json");
    noisy["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"user_id": []}));
    noisy["members"][0]["joined_at"] = json!(1_762_000_000.75);
    let page: MemberSearchResponse = serde_json::from_value(noisy).unwrap();
    assert_eq!(page.members.len(), 3);
    assert_eq!(page.members[0].joined_at, 1_762_000_000);
}

#[test]
fn unknown_join_source_kept() {
    let mut member = rest("member_search_response.json")["members"][1].clone();
    member["supplemental"]["join_source_type"] = json!(9);
    let read: MemberSearchResult = serde_json::from_value(member).unwrap();
    assert_eq!(
        read.supplemental.join_source_type,
        Some(JoinSourceType::Unknown(9))
    );
    assert_eq!(
        serde_json::to_value(&read).unwrap()["supplemental"]["join_source_type"],
        json!(9)
    );
    for (wire, known) in [
        (0, JoinSourceType::Creator),
        (1, JoinSourceType::InstantInvite),
        (2, JoinSourceType::VanityUrl),
        (3, JoinSourceType::BotInvite),
        (4, JoinSourceType::AdminForceAdd),
        (6, JoinSourceType::Discovery),
    ] {
        assert_eq!(JoinSourceType::from(wire), known);
        assert_eq!(i32::from(known), wire);
    }
    // A value that is not a number reads as "not known", not as an error.
    let mut garbage = rest("member_search_response.json")["members"][1].clone();
    garbage["supplemental"]["join_source_type"] = json!("vanity");
    let read: MemberSearchResult = serde_json::from_value(garbage).unwrap();
    assert_eq!(read.supplemental.join_source_type, None);
}

#[test]
fn ban_and_invite_events_parse() {
    let GatewayEvent::GuildBanAdd { guild_id, user } = dispatch("guild_ban_add") else {
        panic!("GUILD_BAN_ADD")
    };
    assert_eq!(guild_id, sf(1_533_494_601_170_563_073));
    assert_eq!(user.id(), sf(1_554_240_000_000_000_004));
    let GatewayEvent::GuildBanRemove { guild_id, user } = dispatch("guild_ban_remove") else {
        panic!("GUILD_BAN_REMOVE")
    };
    assert_eq!(guild_id, sf(1_533_494_601_170_563_073));
    assert_eq!(user.id(), sf(1_554_240_000_000_000_004));
    let GatewayEvent::InviteCreate(invite) = dispatch("invite_create") else {
        panic!("INVITE_CREATE")
    };
    assert_eq!(invite.invite.code, "Xk3mQ9aB");
    assert_eq!(invite.max_age, Some(604_800));
    let GatewayEvent::InviteDelete {
        code,
        channel_id,
        guild_id,
    } = dispatch("invite_delete")
    else {
        panic!("INVITE_DELETE")
    };
    assert_eq!(code, "Xk3mQ9aB");
    assert_eq!(channel_id, Some(sf(1_533_494_601_355_112_451)));
    assert_eq!(guild_id, Some(sf(1_533_494_601_170_563_073)));
    // `InviteService.ts` `dispatchInviteDelete` leaves the ids out when the invite has none.
    let GatewayEvent::InviteDelete {
        channel_id,
        guild_id,
        ..
    } = GatewayEvent::from_dispatch("INVITE_DELETE", json!({"code": "a"})).unwrap()
    else {
        panic!("INVITE_DELETE")
    };
    assert_eq!((channel_id, guild_id), (None, None));
    // None of the four is untyped any more.
    for name in [
        "GUILD_BAN_ADD",
        "GUILD_BAN_REMOVE",
        "INVITE_CREATE",
        "INVITE_DELETE",
    ] {
        assert!(fluxer_proto::gateway::TYPED_DISPATCH_NAMES.contains(&name));
        assert!(!fluxer_proto::gateway::UNTYPED_IN_FOUNDATION.contains(&name));
    }
}

#[test]
fn error_codes_match_server() {
    let spec: Value = serde_json::from_str(
        &std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("spec/openapi.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let known: BTreeSet<&str> = spec["components"]["schemas"]["APIErrorCode"]["enum"]
        .as_array()
        .expect("APIErrorCode enum")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    // `C/ApiErrorCodes.ts`.
    for code in [
        errors::SUDO_MODE_REQUIRED,
        errors::SUDO_SECOND_FACTOR_REQUIRED,
        errors::TWO_FACTOR_REQUIRED,
        errors::MISSING_PERMISSIONS,
        errors::RESOURCE_LOCKED,
        errors::MAX_GUILD_ROLES,
        errors::MAX_GUILD_CHANNELS,
        errors::MAX_CATEGORY_CHANNELS,
        errors::UNKNOWN_ROLE,
        errors::UNKNOWN_MEMBER,
        errors::INVALID_FORM_BODY,
    ] {
        assert!(known.contains(code), "{code} is not an APIErrorCode");
        assert!(errors::API_ERROR_CODES.contains(&code), "{code} not listed");
    }
    // `C/ValidationErrorCodes.ts`: nested in `INVALID_FORM_BODY`, never a top-level code.
    for (code, name) in [
        (errors::validation::USER_IS_NOT_BANNED, "USER_IS_NOT_BANNED"),
        (
            errors::validation::GUILD_FEATURE_NOT_TOGGLEABLE,
            "GUILD_FEATURE_NOT_TOGGLEABLE",
        ),
        (
            errors::validation::CANNOT_REORDER_EVERYONE_ROLE,
            "CANNOT_REORDER_EVERYONE_ROLE",
        ),
        (
            errors::validation::TIMEOUT_CANNOT_EXCEED_365_DAYS,
            "TIMEOUT_CANNOT_EXCEED_365_DAYS",
        ),
        (
            errors::validation::MUST_ENABLE_2FA_BEFORE_REQUIRING_FOR_MODS,
            "MUST_ENABLE_2FA_BEFORE_REQUIRING_FOR_MODS",
        ),
        (errors::validation::INVALID_PASSWORD, "INVALID_PASSWORD"),
        (errors::validation::INVALID_MFA_CODE, "INVALID_MFA_CODE"),
    ] {
        assert_eq!(code, name);
        assert!(!known.contains(code), "{code} is an APIErrorCode");
    }
    let required: ApiErrorBody = serde_json::from_value(rest("error_sudo_required.json")).unwrap();
    assert_eq!(required.code, errors::SUDO_MODE_REQUIRED);
    assert!(!required.is_sudo_verification_failure());
}

#[test]
fn invalid_form_body_field_paths() {
    // `RestTransport.ts` `isSudoVerificationFailure`: an `INVALID_FORM_BODY` naming a
    // verification field.
    let wrong: ApiErrorBody = serde_json::from_value(rest("error_sudo_invalid.json")).unwrap();
    assert_eq!(
        wrong.field_errors(),
        vec![(
            "password",
            "Check your email and password. If you usually sign in with an email code, use \
             Forgot password to set a password, or update the app."
        )]
    );
    assert!(wrong.has_code(errors::validation::INVALID_PASSWORD));
    assert!(wrong.is_sudo_verification_failure());
    let code: ApiErrorBody = serde_json::from_value(json!({
        "code": "INVALID_FORM_BODY",
        "message": "Invalid form body.",
        "errors": [{"path": "mfa_code", "code": "INVALID_MFA_CODE", "message": "Invalid code."}]
    }))
    .unwrap();
    assert!(code.is_sudo_verification_failure());
    assert_eq!(code.field_errors(), vec![("mfa_code", "Invalid code.")]);
    // Another field, or another code, is not a verification failure.
    let other: ApiErrorBody = serde_json::from_value(json!({
        "code": "INVALID_FORM_BODY",
        "message": "Invalid form body.",
        "errors": [
            {"path": "user_id", "code": "USER_IS_NOT_BANNED", "message": "This user isn't banned."},
            {"path": "nick", "message": "Too long."}
        ]
    }))
    .unwrap();
    assert!(!other.is_sudo_verification_failure());
    assert!(other.has_code(errors::validation::USER_IS_NOT_BANNED));
    assert_eq!(
        other.field_errors(),
        vec![
            ("user_id", "This user isn't banned."),
            ("nick", "Too long.")
        ]
    );
    let not_form: ApiErrorBody = serde_json::from_value(json!({
        "code": "MISSING_PERMISSIONS", "message": "m",
        "errors": [{"path": "password", "message": "x"}]
    }))
    .unwrap();
    assert!(!not_form.is_sudo_verification_failure());
    assert_eq!(
        errors::SUDO_VERIFICATION_FIELDS,
        [
            "password",
            "mfa_method",
            "mfa_code",
            "webauthn_response",
            "webauthn_challenge"
        ]
    );
}

fn arbitrary_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(|n| json!(n)),
        any::<f64>().prop_map(|n| json!(n)),
        "[a-z0-9:]{0,24}".prop_map(Value::String),
        Just(json!("2026-11-15T10:00:00.000Z")),
        Just(json!("1554240000000000004")),
    ];
    leaf.prop_recursive(4, 48, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            prop::collection::btree_map(
                prop_oneof![
                    Just("user".to_owned()),
                    Just("id".to_owned()),
                    Just("reason".to_owned()),
                    Just("moderator_id".to_owned()),
                    Just("banned_at".to_owned()),
                    Just("expires_at".to_owned()),
                    Just("guild_id".to_owned()),
                    Just("members".to_owned()),
                    Just("user_id".to_owned()),
                    Just("username".to_owned()),
                    Just("role_ids".to_owned()),
                    Just("joined_at".to_owned()),
                    Just("supplemental".to_owned()),
                    Just("join_source_type".to_owned()),
                    Just("indexing".to_owned()),
                    Just("page_result_count".to_owned()),
                    "[a-z_]{1,12}",
                ],
                inner,
                0..6
            )
            .prop_map(|map| Value::Object(map.into_iter().collect())),
        ]
    })
}

proptest! {
    #[test]
    fn arbitrary_ban_json_never_panics(value in arbitrary_json()) {
        let _ = serde_json::from_value::<GuildBan>(value.clone());
        let _ = GuildBan::list_from_value(value.clone());
        let _ = serde_json::from_value::<BanCreateRequest>(value.clone());
        let _ = serde_json::from_value::<MemberUpdateRequest>(value.clone());
        let _ = GatewayEvent::from_dispatch("GUILD_BAN_ADD", value.clone());
        let _ = GatewayEvent::from_dispatch("GUILD_BAN_REMOVE", value.clone());
        let _ = GatewayEvent::from_dispatch("INVITE_CREATE", value.clone());
        let _ = GatewayEvent::from_dispatch("INVITE_DELETE", value.clone());
        let _ = serde_json::from_value::<ApiErrorBody>(value);
    }

    #[test]
    fn arbitrary_member_search_json_never_panics(value in arbitrary_json()) {
        let _ = serde_json::from_value::<MemberSearchResponse>(value.clone());
        let _ = serde_json::from_value::<MemberSearchResult>(value.clone());
        let _ = serde_json::from_value::<MemberSearchRequest>(value.clone());
        // Under a real response envelope, every member shape still parses or drops.
        let wrapped = json!({
            "guild_id": "1", "members": [value], "page_result_count": 1,
            "total_result_count": 1, "indexing": false
        });
        let page = serde_json::from_value::<MemberSearchResponse>(wrapped);
        prop_assert!(page.is_ok());
    }
}

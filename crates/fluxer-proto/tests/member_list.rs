//! The member list subscription (op 14) and `GUILD_MEMBER_LIST_UPDATE`, against
//! `fixtures/gateway/guild_member_list_update.json` and the shapes of the fork's server
//! (`guild_member_list_read.erl`, `guild_member_list_connected.erl`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use fluxer_proto::gateway::{
    Envelope, GatewayEvent, GuildMemberListUpdate, GuildSubscription, LazyRequest,
    MemberListGroupId, MemberListItem, MemberListOp, MemberListRange, Opcode,
};
use fluxer_proto::{Snowflake, UserStatus};
use serde_json::{Value, json};

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);

fn fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/gateway/guild_member_list_update.json");
    let text = std::fs::read_to_string(&path).expect("the fixture");
    serde_json::from_str(&text).expect("JSON")
}

fn update(d: Value) -> GuildMemberListUpdate {
    match GatewayEvent::from_dispatch("GUILD_MEMBER_LIST_UPDATE", d) {
        Ok(GatewayEvent::GuildMemberListUpdate(update)) => *update,
        other => panic!("not a member list update: {other:?}"),
    }
}

fn sync_items(update: &GuildMemberListUpdate) -> &[MemberListItem] {
    match update.ops.as_slice() {
        [MemberListOp::Sync { items, .. }] => items,
        ops => panic!("expected one SYNC: {ops:?}"),
    }
}

#[test]
fn the_fixture_is_a_typed_member_list_update() {
    let frame = fixture();
    let update = update(frame["d"].clone());
    assert_eq!(update.guild_id, GUILD);
    assert_eq!(update.channel(), Some(GENERAL));
    assert_eq!((update.member_count, update.online_count), (3, 2));
    let groups: Vec<_> = update
        .groups
        .iter()
        .map(|group| (group.kind(), group.count))
        .collect();
    assert_eq!(
        groups,
        [
            (MemberListGroupId::Role(MODERATORS), 1),
            (MemberListGroupId::Online, 1),
            (MemberListGroupId::Offline, 1),
        ]
    );
    let MemberListOp::Sync { range, .. } = &update.ops[0] else {
        panic!("SYNC")
    };
    assert_eq!(*range, MemberListRange(0, 99));

    let rows: Vec<String> = sync_items(&update)
        .iter()
        .map(|item| match item {
            MemberListItem::Group(group) => format!("group {}", group.id),
            MemberListItem::Member(member) => {
                let presence = member.presence.as_ref().expect("a presence");
                format!(
                    "{} {:?} full={} presence_user={}",
                    member.member.user.id(),
                    presence.status,
                    member.member.user.full().is_some(),
                    presence.user.is_some(),
                )
            }
            MemberListItem::Unreadable => "unreadable".to_owned(),
        })
        .collect();
    assert_eq!(
        rows,
        [
            "group 1554245932155928576",
            "1554240000000000001 Online full=true presence_user=true",
            "group online",
            "1554240000000000002 Idle full=true presence_user=true",
            "group offline",
            // The server's offline presence has no user.
            "1554240000000000003 Offline full=true presence_user=false",
        ]
    );
}

#[test]
fn a_bad_item_keeps_its_row_and_the_rest_of_the_list() {
    let mut d = fixture()["d"].clone();
    let items = d["ops"][0]["items"].as_array_mut().expect("items");
    items[1]["member"]["joined_at"] = json!("not a date");
    items[3] = json!(42);
    items[5]["member"]["presence"] = json!("busy");
    let update = update(d);
    let items = sync_items(&update);
    assert_eq!(items.len(), 6, "every row keeps its place");
    assert_eq!(items[1], MemberListItem::Unreadable);
    assert_eq!(items[3], MemberListItem::Unreadable);
    let MemberListItem::Member(relay) = &items[5] else {
        panic!("relay's row")
    };
    assert_eq!(
        relay.presence, None,
        "an unreadable presence is dropped alone"
    );
}

#[test]
fn unknown_ops_and_bad_groups_cost_only_themselves() {
    let mut d = fixture()["d"].clone();
    d["ops"].as_array_mut().expect("ops").extend([
        json!({"op": "INVALIDATE", "range": [0, 99]}),
        json!({"op": "SYNC"}),
    ]);
    d["groups"].as_array_mut().expect("groups").push(json!(7));
    d["member_count"] = Value::Null;
    let update = update(d);
    assert_eq!(update.groups.len(), 3);
    assert_eq!(update.ops.len(), 2, "the SYNC without items is dropped");
    assert_eq!(update.ops[1], MemberListOp::Unknown);
    assert_eq!(update.member_count, 0);
}

#[test]
fn a_list_without_channel_id_takes_the_list_id() {
    let mut d = fixture()["d"].clone();
    d.as_object_mut().expect("object").remove("channel_id");
    assert_eq!(update(d.clone()).channel(), Some(GENERAL));
    d["id"] = json!("0");
    assert_eq!(
        update(d).channel(),
        None,
        "the guild-wide list has no channel"
    );
}

#[test]
fn lazy_request_is_op_14_with_only_the_options_set() {
    let request = LazyRequest::guild(
        GUILD,
        GuildSubscription {
            active: Some(true),
            sync: Some(true),
            member_list_channels: Some(BTreeMap::from([(
                GENERAL,
                vec![MemberListRange::window(0), MemberListRange::window(1)],
            )])),
            ..GuildSubscription::default()
        },
    );
    let frame = request.into_envelope();
    assert_eq!(frame.op, Opcode::LazyRequest);
    assert_eq!(
        serde_json::to_value(&frame).expect("JSON"),
        json!({"op": 14, "d": {"subscriptions": {"1554245914976059392": {
            "active": true,
            "sync": true,
            "member_list_channels": {"1554245923565993984": [[0, 99], [100, 199]]},
        }}}})
    );
    let back: Envelope =
        serde_json::from_value(serde_json::to_value(&frame).expect("JSON")).expect("an envelope");
    let back: LazyRequest = serde_json::from_value(back.d.expect("d")).expect("a request");
    assert_eq!(back, request);
}

#[test]
fn range_validity_follows_the_web_app() {
    assert!(MemberListRange(0, 99).is_valid());
    assert!(MemberListRange(5, 5).is_valid());
    assert!(!MemberListRange(0, 100).is_valid());
    assert!(!MemberListRange(10, 9).is_valid());
    assert!(!MemberListRange(100_000, 100_001).is_valid());
    assert_eq!(MemberListRange::window(9), MemberListRange(900, 999));
}

#[test]
fn guild_sync_is_a_guild_snapshot() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/gateway/guild_create.json");
    let frame: Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("JSON");
    match GatewayEvent::from_dispatch("GUILD_SYNC", frame["d"].clone()) {
        Ok(GatewayEvent::GuildSync(guild)) => assert!(guild.properties.is_some()),
        other => panic!("not a guild sync: {other:?}"),
    }
}

#[test]
fn user_status_of_a_presence_without_status_is_offline() {
    let mut d = fixture()["d"].clone();
    d["ops"][0]["items"][3]["member"]["presence"] = json!({});
    let update = update(d);
    let MemberListItem::Member(ada) = &sync_items(&update)[3] else {
        panic!("ada's row")
    };
    assert_eq!(
        ada.presence.as_ref().map(|presence| &presence.status),
        Some(&UserStatus::Offline)
    );
}

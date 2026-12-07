//! A new avatar shows at once (#1103): after a `GUILD_MEMBER_UPDATE` the member list row and
//! the rows of messages written before it draw the avatar the user store now holds, not the
//! copy of the user the member list or the message brought. The member's own avatar for the
//! community still wins.

use flaxative_core::{App, Avatar, CoreEvent};
use flaxative_ui::screens::main::{self, MemberModel, messages};
use fluxer_proto::{GatewayEvent, Snowflake};
use serde_json::{Value, json};

mod common;
use common::{ADA, GENERAL, GUILD, app_with_history, message};

const OLD: &str = "2b7c9e1f0a3d4c56";
const NEW: &str = "5ad1c0de";

fn ada(avatar: &str) -> Value {
    json!({
        "id": ADA.to_string(),
        "username": "ada",
        "discriminator": "0000",
        "global_name": "Ada",
        "avatar": avatar,
        "bot": false,
        "system": false,
        "flags": 0,
    })
}

fn ada_member(avatar: &str, member_avatar: Option<&str>) -> Value {
    json!({
        "user": ada(avatar),
        "nick": "ada",
        "avatar": member_avatar,
        "roles": [],
        "joined_at": "2026-10-02T18:04:11.000Z",
        "mute": false,
        "deaf": false,
    })
}

/// `#general`'s member list, with ada (wearing `OLD`) online: the copy of her the list keeps.
fn list(app: &mut App) {
    let mut row = ada_member(OLD, None);
    row["presence"] = json!({
        "user": ada(OLD),
        "status": "online",
        "activities": [],
    });
    let group = json!({"id": "online", "count": 1});
    let d = json!({
        "guild_id": GUILD.to_string(),
        "id": GENERAL.to_string(),
        "channel_id": GENERAL.to_string(),
        "member_count": 1,
        "online_count": 1,
        "groups": [group],
        "ops": [{"op": "SYNC", "range": [0, 99], "items": [
            {"group": group},
            {"member": row},
        ]}],
    });
    let event = GatewayEvent::from_dispatch("GUILD_MEMBER_LIST_UPDATE", d).expect("a list");
    app.apply(CoreEvent::Gateway(event));
}

fn member_update(app: &mut App, avatar: &str, member_avatar: Option<&str>) {
    let mut d = ada_member(avatar, member_avatar);
    d["guild_id"] = json!(GUILD.to_string());
    let event = GatewayEvent::from_dispatch("GUILD_MEMBER_UPDATE", d).expect("a member");
    app.apply(CoreEvent::Gateway(event));
}

fn member_row(app: &App) -> MemberModel {
    main::model(app)
        .members
        .expect("the member list")
        .groups()
        .into_iter()
        .flat_map(|group| group.members)
        .find(|member| member.user_id == Snowflake(ADA))
        .expect("ada's row")
}

fn message_avatars(app: &App) -> Vec<Avatar> {
    messages::model(app, &messages::State::default())
        .rows
        .into_iter()
        .map(|row| row.avatar)
        .collect()
}

/// The image file name of `avatar`, or `None` for a default one.
fn file(avatar: &Avatar) -> Option<String> {
    match avatar {
        Avatar::Remote(image) => image.still.path_segments()?.next_back().map(str::to_owned),
        Avatar::Default(_) => None,
    }
}

fn app() -> App {
    let mut app = app_with_history(vec![message(
        1_554_250_000_000_000_001,
        ADA,
        "2026-10-20T10:00:00.000Z",
        "before the new look",
    )]);
    list(&mut app);
    app
}

#[test]
fn a_new_avatar_reaches_the_member_list_and_old_messages() {
    let mut app = app();
    assert_eq!(
        file(&member_row(&app).avatar).as_deref(),
        Some(&*format!("{OLD}.webp"))
    );

    member_update(&mut app, NEW, None);

    let new = format!("{NEW}.webp");
    assert_eq!(file(&member_row(&app).avatar).as_deref(), Some(&*new));
    let rows = message_avatars(&app);
    assert_eq!(rows.len(), 1);
    assert!(
        rows.iter()
            .all(|avatar| file(avatar).as_deref() == Some(&*new)),
        "{rows:?}"
    );
}

#[test]
fn the_members_own_avatar_still_wins() {
    let mut app = app();
    member_update(&mut app, NEW, Some("9e7b31aa"));

    let own = |avatar: &Avatar| {
        let Avatar::Remote(image) = avatar else {
            return false;
        };
        let url = image.still.as_str();
        url.contains("/guilds/") && url.contains("9e7b31aa")
    };
    assert!(
        own(&member_row(&app).avatar),
        "{:?}",
        member_row(&app).avatar
    );
    assert!(message_avatars(&app).iter().all(own));
}

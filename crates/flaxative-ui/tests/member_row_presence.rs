//! A member list row is drawn from the presence its own list entry carried (#1537): a friend
//! the friends path says is online, whom the community's list puts under "Offline", is drawn
//! there without the green dot, dimmed, with no custom status and no game. And the reverse: a row of an online section keeps its dot when the
//! friends path says offline.

use flaxative_core::{App, CoreEvent};
use flaxative_ui::Local;
use flaxative_ui::screens::main::member_list;
use flaxative_ui::screens::main::{self, MemberGroupModel, MemberModel};
use flaxative_ui::theme::Theme;
use fluxer_proto::{GatewayEvent, Snowflake, UserStatus};
use iced::Point;
use serde_json::{Value, json};

mod common;
mod headless;
use common::{ADA, CHARLIE, GENERAL, GUILD, app_with_history};
use headless::{Harness, pixel};

const RELAY: u64 = 1_554_240_000_000_000_003;
const MODERATORS: &str = "1554245932155928576";
/// The list's left padding and the row's: the avatar's left edge.
const AVATAR_X: f32 = 16.0;
/// The 32 px avatar's dot: its centre, 27 px from the avatar's top-left corner
/// (`STATUS_GEOMETRY`), and its 10 px diameter.
const DOT_CENTRE: f32 = 27.0;

fn user_of(id: u64, name: &str) -> Value {
    json!({
        "id": id.to_string(),
        "username": name,
        "discriminator": "0000",
        "global_name": null,
        "avatar": null,
        "bot": false,
        "system": false,
        "flags": 0,
    })
}

fn member(id: u64, name: &str, roles: Value, presence: Value) -> Value {
    json!({"member": {
        "user": user_of(id, name),
        "nick": null,
        "avatar": null,
        "roles": roles,
        "joined_at": "2026-10-02T18:04:11.000Z",
        "mute": false,
        "deaf": false,
        "presence": presence,
    }})
}

fn online(id: u64, name: &str, status: &str) -> Value {
    json!({
        "user": user_of(id, name),
        "status": status,
        "custom_status": {"text": "from the list"},
        "activities": [],
    })
}

fn offline() -> Value {
    json!({"status": "offline", "mobile": false, "afk": false})
}

/// `#general`'s list: charlie under "Moderators", ada under "Online" (`ada_online`) or under
/// "Offline", relay under "Offline".
fn list(app: &mut App, ada_online: bool) {
    let charlie = member(
        CHARLIE,
        "charlie",
        json!([MODERATORS]),
        online(CHARLIE, "charlie", "online"),
    );
    let relay = member(RELAY, "relay", json!([]), offline());
    let mut groups = vec![json!({"id": MODERATORS, "count": 1})];
    let mut items = vec![json!({"group": groups[0]}), charlie];
    if ada_online {
        let online_group = json!({"id": "online", "count": 1});
        let offline_group = json!({"id": "offline", "count": 1});
        groups.extend([online_group.clone(), offline_group.clone()]);
        items.extend([
            json!({"group": online_group}),
            member(ADA, "ada", json!([]), online(ADA, "ada", "online")),
            json!({"group": offline_group}),
            relay,
        ]);
    } else {
        let offline_group = json!({"id": "offline", "count": 2});
        groups.push(offline_group.clone());
        items.extend([
            json!({"group": offline_group}),
            member(ADA, "ada", json!([]), offline()),
            relay,
        ]);
    }
    let d = json!({
        "guild_id": GUILD.to_string(),
        "id": GENERAL.to_string(),
        "channel_id": GENERAL.to_string(),
        "member_count": 3,
        "online_count": 1 + u64::from(ada_online),
        "groups": groups,
        "ops": [{"op": "SYNC", "range": [0, 99], "items": items}],
    });
    let event = GatewayEvent::from_dispatch("GUILD_MEMBER_LIST_UPDATE", d).expect("a list");
    app.apply(CoreEvent::Gateway(event));
}

/// The friends path (a `PRESENCE_UPDATE` without a guild) says ada is `status`, with a custom
/// status and a game.
fn friends_path(app: &mut App, status: &str) {
    let d = json!({
        "user": user_of(ADA, "ada"),
        "status": status,
        "custom_status": {"text": "from the friends path"},
        "activities": [{"type": 0, "name": "Example Quest"}],
    });
    let event = GatewayEvent::from_dispatch("PRESENCE_UPDATE", d).expect("a presence");
    app.apply(CoreEvent::Gateway(event));
}

fn groups(app: &App) -> Vec<MemberGroupModel> {
    main::model(app).members.expect("the member list")
}

/// ada's row and the label of its group.
fn ada_row(app: &App) -> (String, MemberModel) {
    groups(app)
        .into_iter()
        .find_map(|group| {
            group
                .members
                .iter()
                .find(|member| member.user_id == Snowflake(ADA))
                .map(|member| (group.label.clone(), member.clone()))
        })
        .expect("ada's row")
}

/// The member list of `app` drawn alone at (0, 0), as RGBA rows.
fn draw(app: &App) -> Vec<u8> {
    let groups = groups(app);
    let local = Local::default();
    let mut harness = Harness::new();
    let frame = harness.frame(member_list::view(
        app,
        &groups,
        &local.media,
        &local.fonts,
        &local.member_list,
        Some(GUILD),
        Some(GENERAL),
    ));
    harness.draw(&frame, Point::new(800.0, 500.0), "member_row_presence")
}

/// The centre of ada's dot in the list drawn alone: a 32 px header before each group, 2 px
/// between everything, the row's 4 px padding and its avatar centred in it.
fn ada_dot(app: &App) -> (usize, usize) {
    let mut y = 0.0;
    for (index, group) in groups(app).iter().enumerate() {
        if index > 0 {
            y += 2.0;
        }
        y += 32.0;
        for member in &group.members {
            y += 2.0;
            let height = member_list::row_height(member);
            if member.user_id == Snowflake(ADA) {
                let avatar_top = y + (height - 32.0) / 2.0;
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                return (
                    (AVATAR_X + DOT_CENTRE) as usize,
                    (avatar_top + DOT_CENTRE) as usize,
                );
            }
            y += height;
        }
    }
    panic!("no row for ada");
}

fn is_green(pixel: [u8; 4]) -> bool {
    let [r, g, b, _] = Theme::DARK.colors().status_online.into_rgba8();
    pixel[..3]
        .iter()
        .zip([r, g, b])
        .all(|(actual, expected)| actual.abs_diff(expected) <= 8)
}

/// The report: "Offline — 2" holds ada, the friends path says she is online. Her row is
/// drawn offline (no dot, no custom status, no game).
#[test]
fn a_row_under_offline_is_drawn_offline_whatever_the_friends_path_says() {
    let mut app = app_with_history(Vec::new());
    list(&mut app, false);
    friends_path(&mut app, "online");

    let (label, row) = ada_row(&app);
    assert_eq!(label, "Offline");
    assert_eq!(row.status, UserStatus::Offline);
    assert_eq!(row.custom_status, None);
    assert_eq!(row.game, None);
    assert_eq!(member_list::activity_count(&groups(&app)), 0);

    let pixels = draw(&app);
    let (x, y) = ada_dot(&app);
    assert!(
        !is_green(pixel(&pixels, x, y)),
        "no green dot under \"Offline\": {:?}",
        pixel(&pixels, x, y)
    );
}

/// The reverse: the list has ada online, the friends path then says offline. The row keeps
/// its green dot and the list's custom status.
#[test]
fn a_row_of_an_online_section_keeps_its_dot() {
    let mut app = app_with_history(Vec::new());
    list(&mut app, true);
    friends_path(&mut app, "offline");

    let (label, row) = ada_row(&app);
    assert_eq!(label, "Online");
    assert_eq!(row.status, UserStatus::Online);
    assert_eq!(
        row.custom_status.and_then(|custom| custom.text),
        Some("from the list".to_owned())
    );
    assert_eq!(row.game, None, "the list's presence carries no game");

    let pixels = draw(&app);
    let (x, y) = ada_dot(&app);
    assert!(
        is_green(pixel(&pixels, x, y)),
        "the green dot: {:?}",
        pixel(&pixels, x, y)
    );
}

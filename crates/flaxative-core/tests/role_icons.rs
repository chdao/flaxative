//! Role icons next to names (#210): `GuildMember.getIconRole`, the highest of the member's
//! roles with an uploaded icon or an emoji, and the picture `RoleIcon.tsx` draws for it.

use flaxative_core::selectors::members::{RoleIconImage, member_role_icon};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::models::Role;
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);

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
    app
}

fn role(id: u64, position: i32, icon: Option<&str>, emoji: Option<&str>) -> Role {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "name": format!("role{id}"),
        "color": 0,
        "position": position,
        "permissions": "0",
        "icon": icon,
        "unicode_emoji": emoji,
    }))
    .expect("role")
}

#[test]
fn the_highest_role_with_an_icon_or_an_emoji() {
    let mut app = app();
    assert_eq!(
        member_role_icon(&app, GUILD, ME, 40),
        None,
        "no role has one"
    );
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    let roles = [
        role(1_554_260_000_000_000_001, 9, None, None),
        role(1_554_260_000_000_000_002, 5, Some("abc"), None),
        role(1_554_260_000_000_000_003, 7, None, Some(":tada:")),
        role(1_554_260_000_000_000_004, 20, Some("zzz"), None),
    ];
    for role in &roles[..3] {
        guild.roles.insert(role.id, role.clone());
    }
    // The member holds the first three; the fourth (highest) is not theirs.
    guild.roles.insert(roles[3].id, roles[3].clone());
    let member = guild.members.get_mut(&ME).expect("the user is a member");
    member.roles.extend(roles[..3].iter().map(|role| role.id));

    let icon = member_role_icon(&app, GUILD, ME, 40).expect("an icon");
    assert_eq!(
        icon.role_id, roles[2].id,
        "the emoji role is the highest with one"
    );
    match &icon.image {
        // `:tada:` → 🎉 (U+1F389) on the static CDN.
        RoleIconImage::Emoji(url) => assert!(url.as_str().contains("1f389"), "{url}"),
        RoleIconImage::Uploaded(url) => panic!("an emoji, not {url}"),
    }
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.roles.remove(&roles[2].id);
    let icon = member_role_icon(&app, GUILD, ME, 40).expect("an icon");
    assert_eq!(icon.role_id, roles[1].id);
    assert!(
        matches!(&icon.image, RoleIconImage::Uploaded(url) if url.as_str().contains("/role-icons/")),
        "{icon:?}"
    );
}

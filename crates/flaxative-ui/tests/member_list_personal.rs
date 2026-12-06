//! A member's own banner in the member list and the member menu (personal name banners client
//! plan, Task 9; spec §8.3, §8.4; Review Focus 5): the menu's wording for a member's own
//! banner, and no drawing change: a row wearing one is laid out exactly as a row wearing a
//! community banner with the same picture.
//!
//! Every store here is on a local instance (`127.0.0.1:4567`, its media on `127.0.0.2:4568`),
//! and no effect of these tests is carried out.

use flaxative_core::menus::MenuItemKind;
use flaxative_core::menus::user::{
    BLOCK_NAMEPLATE_HERE, BLOCK_PERSONAL_NAMEPLATE_HERE, RESET_MEMBER_COSMETICS, UserMenuContext,
    user as menu,
};
use flaxative_core::{App, UserAction};
use flaxative_ui::screens::main::menus::{self, cosmetics};
use fluxer_proto::{Permissions, Snowflake};
use serde_json::{Value, json};

mod common;
mod headless;
use common::personal::{ADA_BANNER, FORKED_FLAGS, app_from, personal_ready};
use common::{ADA, GUILD};

/// The Moderators role of the `dailyuse` READY's "Forked" (the user's).
const MODERATORS: &str = "1554245932155928576";
/// A community banner of another community, with the same picture hash as ada's own.
const COMMUNITY: (u64, &str) = (1_560_000_000_000_000_301, "a_ada0c0de");

/// The READY of `common::personal` with ada wearing `banner` in Forked (`personal` as the
/// server marks a member's own), the user's Moderators role with `MANAGE_GUILD` and
/// `MANAGE_NICKNAMES`.
fn ready_with_ada(banner: (u64, &str), personal: bool) -> Value {
    ready_with_ada_on(true, banner, personal)
}

/// [`ready_with_ada`] on a server that lists `personal_nameplates` in its READY when
/// `capable`, else not (the fork before this release, or a hostile server).
fn ready_with_ada_on(capable: bool, banner: (u64, &str), personal: bool) -> Value {
    let mut frame = personal_ready(capable, FORKED_FLAGS, &[]);
    let guild = frame["d"]["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"] == json!(GUILD.0.to_string()))
        .expect("Forked");
    for role in guild["roles"].as_array_mut().expect("roles") {
        if role["id"] == json!(MODERATORS) {
            let base: u64 = role["permissions"]
                .as_str()
                .and_then(|bits| bits.parse().ok())
                .expect("permissions");
            let extra = Permissions::MANAGE_GUILD | Permissions::MANAGE_NICKNAMES;
            role["permissions"] = json!((base | extra.bits()).to_string());
        }
    }
    for member in guild["members"].as_array_mut().expect("members") {
        if member["user"]["id"] == json!(ADA.to_string()) {
            let mut nameplate = json!({"id": banner.0.to_string(), "asset": banner.1});
            if personal {
                nameplate["personal"] = json!(true);
            }
            member["cosmetics"] = json!({"nameplate": nameplate, "name_font": null});
        }
    }
    frame
}

fn ada_app(banner: (u64, &str), personal: bool) -> App {
    app_from(&ready_with_ada(banner, personal))
}

fn labels(app: &App) -> Vec<String> {
    menu(
        app,
        UserMenuContext {
            user_id: Snowflake(ADA),
            guild_id: Some(GUILD),
            channel_id: None,
            message: None,
        },
    )
    .groups
    .iter()
    .flatten()
    .map(|item| item.label.clone())
    .collect()
}

/// The block row of ada's menu: its label and action.
fn block_row(app: &App) -> Option<(String, UserAction)> {
    menu(
        app,
        UserMenuContext {
            user_id: Snowflake(ADA),
            guild_id: Some(GUILD),
            channel_id: None,
            message: None,
        },
    )
    .groups
    .iter()
    .flatten()
    .find(|item| item.id.as_str() == "block-nameplate-here")
    .map(|item| match &item.kind {
        MenuItemKind::Action(action) => (item.label.clone(), action.clone()),
        other => panic!("not an action row: {other:?}"),
    })
}

#[test]
fn menu_wording_for_personal_ref() {
    assert_eq!(
        BLOCK_PERSONAL_NAMEPLATE_HERE,
        "Block this member's banner here"
    );
    assert_eq!(
        cosmetics::BLOCK_PERSONAL_CONFIRM_BODY,
        "Their own banner is blocked here, and so is any picture they upload in its place."
    );
    // ada wears her own banner: the member's wording, the same action and id.
    let app = ada_app(ADA_BANNER, true);
    let (label, action) = block_row(&app).expect("the block row");
    assert_eq!(label, BLOCK_PERSONAL_NAMEPLATE_HERE);
    let UserAction::BlockNameplateHere { guild, nameplate } = action.clone() else {
        panic!("not a block: {action:?}");
    };
    assert_eq!((guild, nameplate), (GUILD, Snowflake(ADA_BANNER.0)));
    assert!(
        !labels(&app)
            .iter()
            .any(|label| label == BLOCK_NAMEPLATE_HERE)
    );
    // "Reset banner and font" keeps its words (ada is the owner: no reset row on her).
    assert_eq!(RESET_MEMBER_COSMETICS, "Reset banner and font");
    // Its confirm says what a block of a member's own banner does.
    let mut state = menus::State::default();
    state.cosmetics_confirm = cosmetics::Asked::of(&action);
    let confirm = cosmetics::confirm_model(&state, &app).expect("the confirm");
    assert_eq!(confirm.title, BLOCK_PERSONAL_NAMEPLATE_HERE);
    assert_eq!(confirm.body, cosmetics::BLOCK_PERSONAL_CONFIRM_BODY);
    assert_eq!(confirm.primary, cosmetics::BLOCK_CONFIRM_BUTTON);

    // A community banner: today's wording, today's confirm.
    let app = ada_app(COMMUNITY, false);
    let (label, action) = block_row(&app).expect("the block row");
    assert_eq!(label, BLOCK_NAMEPLATE_HERE);
    let mut state = menus::State::default();
    state.cosmetics_confirm = cosmetics::Asked::of(&action);
    let confirm = cosmetics::confirm_model(&state, &app).expect("the confirm");
    assert_eq!(confirm.title, BLOCK_NAMEPLATE_HERE);
    assert_eq!(confirm.body, cosmetics::block_confirm_body(None));
}

/// Review finding (nit): a server without the capability that marks a member's banner
/// `personal` (a mixed deploy, a hostile server) gets today's wording and today's confirm.
#[test]
fn personal_mark_without_capability_reads_as_today() {
    let app = app_from(&ready_with_ada_on(false, ADA_BANNER, true));
    assert!(!app.session.personal_nameplates);
    let (label, action) = block_row(&app).expect("the block row");
    assert_eq!(label, BLOCK_NAMEPLATE_HERE);
    assert!(
        !labels(&app)
            .iter()
            .any(|label| label == BLOCK_PERSONAL_NAMEPLATE_HERE)
    );
    let mut state = menus::State::default();
    state.cosmetics_confirm = cosmetics::Asked::of(&action);
    let confirm = cosmetics::confirm_model(&state, &app).expect("the confirm");
    assert_eq!(confirm.title, BLOCK_NAMEPLATE_HERE);
    assert_eq!(confirm.body, cosmetics::block_confirm_body(None));
}

/// Review Focus 5: ada wearing her own banner and ada wearing a community banner with the same
/// picture hash: the same row model apart from the URL, the same size asked for, and every
/// text of the screen in the same place.
#[test]
fn personal_row_layout_equals_community_row_layout() {
    use flaxative_ui::screens::main::{self, media};
    let personal = ada_app(ADA_BANNER, true);
    let community = ada_app(COMMUNITY, false);
    let row = |app: &App| {
        main::model(app)
            .members
            .as_deref()
            .expect("the member list")
            .iter()
            .flat_map(|group| &group.members)
            .find(|member| member.user_id == Snowflake(ADA))
            .cloned()
            .expect("ada's row")
    };
    let (mine, theirs) = (row(&personal), row(&community));
    let banner = |row: &main::MemberModel| {
        row.cosmetics
            .as_ref()
            .and_then(|cosmetics| cosmetics.banner.clone())
            .expect("a banner")
    };
    let (mine_banner, their_banner) = (banner(&mine), banner(&theirs));
    // The same row, the same pictures but for their place.
    let path = |url: &url::Url| url.path().to_owned();
    let query = |url: &url::Url| url.query().map(str::to_owned);
    assert_ne!(path(&mine_banner.still), path(&their_banner.still));
    assert_eq!(query(&mine_banner.still), query(&their_banner.still));
    assert_eq!(
        mine_banner.animated.as_ref().map(query),
        their_banner.animated.as_ref().map(query)
    );
    assert_eq!(query(&mine_banner.still_1x), query(&their_banner.still_1x));
    let mut same = mine.clone();
    same.cosmetics = theirs.cosmetics.clone();
    assert_eq!(
        format!("{same:?}"),
        format!("{theirs:?}"),
        "nothing else differs"
    );
    // The member list asks for the same sizes.
    let wanted = |app: &App| {
        let local = flaxative_ui::Local::default();
        let model = main::model(app);
        media::banners_wanted(&model, app, &local)
            .iter()
            .map(query)
            .collect::<Vec<_>>()
    };
    assert_eq!(wanted(&personal), wanted(&community));
    {
        let placed = |app: &App| {
            let local = flaxative_ui::Local::default();
            let mut harness = headless::Harness::new();
            let mut frame = harness.frame(flaxative_ui::view(app, &local));
            harness.placed(&mut frame)
        };
        let (a, b) = (placed(&personal), placed(&community));
        assert!(!a.is_empty());
        assert_eq!(format!("{a:?}"), format!("{b:?}"), "the same layout");
    }
}

//! The member cosmetics selectors (Member cosmetics plan, Task 22; spec §5.8, §5.9): what a
//! member-list row draws, the banner and font pickers, the community "Banners" tab and its
//! blocked banners.
//!
//! Every instance here is a local one (the devserver's address, `127.0.0.1:4567`, with its
//! media host on a second local origin); `flaxative-core` sends nothing itself, and no effect of
//! these tests is carried out.

use std::sync::Arc;

use flaxative_core::media_urls::{cosmetic_font, nameplate_animated, nameplate_still};
use flaxative_core::selectors::cosmetics::{
    BANNER_REQUEST_SIZE, BANNER_REQUEST_SIZE_1X, BannerRow, FontOption, PickerSection, PickerTitle,
    RowCosmetics, banners_tab, blocked_banners, picker_banners, picker_fonts,
};
use flaxative_core::selectors::members::{MemberGroup, member_list};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::models::{CosmeticsCatalogue, FontFormat, NameFontRef, Nameplate, NameplateRef};
use fluxer_proto::{Endpoints, GatewayEvent, LoginResponse, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MEMBER_LIST_UPDATE: &str =
    include_str!("../../../fixtures/gateway/guild_member_list_update.json");
const CATALOGUE: &str = include_str!("../../../fixtures/cosmetics/catalogue.json");
const GUILD_NAMEPLATES: &str = include_str!("../../../fixtures/cosmetics/guild_nameplates.json");
const MEMBER_WITH_COSMETICS: &str =
    include_str!("../../../fixtures/cosmetics/member_with_cosmetics.json");

/// The `READY` guild, owned by the user and first in their rail.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The user (Charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The member of the cosmetics fixture (Maya), wearing Aurora and Cosmetics Sans.
const MAYA: Snowflake = Snowflake(1_533_771_692_336_222_210);
/// The instance banners and fonts of the catalogue fixture.
const AURORA: Snowflake = Snowflake(1_560_000_000_000_000_101);
const DUNES: Snowflake = Snowflake(1_560_000_000_000_000_102);
const COSMETICS_SANS: Snowflake = Snowflake(1_560_000_000_000_000_201);
const COSMETICS_SERIF: Snowflake = Snowflake(1_560_000_000_000_000_202);
/// The community banners of the guild list fixture.
const HARBOUR: Snowflake = Snowflake(1_560_000_000_000_000_301);
const FIREFLIES: Snowflake = Snowflake(1_560_000_000_000_000_302);

/// The devserver's first world.
fn instance() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The discovery document of the devserver's first world, its media on a second local
/// origin, with `features.member_cosmetics` as `cosmetics` says.
fn well_known(cosmetics: bool) -> WellKnown {
    let text = WELL_KNOWN
        .replace(
            "https://fluxer.forked.io/media",
            "http://127.0.0.2:4568/media",
        )
        .replace("wss://fluxer.forked.io", "ws://127.0.0.1:4567")
        .replace("https://fluxer.forked.io", "http://127.0.0.1:4567");
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(cosmetics);
    serde_json::from_value(document).expect("well_known document")
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// A community besides the `READY` guild: its id, its name, and whether the user owns it
/// (else they hold only `@everyone`, which has no `CREATE_EXPRESSIONS`).
struct Extra {
    id: Snowflake,
    name: &'static str,
    owned: bool,
}

const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_500);
const THIRD: Snowflake = Snowflake(1_554_245_914_976_059_501);
const FOURTH: Snowflake = Snowflake(1_554_245_914_976_059_502);

/// Three more communities, after `GUILD` in the rail in this order (by join date).
fn extras() -> Vec<Extra> {
    vec![
        Extra {
            id: SECOND,
            name: "Second",
            owned: false,
        },
        Extra {
            id: THIRD,
            name: "Third",
            owned: true,
        },
        Extra {
            id: FOURTH,
            name: "Fourth",
            owned: true,
        },
    ]
}

/// The `READY` fixture with the `extra` communities (copies of its first),
/// `gateway_features` listing `member_cosmetics` when `cosmetics`.
fn ready(cosmetics: bool, extra: &[Extra]) -> CoreEvent {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut d = frame["d"].clone();
    let features: &[&str] = if cosmetics {
        &["presence_activities", "member_cosmetics"]
    } else {
        &["presence_activities"]
    };
    d["gateway_features"] = json!(features);
    let template = d["guilds"][0].clone();
    let guilds = d["guilds"].as_array_mut().expect("guilds");
    for (n, community) in extra.iter().enumerate() {
        let id = community.id.0.to_string();
        let mut guild = template.clone();
        guild["id"] = json!(id);
        guild["properties"]["id"] = json!(id);
        guild["properties"]["name"] = json!(community.name);
        if !community.owned {
            guild["properties"]["owner_id"] = json!("1554240000000000002");
        }
        guild["members"] = json!([{"user": {"id": ME.0.to_string()}, "roles": [],
            "joined_at": "2026-10-02T18:04:11.000Z"}]);
        guild["channels"] = json!([]);
        guild["joined_at"] = json!(format!("2026-10-{:02}T12:00:00.000Z", n + 10));
        guilds.push(guild);
    }
    dispatch("READY", d)
}

/// A store logged in on an instance whose discovery and `READY` said `cosmetics`, with the
/// `extra` communities and the catalogue loaded.
fn app_with(cosmetics: bool, extra: &[Extra]) -> App {
    let mut app = App::new(CoreConfig::new(instance()));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(cosmetics))));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(app.session.user().is_some(), "logged in");
    app.apply(ready(cosmetics, extra));
    assert_eq!(app.cosmetics_supported(), cosmetics);
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    app
}

fn supported() -> App {
    app_with(true, &extras())
}

fn catalogue() -> CosmeticsCatalogue {
    serde_json::from_str(CATALOGUE).expect("catalogue fixture")
}

/// The community banners of the fixture, as `guild`'s own.
fn nameplates_of(guild: Snowflake) -> Vec<Nameplate> {
    let mut plates: Vec<Nameplate> =
        serde_json::from_str(GUILD_NAMEPLATES).expect("guild nameplates fixture");
    for plate in &mut plates {
        plate.guild_id = Some(guild);
    }
    plates
}

/// Opens the picker and answers each community's banner list with `lists` (an empty list
/// for a community not named).
fn load_lists(app: &mut App, lists: &[(Snowflake, Vec<Nameplate>)]) {
    app.apply(CoreEvent::User(UserAction::OpenCosmeticsPicker(GUILD)));
    for guild in [GUILD, SECOND, THIRD, FOURTH] {
        let nameplates = lists
            .iter()
            .find(|(id, _)| *id == guild)
            .map(|(_, plates)| plates.clone())
            .unwrap_or_default();
        app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
            guild_id: guild,
            nameplates,
        }));
    }
}

fn endpoints(app: &App) -> Endpoints {
    match &app.session.auth {
        Auth::LoggedIn { endpoints, .. } => endpoints.clone(),
        _ => panic!("logged in"),
    }
}

/// Maya joins `GUILD`, wearing the fixture's banner and font.
fn maya_joins(app: &mut App) {
    let mut member: Value = serde_json::from_str(MEMBER_WITH_COSMETICS).expect("member fixture");
    member["guild_id"] = json!(GUILD.0.to_string());
    app.apply(dispatch("GUILD_MEMBER_ADD", member));
}

/// The cosmetics of `user`'s row in `GUILD`'s member list.
fn row_of(groups: &[MemberGroup], user: Snowflake) -> Option<RowCosmetics> {
    groups
        .iter()
        .flat_map(MemberGroup::rows)
        .find(|(member, _, _)| member.user.id() == user)
        .map(|(_, _, cosmetics)| cosmetics.cloned())
        .expect("the user has a row")
}

/// The expected row of a member wearing the fixture's Aurora and Cosmetics Sans.
fn maya_row(app: &App) -> RowCosmetics {
    let endpoints = endpoints(app);
    let plate = NameplateRef {
        id: AURORA,
        asset: fluxer_proto::models::AssetHash::new("a_1f2e3d4c").expect("hash"),
        personal: false,
    };
    let font: NameFontRef = serde_json::from_value(json!({
        "id": COSMETICS_SANS.0.to_string(), "asset": "9a8b7c6d", "format": "ttf",
        "family": "Cosmetics Sans",
    }))
    .expect("font ref");
    RowCosmetics {
        banner: Some(flaxative_core::selectors::cosmetics::RowBanner {
            still: nameplate_still(&endpoints, &plate, BANNER_REQUEST_SIZE).expect("still"),
            animated: nameplate_animated(&endpoints, &plate, BANNER_REQUEST_SIZE),
            still_1x: nameplate_still(&endpoints, &plate, BANNER_REQUEST_SIZE_1X).expect("still"),
            animated_1x: nameplate_animated(&endpoints, &plate, BANNER_REQUEST_SIZE_1X),
        }),
        font: Some(flaxative_core::selectors::cosmetics::RowFont {
            family: "Cosmetics Sans".to_owned(),
            url: cosmetic_font(&endpoints, &font).expect("font url"),
            hash: "9a8b7c6d".to_owned(),
            format: FontFormat::Ttf,
        }),
        flag: None,
        preset: None,
    }
}

/// "Show member name styles", through its machine-local setting.
fn show_name_styles(app: &mut App, on: bool) {
    let (mut machine, _account) =
        flaxative_core::LocalSettings::new(uuid::Uuid::nil(), "status-token".to_owned()).split();
    machine.accessibility.show_member_name_styles = on;
    Arc::make_mut(&mut app.machine).settings = Some(machine);
}

/// The server's member list of `GUILD`, its second member (Ada) wearing the fixture's
/// cosmetics.
fn server_list_with_cosmetics(app: &mut App) {
    let frame: Value = serde_json::from_str(MEMBER_LIST_UPDATE).expect("member list fixture");
    let mut d = frame.get("d").cloned().unwrap_or(frame);
    // The list is kept only for the channel subscribed to: the one it lists.
    let channel: u64 = d["id"].as_str().expect("channel id").parse().expect("id");
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(Snowflake(
        channel,
    ))));
    let wearing: Value = serde_json::from_str(MEMBER_WITH_COSMETICS).expect("member fixture");
    let items = d["ops"][0]["items"].as_array_mut().expect("items");
    for item in items.iter_mut() {
        if item["member"]["user"]["id"] == json!("1554240000000000002") {
            item["member"]["cosmetics"] = wearing["cosmetics"].clone();
        }
    }
    app.apply(dispatch("GUILD_MEMBER_LIST_UPDATE", d));
}

const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

#[test]
fn row_cosmetics_from_member() {
    let mut app = supported();
    maya_joins(&mut app);
    let groups = member_list(&app, GUILD);
    for group in &groups {
        assert_eq!(group.cosmetics.len(), group.members.len(), "one per row");
    }
    let row = row_of(&groups, MAYA).expect("Maya's row carries her cosmetics");
    assert_eq!(row, maya_row(&app));
    let banner = row.banner.as_ref().expect("banner");
    assert_eq!(
        banner.still.as_str(),
        "http://127.0.0.2:4568/media/nameplates/1560000000000000101/1f2e3d4c.webp?size=640",
        "the still, from the media endpoint, at the stored width"
    );
    assert!(
        banner
            .animated
            .as_ref()
            .is_some_and(|url| url.as_str().contains("a_1f2e3d4c.webp")
                && url.as_str().contains("animated=true")),
        "an animated banner has its animation: {:?}",
        banner.animated
    );
    // Decoded at display size (spec §7): 320 wide at a scale factor of 1, the stored 640
    // above it, for the still and the hover animation alike.
    assert_eq!(
        banner.still_at(1.0).as_str(),
        "http://127.0.0.2:4568/media/nameplates/1560000000000000101/1f2e3d4c.webp?size=320"
    );
    assert_eq!(banner.still_at(2.0), &banner.still);
    assert_eq!(
        banner.still_at(1.25),
        &banner.still,
        "fractional scales take the stored width"
    );
    assert!(
        banner
            .animated_at(1.0)
            .is_some_and(|url| url.as_str().contains("a_1f2e3d4c.webp")
                && url.as_str().contains("size=320")
                && url.as_str().contains("animated=true")),
        "the animation at 1x: {:?}",
        banner.animated_at(1.0)
    );
    assert_eq!(banner.animated_at(2.0), banner.animated.as_ref());
    assert_eq!(
        row.font.as_ref().map(|font| font.url.as_str()),
        Some("http://127.0.0.2:4568/media/cosmetic-fonts/1560000000000000201/9a8b7c6d.ttf")
    );
    assert_eq!(row_of(&groups, ME), None, "the user wears nothing");

    // The server's own list carries them too.
    server_list_with_cosmetics(&mut app);
    let groups = member_list(&app, GUILD);
    assert_eq!(row_of(&groups, ADA), Some(maya_row(&app)));
    assert_eq!(row_of(&groups, ME), None);

    // A server without member cosmetics: nothing to draw, so nothing to fetch.
    let mut upstream = app_with(false, &extras());
    maya_joins(&mut upstream);
    assert_eq!(row_of(&member_list(&upstream, GUILD), MAYA), None);
}

#[test]
fn row_cosmetics_none_when_setting_off() {
    let mut app = supported();
    maya_joins(&mut app);
    show_name_styles(&mut app, true);
    assert!(row_of(&member_list(&app, GUILD), MAYA).is_some());

    show_name_styles(&mut app, false);
    let groups = member_list(&app, GUILD);
    assert!(
        groups
            .iter()
            .flat_map(|group| &group.cosmetics)
            .all(Option::is_none),
        "no row carries cosmetics"
    );
    server_list_with_cosmetics(&mut app);
    assert_eq!(row_of(&member_list(&app, GUILD), ADA), None);

    show_name_styles(&mut app, true);
    assert_eq!(row_of(&member_list(&app, GUILD), ADA), Some(maya_row(&app)));
}

/// The sections as (title, item ids).
fn outline(sections: &[PickerSection]) -> Vec<(PickerTitle, Vec<Option<Snowflake>>)> {
    sections
        .iter()
        .map(|section| {
            (
                section.title.clone(),
                section.items.iter().map(|item| item.id).collect(),
            )
        })
        .collect()
}

fn community(guild: Snowflake, name: &str) -> PickerTitle {
    PickerTitle::Community {
        guild,
        name: name.to_owned(),
    }
}

#[test]
fn picker_sections_none_instance_then_communities_with_banners() {
    let mut app = supported();
    load_lists(
        &mut app,
        &[
            (FOURTH, nameplates_of(FOURTH)),
            (GUILD, nameplates_of(GUILD)[..1].to_vec()),
            (SECOND, nameplates_of(SECOND)),
        ],
    );
    let sections = picker_banners(&app, SECOND);
    assert_eq!(
        outline(&sections),
        vec![
            (PickerTitle::None, vec![None]),
            (PickerTitle::Instance, vec![Some(AURORA), Some(DUNES)]),
            (community(GUILD, "Forked"), vec![Some(HARBOUR)]),
            (
                community(SECOND, "Second"),
                vec![Some(HARBOUR), Some(FIREFLIES)]
            ),
            (
                community(FOURTH, "Fourth"),
                vec![Some(HARBOUR), Some(FIREFLIES)]
            ),
        ],
        "None, Instance, then the communities in rail order"
    );
    assert_eq!(sections[0].items[0].name, "None");
    assert!(sections[0].items[0].selected, "the user wears no banner");
    assert!(sections[0].items[0].banner.is_none());

    let aurora = &sections[1].items[0];
    assert_eq!(aurora.name, "Aurora");
    let banner = aurora.banner.as_ref().expect("Aurora's pictures");
    assert!(
        banner
            .still
            .as_str()
            .starts_with("http://127.0.0.2:4568/media/nameplates/")
    );
    assert!(banner.animated.is_some(), "Aurora animates");
    assert!(
        sections[1].items[1]
            .banner
            .as_ref()
            .is_some_and(|banner| banner.animated.is_none()),
        "Dunes is still"
    );

    // Wearing Aurora in a community selects it there, and only there.
    let mut me: Value = serde_json::from_str(MEMBER_WITH_COSMETICS).expect("member fixture");
    me["user"] = json!({"id": ME.0.to_string(), "username": "charlie", "discriminator": "0000",
        "global_name": "Charlie", "avatar": null, "flags": 0});
    me["guild_id"] = json!(SECOND.0.to_string());
    app.apply(dispatch("GUILD_MEMBER_UPDATE", me));
    let sections = picker_banners(&app, SECOND);
    let selected: Vec<_> = sections
        .iter()
        .flat_map(|section| &section.items)
        .filter(|item| item.selected)
        .map(|item| item.id)
        .collect();
    assert_eq!(selected, vec![Some(AURORA)]);
    assert!(picker_banners(&app, GUILD)[0].items[0].selected);

    assert!(
        picker_banners(&app_with(false, &extras()), GUILD).is_empty(),
        "no picker without the capability"
    );
}

#[test]
fn picker_lists_only_communities_user_is_in() {
    let mut app = supported();
    load_lists(&mut app, &[(THIRD, nameplates_of(THIRD))]);
    // A list the store should never hold, of a community the user is not in.
    let stranger = Snowflake(1_533_494_601_170_563_073);
    app.cosmetics.guild_lists.insert(
        stranger,
        flaxative_core::cosmetics::GuildNameplates::Loaded(nameplates_of(stranger)),
    );
    let titles: Vec<PickerTitle> = picker_banners(&app, GUILD)
        .into_iter()
        .map(|section| section.title)
        .collect();
    assert_eq!(
        titles,
        vec![
            PickerTitle::None,
            PickerTitle::Instance,
            community(THIRD, "Third")
        ]
    );

    // Leaving a community takes its section away.
    app.apply(dispatch(
        "GUILD_DELETE",
        json!({"id": THIRD.0.to_string(), "unavailable": false}),
    ));
    assert_eq!(
        outline(&picker_banners(&app, GUILD))
            .into_iter()
            .map(|(title, _)| title)
            .collect::<Vec<_>>(),
        vec![PickerTitle::None, PickerTitle::Instance]
    );
}

#[test]
fn communities_without_banners_get_no_section() {
    let mut app = supported();
    // Every list empty, and the catalogue without banners: only "None" is left.
    load_lists(&mut app, &[]);
    let mut bare = catalogue();
    bare.nameplates.clear();
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(bare)));
    assert_eq!(
        outline(&picker_banners(&app, GUILD)),
        vec![(PickerTitle::None, vec![None])]
    );

    // A list still on its way gets no section either.
    let mut app = supported();
    app.apply(CoreEvent::User(UserAction::OpenCosmeticsPicker(GUILD)));
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: SECOND,
        nameplates: nameplates_of(SECOND),
    }));
    let titles: Vec<PickerTitle> = picker_banners(&app, GUILD)
        .into_iter()
        .map(|section| section.title)
        .collect();
    assert_eq!(
        titles,
        vec![
            PickerTitle::None,
            PickerTitle::Instance,
            community(SECOND, "Second")
        ]
    );
}

#[test]
fn fonts_default_first_with_licence_line() {
    let app = supported();
    let fonts = picker_fonts(&app);
    let summary: Vec<(Option<Snowflake>, &str, &str)> = fonts
        .iter()
        .map(|font| {
            (
                font.id,
                font.display_name.as_str(),
                font.licence_line.as_str(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (None, "Default", ""),
            (
                Some(COSMETICS_SANS),
                "Cosmetics Sans",
                "OFL-1.1 · The Fluxer test font authors"
            ),
            (
                Some(COSMETICS_SERIF),
                "Cosmetics Serif",
                "OFL-1.1 · The Fluxer test font authors"
            ),
        ]
    );
    assert_eq!(fonts[0].font, None, "Default is drawn in the client's font");
    let serif = fonts[2].font.as_ref().expect("the serif's file");
    assert_eq!(serif.family, "Cosmetics Serif");
    assert_eq!(serif.format, FontFormat::Otf);
    assert_eq!(
        serif.url.as_str(),
        "http://127.0.0.2:4568/media/cosmetic-fonts/1560000000000000202/0f1e2d3c.otf"
    );

    // Before the catalogue arrives there is only "Default"; without the capability, nothing.
    let mut loading = supported();
    loading.cosmetics.catalogue = flaxative_core::cosmetics::CatalogueState::Loading;
    assert_eq!(
        picker_fonts(&loading),
        vec![FontOption {
            id: None,
            display_name: "Default".to_owned(),
            licence_line: String::new(),
            font: None,
        }]
    );
    assert!(picker_fonts(&app_with(false, &extras())).is_empty());
}

#[test]
fn banners_tab_counts_against_the_limit() {
    let mut app = supported();
    load_lists(
        &mut app,
        &[
            (GUILD, nameplates_of(GUILD)),
            (SECOND, nameplates_of(SECOND)),
        ],
    );
    let tab = banners_tab(&app, GUILD);
    assert_eq!((tab.count, tab.limit, tab.can_upload), (2, 20, true));
    let rows: Vec<(Snowflake, &str, Option<u32>)> = tab
        .rows
        .iter()
        .map(|row| (row.id, row.name.as_str(), row.worn_by))
        .collect();
    assert_eq!(
        rows,
        vec![
            (HARBOUR, "Harbour lights", Some(3)),
            (FIREFLIES, "Fireflies", Some(0))
        ]
    );
    let harbour: &BannerRow = &tab.rows[0];
    assert_eq!(harbour.creator, Some(MAYA));
    assert_eq!(harbour.creator_name.as_deref(), Some("maya"));
    assert!(harbour.banner.is_some());

    // At the catalogue's limit the upload is still offered: the catalogue's limit is the
    // instance default, worked out without the community's features, while the upload route
    // applies the community's own (possibly higher) limit and answers MAX_GUILD_NAMEPLATES.
    let mut full = catalogue();
    full.limits.max_guild_nameplates = 2;
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(full)));
    let tab = banners_tab(&app, GUILD);
    assert_eq!((tab.count, tab.limit, tab.can_upload), (2, 2, true));

    // Without CREATE_EXPRESSIONS, no upload either.
    let mut full = catalogue();
    full.limits.max_guild_nameplates = 20;
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(full)));
    let tab = banners_tab(&app, SECOND);
    assert_eq!((tab.count, tab.limit, tab.can_upload), (2, 20, false));

    // A community without banners yet.
    let tab = banners_tab(&app, THIRD);
    assert_eq!((tab.count, tab.limit, tab.can_upload), (0, 20, true));

    // Nothing without the capability.
    let upstream = app_with(false, &extras());
    let tab = banners_tab(&upstream, GUILD);
    assert!(tab.rows.is_empty() && !tab.can_upload);
}

#[test]
fn worn_by_only_for_source_members() {
    let mut app = supported();
    load_lists(&mut app, &[(GUILD, nameplates_of(GUILD))]);
    assert!(
        banners_tab(&app, GUILD)
            .rows
            .iter()
            .all(|row| row.worn_by.is_some()),
        "the community's own banners carry their count"
    );

    // The list of a community the user is not in carries none (nor any row).
    let stranger = Snowflake(1_533_494_601_170_563_073);
    app.cosmetics.guild_lists.insert(
        stranger,
        flaxative_core::cosmetics::GuildNameplates::Loaded(nameplates_of(stranger)),
    );
    let tab = banners_tab(&app, stranger);
    assert!(tab.rows.is_empty());
    assert!(!tab.can_upload);

    // A banner of another community in this one's list never shows its count.
    let mut mixed = nameplates_of(GUILD);
    mixed[0].guild_id = Some(stranger);
    app.cosmetics.guild_lists.insert(
        GUILD,
        flaxative_core::cosmetics::GuildNameplates::Loaded(mixed),
    );
    let counts: Vec<Option<u32>> = banners_tab(&app, GUILD)
        .rows
        .iter()
        .map(|row| row.worn_by)
        .collect();
    assert_eq!(counts, vec![None, Some(0)]);
}

#[test]
fn blocked_banners_of_the_community() {
    let mut app = supported();
    assert!(blocked_banners(&app, GUILD).is_empty());
    app.cosmetics
        .blocklists
        .insert(GUILD, vec![FIREFLIES, AURORA, FIREFLIES]);
    assert_eq!(blocked_banners(&app, GUILD), vec![AURORA, FIREFLIES]);
    assert!(blocked_banners(&app, SECOND).is_empty());

    // Forgotten when the community is left.
    app.apply(dispatch(
        "GUILD_DELETE",
        json!({"id": GUILD.0.to_string(), "unavailable": false}),
    ));
    assert!(app.cosmetics.blocklists.is_empty());
    assert!(blocked_banners(&app, GUILD).is_empty());
}

/// Cosmetics re-check, finding 7: a banner whose name has nothing printable (the server's
/// text after `server_text`: empty or only spaces) is "Unknown banner" on the picker's tiles
/// and the Banners tab's rows, never a blank name.
#[test]
fn a_blank_banner_name_is_unknown_banner() {
    use flaxative_core::selectors::cosmetics::UNKNOWN_BANNER;

    let mut app = supported();
    let mut plates = nameplates_of(GUILD);
    plates[0].name = "   ".to_owned();
    plates[1].name = String::new();
    load_lists(&mut app, &[(GUILD, plates)]);
    let names: Vec<String> = picker_banners(&app, GUILD)
        .iter()
        .filter(|section| section.title == community(GUILD, "Forked"))
        .flat_map(|section| section.items.iter().map(|item| item.name.clone()))
        .collect();
    assert_eq!(names, vec![UNKNOWN_BANNER, UNKNOWN_BANNER]);
    let rows: Vec<String> = banners_tab(&app, GUILD)
        .rows
        .iter()
        .map(|row| row.name.clone())
        .collect();
    assert_eq!(rows, vec![UNKNOWN_BANNER, UNKNOWN_BANNER]);
    assert_eq!(UNKNOWN_BANNER, "Unknown banner");
}

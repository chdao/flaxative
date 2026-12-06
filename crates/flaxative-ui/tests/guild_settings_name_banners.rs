//! Community settings → Moderation's "Name banners" group (personal name banners client
//! plan, Task 9; spec §8.3; Review Focus 2): shown only on a server with personal name banners
//! to a user with `MANAGE_GUILD`; its switch "Show members' own banners" follows bit 0 of the
//! community's `nameplate_flags` (lesson i), is an edit of the tab's form sent with "Save
//! changes" as bit 0 only, and the store keeps every other bit; its description is plain text.
//!
//! Every store here is on a local instance; no effect of these tests is carried out.

use flaxative_core::admin::guild::{GuildPage, GuildTab};
use flaxative_core::admin::{AdminAction, FieldEdit, FormAction};
use flaxative_core::{ApiRequest, ApiResult, App, CoreConfig, CoreEvent, GatewayState, UserAction};
use flaxative_ui::screens::entity_settings::guild::Message;
use flaxative_ui::screens::entity_settings::guild::{self, moderation};
use flaxative_ui::screens::main::media;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;
use common::{GUILD, LOGIN_OK, WELL_KNOWN, dispatch};

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
const MODERATOR_READY: &str =
    include_str!("../../../fixtures/gateway/serveradmin_moderator_ready.json");

/// `ready` (a `serveradmin` READY) on a live connection of a server with member cosmetics and,
/// when `personal`, personal name banners; Forked's `nameplate_flags` as `flags`. Community
/// settings open on Moderation.
fn settings_app(ready: &str, personal: bool, flags: u32) -> App {
    settings_app_with(ready, personal, false, flags)
}

/// [`settings_app`] on a server with flag banners too when `flag_banners` (#1528).
fn settings_app_with(ready: &str, personal: bool, flag_banners: bool, flags: u32) -> App {
    settings_app_full(ready, personal, flag_banners, false, flags)
}

/// [`settings_app_with`] on a server with the community banner switches too when `switches`
/// (#1541).
fn settings_app_full(
    ready: &str,
    personal: bool,
    flag_banners: bool,
    switches: bool,
    flags: u32,
) -> App {
    let mut frame: Value = serde_json::from_str(ready).expect("READY");
    let d = &mut frame["d"];
    d["session_id"] = json!("s1");
    let mut features = vec![json!("presence_activities"), json!("member_cosmetics")];
    if personal {
        features.push(json!("personal_nameplates"));
    }
    if flag_banners {
        features.push(json!("flag_banners"));
    }
    if switches {
        features.push(json!("nameplate_switches_external"));
    }
    d["gateway_features"] = Value::Array(features);
    d["guilds"][0]["properties"]["nameplate_flags"] = json!(flags);
    let mut app = App::new(CoreConfig::new(
        Url::parse("http://127.0.0.1:4567/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    let mut well_known: Value = serde_json::from_str(WELL_KNOWN).expect("well_known");
    well_known["features"]["member_cosmetics"] = json!(true);
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(well_known).expect("well_known document"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "s1".to_owned(),
    }));
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    assert_eq!(app.personal_nameplates_live(), personal);
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Moderation),
        },
    )));
    app
}

fn moderation_page(app: &App) -> flaxative_core::admin::guild::ModerationModel {
    let model = guild::model(app).expect("open");
    let GuildPage::Moderation(page) = model.page else {
        panic!("not Moderation: {:?}", model.page);
    };
    page
}

fn texts(app: &App) -> Vec<String> {
    let model = guild::model(app).expect("open");
    let media = media::State::default();
    let state = guild::State::default();
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(app, &model, &state, &media));
    harness.texts(&mut frame)
}

/// Clicks the switch at the end of the line of the text `label` (the label fills the line, the
/// 40 px switch follows 12 px after it); what the screen tells the store.
fn click(app: &App, label: &str) -> Vec<UserAction> {
    let model = guild::model(app).expect("open");
    let media = media::State::default();
    let mut state = guild::State::default();
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(app, &model, &state, &media));
    let at = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| {
            iced::Point::new(bounds.x + bounds.width + 12.0 + 20.0, bounds.center_y())
        })
        .unwrap_or_else(|| panic!("no {label:?}"));
    let messages: Vec<Message> = harness.click(&mut frame, at, iced::mouse::Button::Left);
    drop(frame);
    messages
        .into_iter()
        .flat_map(|message| guild::update(&mut state, message, app))
        .collect()
}

fn debug<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}")
}

#[test]
fn group_shown_only_with_capability_and_manage_guild() {
    assert_eq!(moderation::NAME_BANNERS, "Name banners");
    assert_eq!(
        moderation::SHOW_PERSONAL_BANNERS,
        "Show members' own banners"
    );
    let app = settings_app(READY, true, 0);
    assert!(moderation_page(&app).name_banners.is_some());
    {
        let texts = texts(&app);
        let at = |label: &str| {
            texts
                .iter()
                .position(|text| text == label)
                .unwrap_or_else(|| panic!("no {label:?} in {texts:?}"))
        };
        // Above "Banners from other communities".
        assert!(at(moderation::NAME_BANNERS) < at(moderation::BLOCKED_BANNERS));
        assert!(at(moderation::NAME_BANNERS) < at(moderation::SHOW_PERSONAL_BANNERS));
    }
    // Without the capability: no group (the existing scene is unchanged).
    let app = settings_app(READY, false, 0);
    assert!(moderation_page(&app).name_banners.is_none());
    {
        let texts = texts(&app);
        assert!(!texts.iter().any(|text| text == moderation::NAME_BANNERS));
        assert!(
            !texts
                .iter()
                .any(|text| text == moderation::SHOW_PERSONAL_BANNERS)
        );
    }
    // A moderator without MANAGE_GUILD has no Moderation tab at all.
    let app = settings_app(MODERATOR_READY, true, 0);
    let tabs = guild::model(&app).map(|model| debug(&model.page));
    assert!(
        !tabs.is_some_and(|page| page.starts_with("Moderation")),
        "no Moderation page without MANAGE_GUILD"
    );
}

#[test]
fn switch_state_follows_bit_0() {
    // Bit 0 clear (an unknown bit set): on.
    let app = settings_app(READY, true, 0b100);
    assert!(moderation_page(&app).name_banners.expect("shown").on);
    // Bit 0 set: off.
    let mut app = settings_app(READY, true, 0b101);
    assert!(!moderation_page(&app).name_banners.expect("shown").on);
    // A pending edit shows the edit.
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Edit(FieldEdit::ShowPersonalBanners(true)),
    ))));
    assert!(moderation_page(&app).name_banners.expect("shown").on);
    // Not live: the switch shows, off for edits.
    app.apply(CoreEvent::GatewayState(GatewayState::Disconnected));
    let switch = moderation_page(&app).name_banners.expect("shown");
    assert!(!switch.live);
    assert!(click(&app, moderation::SHOW_PERSONAL_BANNERS).is_empty());
}

/// Review Focus 2 (Decision 2 as amended): a community with `0b110` → turning the display off
/// sends 1 (bit 0 only), the store keeps `0b110` until the server's answer (`0b111`); on again
/// sends 0.
#[test]
fn switch_sends_bit_0_only_and_keeps_the_rest() {
    let mut app = settings_app(READY, true, 0b110);
    let flags = |app: &App| app.guilds.by_id[&GUILD].guild.nameplate_flags.bits();
    let edit = click(&app, moderation::SHOW_PERSONAL_BANNERS);
    assert_eq!(
        debug(&edit),
        debug(&vec![UserAction::Admin(AdminAction::Form(
            FormAction::Edit(FieldEdit::ShowPersonalBanners(false))
        ))])
    );
    for action in edit {
        app.apply(CoreEvent::User(action));
    }
    let saved = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Save,
    ))));
    let bodies: Vec<Value> = saved
        .iter()
        .filter_map(|effect| match effect {
            flaxative_core::Effect::Api {
                req: ApiRequest::UpdateGuild { request, .. },
                ..
            } => Some(serde_json::to_value(&**request).expect("body")),
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [json!({"nameplate_flags": 1})]);
    assert_eq!(flags(&app), 0b110, "kept until the server answers");
    // The server keeps its bits and sets bit 0.
    let mut guild_json: Value = serde_json::from_str::<Value>(READY).expect("READY")["d"]["guilds"]
        [0]["properties"]
        .clone();
    guild_json["nameplate_flags"] = json!(0b111);
    let answer: fluxer_proto::Guild = serde_json::from_value(guild_json.clone()).expect("guild");
    app.apply(CoreEvent::Api(ApiResult::GuildUpdated(Box::new(answer))));
    let update = json!({"op": 0, "t": "GUILD_UPDATE", "s": 9, "d": guild_json});
    app.apply(CoreEvent::Gateway(dispatch(&update.to_string())));
    assert_eq!(flags(&app), 0b111);
    assert!(!moderation_page(&app).name_banners.expect("shown").on);

    // On again: 0.
    app.apply(CoreEvent::User(
        moderation::update(moderation::Message::ShowPersonalBanners(true), &app)
            .pop()
            .expect("an edit"),
    ));
    let saved = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Save,
    ))));
    let bodies: Vec<Value> = saved
        .iter()
        .filter_map(|effect| match effect {
            flaxative_core::Effect::Api {
                req: ApiRequest::UpdateGuild { request, .. },
                ..
            } => Some(serde_json::to_value(&**request).expect("body")),
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [json!({"nameplate_flags": 0})]);
}

#[test]
fn description_is_plain_text() {
    assert_eq!(
        moderation::SHOW_PERSONAL_BANNERS_DESCRIPTION,
        "Members can upload a banner of their own and wear it in every community that shows them. Turn this off to show only instance and community banners here. Choices are kept."
    );
    {
        let app = settings_app(READY, true, 0);
        let texts = texts(&app);
        let label = texts
            .iter()
            .position(|text| text == moderation::SHOW_PERSONAL_BANNERS)
            .expect("the switch's label");
        // A text of the page right after the switch's visible label, not a tooltip.
        assert_eq!(
            texts.get(label + 1).map(String::as_str),
            Some(moderation::SHOW_PERSONAL_BANNERS_DESCRIPTION)
        );
    }
}

/// The fork limits flips of the switch (4 per community per 10 minutes) and answers the whole
/// PATCH with a 429 and a minutes-long `Retry-After`, which the runtime does not retry: the
/// bar names the wait and the draft stays, to be saved again later.
#[test]
fn rate_limited_flip_names_the_wait_and_keeps_the_draft() {
    let mut app = settings_app(READY, true, 0);
    app.apply(CoreEvent::User(
        moderation::update(moderation::Message::ShowPersonalBanners(false), &app)
            .pop()
            .expect("an edit"),
    ));
    let saved = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Save,
    ))));
    let id = saved
        .iter()
        .find_map(|effect| match effect {
            flaxative_core::Effect::Api {
                id,
                req: ApiRequest::UpdateGuild { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the PATCH");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: flaxative_core::CoreError::RateLimited {
            retry_after: std::time::Duration::from_secs(300),
        },
    });
    let wait = "You're doing that too often. Try again in 5 minutes.";
    let settings = app.admin.guild_settings.as_ref().expect("open");
    assert_eq!(settings.moderation.error.as_deref(), Some(wait));
    assert!(settings.moderation.dirty(), "the draft stays");
    assert!(!moderation_page(&app).name_banners.expect("shown").on);
    {
        let texts = texts(&app);
        assert!(texts.iter().any(|text| text == wait), "{texts:?}");
    }
}

/// While the connection is not live the switch is off for edits and says why in a tooltip,
/// as the 2FA switch beside it does; live, it has none.
#[test]
fn switch_says_why_it_is_off_while_not_live() {
    assert_eq!(
        moderation::NAME_BANNERS_NOT_LIVE,
        "You can change this once you're connected again."
    );
    let hovered = |app: &App| {
        let model = guild::model(app).expect("open");
        let media = media::State::default();
        let state = guild::State::default();
        let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2400.0));
        let mut frame = harness.frame(guild::view(app, &model, &state, &media));
        let at = harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == moderation::SHOW_PERSONAL_BANNERS)
            .map(|(_, bounds)| bounds.center())
            .expect("the switch's label");
        let moved = iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: at });
        harness.event(&mut frame, at, &moved);
        harness.overlay(&mut frame).is_some()
    };
    let mut app = settings_app(READY, true, 0);
    assert!(!hovered(&app), "live: no tooltip");
    app.apply(CoreEvent::GatewayState(GatewayState::Disconnected));
    assert!(hovered(&app), "not live: the tooltip says why");
}

/// Review nit: the switch flipped while live, the connection drops, and "Save changes" is
/// pressed: the PATCH held only `nameplate_flags`, so the gate drops it and answers at once.
/// The bar says the gate's sentence, not the generic error, and the draft stays.
#[test]
fn save_after_the_connection_drops_says_why() {
    let mut app = settings_app(READY, true, 0);
    app.apply(CoreEvent::User(
        moderation::update(moderation::Message::ShowPersonalBanners(false), &app)
            .pop()
            .expect("an edit"),
    ));
    app.apply(CoreEvent::GatewayState(GatewayState::Disconnected));
    let saved = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Save,
    ))));
    assert!(
        !saved.iter().any(|effect| matches!(
            effect,
            flaxative_core::Effect::Api {
                req: ApiRequest::UpdateGuild { .. },
                ..
            }
        )),
        "nothing sent: {saved:?}"
    );
    let settings = app.admin.guild_settings.as_ref().expect("open");
    assert_eq!(
        settings.moderation.error.as_deref(),
        Some(flaxative_core::PERSONAL_NOT_AVAILABLE)
    );
    assert!(settings.moderation.dirty(), "the draft stays");
}

/// "Show flag banners" (flag banners, #1528): the group's second switch, only on a server with
/// flag banners; it follows bit 2 (inverted), and its save sends bit 2 with its mask, the
/// community's other bits left to the server.
#[test]
fn flag_switch_sends_bit_2_with_its_mask() {
    assert!(
        moderation_page(&settings_app(READY, true, 0))
            .flag_banners
            .is_none()
    );
    let mut app = settings_app_with(READY, true, true, 0b1_0001);
    let switch = moderation_page(&app).flag_banners.expect("shown");
    assert!(switch.on && switch.live);
    {
        let texts = texts(&app);
        assert!(
            texts
                .iter()
                .any(|text| text == moderation::SHOW_FLAG_BANNERS)
        );
        assert!(
            texts
                .iter()
                .any(|text| text == moderation::SHOW_FLAG_BANNERS_DESCRIPTION)
        );
    }
    let edit = click(&app, moderation::SHOW_FLAG_BANNERS);
    assert_eq!(
        debug(&edit),
        debug(&vec![UserAction::Admin(AdminAction::Form(
            FormAction::Edit(FieldEdit::ShowFlagBanners(false))
        ))])
    );
    for action in edit {
        app.apply(CoreEvent::User(action));
    }
    let saved = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Save,
    ))));
    let bodies: Vec<Value> = saved
        .iter()
        .filter_map(|effect| match effect {
            flaxative_core::Effect::Api {
                req: ApiRequest::UpdateGuild { request, .. },
                ..
            } => Some(serde_json::to_value(&**request).expect("body")),
            _ => None,
        })
        .collect();
    assert_eq!(
        bodies,
        [json!({"nameplate_flags": 4, "nameplate_flags_mask": 4})]
    );
    // A community hiding flags: the switch is off.
    let app = settings_app_with(READY, true, true, 0b100);
    assert!(!moderation_page(&app).flag_banners.expect("shown").on);
}

/// The community banner switches (#1541): "Show banners from other communities" (bit 1,
/// inverted) and "Let members wear this community's banners elsewhere" (bit 4, inverted), only
/// on a server whose live READY listed `nameplate_switches_external`; each is an edit of the
/// tab's form, saved as its own bit with its mask, the community's other bits left to the
/// server.
#[test]
fn banner_switches_send_bits_1_and_4_with_their_mask() {
    let without = moderation_page(&settings_app_with(READY, true, true, 0));
    assert!(without.external_banners.is_none());
    assert!(without.share_banners.is_none());
    let mut app = settings_app_full(READY, true, true, true, 0b10);
    let page = moderation_page(&app);
    let external = page.external_banners.expect("shown");
    let share = page.share_banners.expect("shown");
    assert!(!external.on && external.live);
    assert!(share.on && share.live);
    {
        let texts = texts(&app);
        for label in [
            moderation::SHOW_EXTERNAL_BANNERS,
            moderation::SHOW_EXTERNAL_BANNERS_DESCRIPTION,
            moderation::SHARE_BANNERS,
            moderation::SHARE_BANNERS_DESCRIPTION,
        ] {
            assert!(texts.iter().any(|text| text == label), "{label:?}");
        }
    }
    let edit = click(&app, moderation::SHARE_BANNERS);
    assert_eq!(
        debug(&edit),
        debug(&vec![UserAction::Admin(AdminAction::Form(
            FormAction::Edit(FieldEdit::ShareBanners(false))
        ))])
    );
    for action in edit {
        app.apply(CoreEvent::User(action));
    }
    let edit = click(&app, moderation::SHOW_EXTERNAL_BANNERS);
    assert_eq!(
        debug(&edit),
        debug(&vec![UserAction::Admin(AdminAction::Form(
            FormAction::Edit(FieldEdit::ShowExternalBanners(true))
        ))])
    );
    for action in edit {
        app.apply(CoreEvent::User(action));
    }
    let saved = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Save,
    ))));
    let bodies: Vec<Value> = saved
        .iter()
        .filter_map(|effect| match effect {
            flaxative_core::Effect::Api {
                req: ApiRequest::UpdateGuild { request, .. },
                ..
            } => Some(serde_json::to_value(&**request).expect("body")),
            _ => None,
        })
        .collect();
    assert_eq!(
        bodies,
        [json!({"nameplate_flags": 16, "nameplate_flags_mask": 18})]
    );
}

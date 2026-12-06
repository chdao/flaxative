//! Creating invites, adding a community and leaving one (Daily use plan, Task 16b; spec
//! §3.6): the invite modal of a channel and its settings, sending the link to a friend,
//! "Create or join a community", and "Leave community".

use std::path::PathBuf;

use flaxative_core::chat::{ClipboardWrite, Confirm, FileRef, FileSource};
use flaxative_core::invites::{
    self, AddGuildBody, CreateInviteModal, InviteModalView, LEAVE_COMMUNITY_BODY,
    LEAVE_COMMUNITY_TITLE, RecipientKind, add_guild, invite_modal,
};
use flaxative_core::{
    AddGuildAction, AddGuildStep, ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError,
    CoreEvent, Effect, EffectId, InviteAction, InviteSettings, UserAction,
};
use fluxer_proto::models::{ChannelInviteCreate, InviteMetadata, InviteResponse};
use fluxer_proto::{
    Channel, GatewayEvent, Guild, GuildReadyData, LoginResponse, Message, ReadyPayload, Snowflake,
    WellKnown,
};
use secrecy::SecretString;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");
const INVITE_METADATA: &str = include_str!("../../../fixtures/rest/invite_metadata.json");
const INVITE_GUILD: &str = include_str!("../../../fixtures/rest/invite_guild.json");
const GUILD: &str = include_str!("../../../fixtures/rest/guild.json");

/// The `READY` guild the user owns.
const MY_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its `#general`.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Its `#staff`, hidden from `@everyone`.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// The other `READY` guild, owned by Ada; its channels come with `guild_create.json`.
const ADA_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_393);
/// Its only channel.
const ADA_GENERAL: Snowflake = Snowflake(1_554_247_000_000_000_001);
/// The guild of `guild.json` (`POST /guilds`) and `invite_guild.json`, not in `READY`.
const FORKED: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// Its system channel.
const FORKED_GENERAL: Snowflake = Snowflake(1_533_494_601_355_112_451);
/// Ada, a friend with a DM.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const DM_WITH_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// Relay, made a friend without a DM by [`app`].
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);

const LINK: &str = "https://fluxer.forked.io/invite/Xk3mQ9aB";

fn ready() -> ReadyPayload {
    let mut frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    // Relay is a friend too, without a DM.
    frame["d"]["relationships"]
        .as_array_mut()
        .expect("relationships")
        .push(serde_json::json!({
            "id": RELAY.0.to_string(),
            "type": 1,
            "nickname": null,
            "since": "2026-11-01T10:00:00.000Z"
        }));
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// A store that is logged in, has received `READY` and the second guild's channels.
fn app() -> App {
    app_discovering(serde_json::from_str(WELL_KNOWN).expect("well_known fixture"))
}

/// [`app`] on an instance whose discovery says `well_known`.
fn app_discovering(well_known: WellKnown) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        guild_create(),
    ))));
    app
}

fn guild_create() -> GuildReadyData {
    let frame: serde_json::Value = serde_json::from_str(GUILD_CREATE).expect("fixture");
    serde_json::from_value(frame["d"].clone()).expect("guild create")
}

/// The `GUILD_CREATE` of the guild `POST /guilds` made (`guild.json`).
fn forked_guild_create() -> GuildReadyData {
    let frame: serde_json::Value = serde_json::from_str(GUILD_CREATE).expect("fixture");
    let mut data = frame["d"].clone();
    let id = FORKED.0.to_string();
    data["id"] = serde_json::json!(id);
    data["properties"]["id"] = serde_json::json!(id);
    data["properties"]["owner_id"] = serde_json::json!("1554240000000000001");
    data["properties"]["system_channel_id"] = serde_json::json!(FORKED_GENERAL.0.to_string());
    data["channels"][0]["id"] = serde_json::json!(FORKED_GENERAL.0.to_string());
    data["channels"][0]["guild_id"] = serde_json::json!(id);
    serde_json::from_value(data).expect("guild create")
}

fn created_guild() -> Guild {
    serde_json::from_str(GUILD).expect("guild fixture")
}

fn metadata() -> InviteMetadata {
    serde_json::from_str(INVITE_METADATA).expect("invite_metadata fixture")
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn invite(action: InviteAction) -> CoreEvent {
    user(UserAction::Invite(action))
}

fn add(action: AddGuildAction) -> CoreEvent {
    user(UserAction::AddGuild(action))
}

fn requests(effects: &[Effect]) -> Vec<(EffectId, ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req.clone())),
            _ => None,
        })
        .collect()
}

/// The one `POST /channels/{id}/invites` among `effects`.
fn invite_request(effects: &[Effect]) -> (EffectId, Snowflake, ChannelInviteCreate) {
    let found: Vec<_> = requests(effects)
        .into_iter()
        .filter_map(|(id, req)| match req {
            ApiRequest::CreateChannelInvite {
                channel_id,
                request,
            } => Some((id, channel_id, request)),
            _ => None,
        })
        .collect();
    assert_eq!(found.len(), 1, "{effects:?}");
    found[0]
}

fn view(app: &App) -> InviteModalView {
    match invite_modal(app).modal {
        Some(CreateInviteModal::Open(view)) => *view,
        other => panic!("the invite modal is not open: {other:?}"),
    }
}

/// Opens the invite modal of `#general` and answers its default invite.
fn open_with_link(app: &mut App) {
    app.apply(invite(InviteAction::Create { channel_id: TEXT }));
    app.apply(CoreEvent::Api(ApiResult::InviteCreated {
        channel_id: TEXT,
        invite: Box::new(metadata()),
    }));
}

fn image(name: &str, content_type: &str, size: u64) -> FileRef {
    FileRef {
        id: 7,
        source: FileSource::Path(PathBuf::from(format!("/home/someone/{name}"))),
        name: name.to_owned(),
        size,
        content_type: content_type.to_owned(),
    }
}

fn http(status: u16) -> CoreError {
    CoreError::Http {
        status,
        code: None,
        message: String::new(),
    }
}

#[test]
fn invite_modal_defaults_7_days_no_limit() {
    let mut app = app();
    assert!(invite_modal(&app).modal.is_none());

    let effects = app.apply(invite(InviteAction::Create { channel_id: TEXT }));
    let (_, channel_id, request) = invite_request(&effects);
    assert_eq!(channel_id, TEXT);
    assert_eq!(
        request,
        ChannelInviteCreate {
            max_age: 604_800,
            max_uses: 0,
            temporary: false,
            unique: false,
        }
    );

    let loading = view(&app);
    assert!(loading.loading);
    assert_eq!(loading.link, None);
    assert_eq!(loading.title, "Invite friends to Forked");
    assert_eq!(loading.channel_name, "general");
    assert_eq!(loading.search_placeholder, "Search friends");
    assert_eq!(loading.expiry_text, "Your invite link expires in 7 days.");
    assert_eq!(loading.edit_link, "Edit invite link");
    assert_eq!(loading.link_label, "Or send an invite link to a friend:");

    // The settings view: the original's lists, the default selected.
    let settings = &loading.settings;
    assert_eq!(settings.title, "Invite link settings");
    let expire: Vec<(&str, Option<u32>)> = settings
        .expire_options
        .iter()
        .map(|option| (option.label.as_str(), option.value))
        .collect();
    assert_eq!(
        expire,
        [
            ("Never", Some(0)),
            ("30 minutes", Some(1800)),
            ("1 hour", Some(3600)),
            ("6 hours", Some(21_600)),
            ("12 hours", Some(43_200)),
            ("1 day", Some(86_400)),
            ("7 days", Some(604_800)),
            ("Custom…", None),
        ]
    );
    let uses: Vec<(&str, Option<u32>)> = settings
        .max_uses_options
        .iter()
        .map(|option| (option.label.as_str(), option.value))
        .collect();
    assert_eq!(
        uses,
        [
            ("No limit", Some(0)),
            ("1 use", Some(1)),
            ("5 uses", Some(5)),
            ("10 uses", Some(10)),
            ("25 uses", Some(25)),
            ("50 uses", Some(50)),
            ("100 uses", Some(100)),
            ("Custom…", None),
        ]
    );
    assert_eq!(settings.expire_selected, Some(6));
    assert_eq!(settings.max_uses_selected, Some(0));
    assert_eq!(settings.current, InviteSettings::default());
    assert_eq!(settings.temporary_label, "Temporary membership");
    assert_eq!(
        settings.temporary_hint,
        "Members are removed when offline unless given a role."
    );
    assert_eq!(settings.create, "Create new link");

    // The answer: the link is `{endpoints.invite}/{code}`; copy puts it on the clipboard.
    app.apply(CoreEvent::Api(ApiResult::InviteCreated {
        channel_id: TEXT,
        invite: Box::new(metadata()),
    }));
    let shown = view(&app);
    assert!(!shown.loading);
    assert_eq!(shown.link.as_deref(), Some(LINK));
    let effects = app.apply(invite(InviteAction::Copy));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Clipboard(ClipboardWrite::Text(text)) if text == LINK
        )),
        "{effects:?}"
    );

    // Closing forgets it.
    app.apply(invite(InviteAction::Close));
    assert!(invite_modal(&app).modal.is_none());

    // Who may invite, and where "Invite members" goes.
    assert!(invites::can_invite(&app, TEXT));
    assert!(!invites::can_invite(&app, DM_WITH_ADA));
    assert!(!invites::can_invite(&app, ADA_GENERAL));
    // Without a channel open there, the first one in the sidebar's order: `#staff`, which has
    // no category (`getChannelsInChannelListOrder` lists those first too).
    assert_eq!(invites::invite_channel(&app, MY_GUILD), Some(STAFF));
    app.apply(user(UserAction::SelectGuild(Some(MY_GUILD))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    assert_eq!(invites::invite_channel(&app, MY_GUILD), Some(TEXT));
    assert_eq!(invites::invite_channel(&app, ADA_GUILD), None);

    // A channel the user may not invite to: the original's "unavailable" modal, no request.
    let effects = app.apply(invite(InviteAction::Create {
        channel_id: ADA_GENERAL,
    }));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    match invite_modal(&app).modal {
        Some(CreateInviteModal::Unavailable { title, text }) => {
            assert_eq!(title, "Invite friends");
            assert_eq!(
                text,
                "There are no channels available to create an invite for."
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(
        invites::can_invite(&app, STAFF),
        "the owner may invite anywhere"
    );
}

#[test]
fn custom_expiry_bounds() {
    let mut app = app();
    open_with_link(&mut app);

    // Values over the server's limits are clamped to them.
    let effects = app.apply(invite(InviteAction::Configure(InviteSettings {
        max_age: 999_999,
        max_uses: 500,
        temporary: true,
    })));
    let (_, channel_id, request) = invite_request(&effects);
    assert_eq!(channel_id, TEXT);
    assert_eq!(
        request,
        ChannelInviteCreate {
            max_age: 604_800,
            max_uses: 100,
            temporary: true,
            unique: false,
        }
    );
    let configured = view(&app);
    assert!(configured.loading);
    assert_eq!(configured.settings.current.max_uses, 100);
    assert!(configured.settings.temporary);

    // The custom inputs read as the original's `clampNumber`.
    assert_eq!(invites::custom_max_age(""), 0);
    assert_eq!(invites::custom_max_age("abc"), 0);
    assert_eq!(invites::custom_max_age("-5"), 0);
    assert_eq!(invites::custom_max_age("12345"), 12_345);
    assert_eq!(invites::custom_max_age("999999"), 604_800);
    assert_eq!(invites::custom_max_uses("7"), 7);
    assert_eq!(invites::custom_max_uses("101"), 100);

    // The "expires in" text, in the largest whole unit; a custom value has no list entry.
    let cases: &[(u32, &str, Option<usize>)] = &[
        (0, "This invite link never expires.", Some(0)),
        (1800, "Your invite link expires in 30 minutes.", Some(1)),
        (3600, "Your invite link expires in 1 hour.", Some(2)),
        (86_400, "Your invite link expires in 1 day.", Some(5)),
        (172_800, "Your invite link expires in 2 days.", None),
        (60, "Your invite link expires in 1 minute.", None),
        (90, "Your invite link expires in 90 seconds.", None),
        (1, "Your invite link expires in 1 second.", None),
    ];
    for (max_age, text, selected) in cases {
        app.apply(invite(InviteAction::Configure(InviteSettings {
            max_age: *max_age,
            max_uses: 3,
            temporary: false,
        })));
        let shown = view(&app);
        assert_eq!(shown.expiry_text, *text, "{max_age}");
        assert_eq!(shown.settings.expire_selected, *selected, "{max_age}");
        assert_eq!(shown.settings.max_uses_selected, None, "3 uses is custom");
    }
    assert_eq!(
        view(&app).settings.custom_expiry_hint,
        "Any value from 0 to 604800 seconds. 0 means never expires."
    );
    assert_eq!(
        view(&app).settings.custom_max_uses_hint,
        "Any value from 0 to 100. 0 means no limit."
    );
}

#[test]
fn send_to_friend_sends_link_in_dm() {
    let mut app = app();

    // Before the link exists there is nothing to send.
    app.apply(invite(InviteAction::Create { channel_id: TEXT }));
    let effects = app.apply(invite(InviteAction::SendToFriend { user_id: ADA }));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    app.apply(CoreEvent::Api(ApiResult::InviteCreated {
        channel_id: TEXT,
        invite: Box::new(metadata()),
    }));

    // Friends with a DM first, then the others.
    let rows = view(&app).recipients;
    let listed: Vec<(Snowflake, RecipientKind)> =
        rows.iter().map(|row| (row.id, row.kind)).collect();
    assert_eq!(
        listed,
        [(ADA, RecipientKind::Dm), (RELAY, RecipientKind::Friend)]
    );
    assert_eq!(rows[0].secondary, "Direct message");
    assert_eq!(rows[1].secondary, "relay");
    assert!(rows.iter().all(|row| row.button.label == "Invite"));
    assert!(rows[0].matches("AD"));
    assert!(!rows[0].matches("relay"));
    assert!(rows[1].matches(""));

    // A friend with a DM: the link goes there.
    let effects = app.apply(invite(InviteAction::SendToFriend { user_id: ADA }));
    let sent: Vec<_> = requests(&effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::SendMessage {
                channel_id,
                content,
                nonce,
            } => Some((channel_id, content, nonce)),
            _ => None,
        })
        .collect();
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].0, DM_WITH_ADA);
    assert_eq!(sent[0].1, LINK);
    let ada_row = |app: &App| {
        view(app)
            .recipients
            .into_iter()
            .find(|row| row.id == ADA)
            .expect("Ada")
    };
    assert!(ada_row(&app).sending);
    // Sending again while it is on its way does nothing.
    let effects = app.apply(invite(InviteAction::SendToFriend { user_id: ADA }));
    assert!(requests(&effects).is_empty(), "{effects:?}");

    let frame: serde_json::Value = serde_json::from_str(MESSAGE_CREATE).expect("fixture");
    let mut message: Message = serde_json::from_value(frame["d"].clone()).expect("message");
    message.channel_id = DM_WITH_ADA;
    message.content = LINK.to_owned();
    app.apply(CoreEvent::Api(ApiResult::Sent {
        nonce: sent[0].2.clone(),
        message: Box::new(message),
    }));
    let row = ada_row(&app);
    assert!(!row.sending);
    assert_eq!(row.button.label, "Sent");
    assert!(!row.button.enabled);

    // A friend without a DM: the DM is opened first, then the link goes there.
    let effects = app.apply(invite(InviteAction::SendToFriend { user_id: RELAY }));
    let opened: Vec<_> = requests(&effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::OpenDm { recipient_id } => Some(recipient_id),
            _ => None,
        })
        .collect();
    assert_eq!(opened, [RELAY]);
    let mut dm: Channel = app.channels.by_id[&DM_WITH_ADA].clone();
    dm.id = Snowflake(1_554_246_065_299_914_999);
    dm.recipients[0].id = RELAY;
    dm.recipients[0].username = "relay".to_owned();
    let effects = app.apply(CoreEvent::Api(ApiResult::DmOpened(Box::new(dm.clone()))));
    let sent: Vec<_> = requests(&effects)
        .into_iter()
        .filter_map(|(id, req)| match req {
            ApiRequest::SendMessage {
                channel_id,
                content,
                ..
            } => Some((id, channel_id, content)),
            _ => None,
        })
        .collect();
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!((sent[0].1, sent[0].2.as_str()), (dm.id, LINK));
    // The DM opened for the invite is not selected.
    assert_ne!(app.ui.selected_channel, Some(dm.id));

    // A failed send: the original's error modal; the row can be tried again.
    app.apply(CoreEvent::EffectFailed {
        id: sent[0].0,
        error: http(500),
    });
    let error = invites::invite_accept_modal(&app)
        .error
        .expect("the error modal");
    assert_eq!(error.title, "Something went wrong");
    assert_eq!(error.message, "Couldn't send invite. Try again.");
    let relay = view(&app)
        .recipients
        .into_iter()
        .find(|row| row.id == RELAY)
        .expect("Relay");
    assert!(!relay.sending);
    assert_eq!(relay.button.label, "Invite");
    assert!(relay.button.enabled);
}

/// Under the name, the note about the instance's community guidelines when its discovery
/// names them (`app_public.legal.guidelines_url`, `GuildCreateShared.tsx:241-254`), none
/// otherwise (#604).
#[test]
fn create_view_guidelines_note() {
    let guidelines = |app: &App| match add_guild(app).modal.expect("open").body {
        AddGuildBody::Create { guidelines, .. } => guidelines,
        other => panic!("{other:?}"),
    };
    // The fixture's instance has none.
    let mut app = app();
    app.apply(add(AddGuildAction::Open(AddGuildStep::Create)));
    assert_eq!(guidelines(&app), None);

    let mut document: serde_json::Value = serde_json::from_str(WELL_KNOWN).expect("fixture");
    document["app_public"]["legal"] =
        serde_json::json!({"guidelines_url": "https://forked.io/guidelines"});
    document["app_public"]["branding"]["product_name"] = serde_json::json!("Forked");
    let mut app = app_discovering(serde_json::from_value(document).expect("well_known"));
    app.apply(add(AddGuildAction::Open(AddGuildStep::Create)));
    let note = guidelines(&app).expect("the note");
    assert_eq!(
        format!("{}{}{}", note.before, note.link, note.after),
        "By creating a community, you agree to follow and uphold the Forked community guidelines."
    );
    assert_eq!(note.link, "Forked community guidelines");
    assert_eq!(note.url, "https://forked.io/guidelines");
}

#[test]
fn add_guild_create_and_join() {
    let mut app = app();
    assert!(add_guild(&app).modal.is_none());

    // The landing view.
    app.apply(add(AddGuildAction::Open(AddGuildStep::Landing)));
    let landing = add_guild(&app).modal.expect("open");
    assert_eq!(landing.title, "Add a community");
    match &landing.body {
        AddGuildBody::Landing {
            text,
            create,
            join,
            import,
        } => {
            assert_eq!(text, "Create a new community or join an existing one.");
            assert_eq!(create, "Create community");
            assert_eq!(join, "Join community");
            assert_eq!(import, "Import Discord template");
        }
        other => panic!("{other:?}"),
    }

    // Create: name 1–100 characters, a static icon.
    app.apply(add(AddGuildAction::Open(AddGuildStep::Create)));
    let create = |app: &App| match add_guild(app).modal.expect("open") {
        modal @ flaxative_core::invites::AddGuildView {
            body: AddGuildBody::Create { .. },
            ..
        } => modal,
        other => panic!("{other:?}"),
    };
    let modal = create(&app);
    assert_eq!(modal.title, "Create a community");
    let AddGuildBody::Create {
        text,
        submit,
        icon_button,
        remove_icon,
        name_label,
        back,
        ..
    } = &modal.body
    else {
        unreachable!()
    };
    assert_eq!(text, "Create a community for you and your friends to chat.");
    assert_eq!(name_label, "Community name");
    assert_eq!(icon_button, "Upload icon");
    assert_eq!(remove_icon, &None);
    assert_eq!(back, "Back");
    assert_eq!(submit.label, "Create community");
    assert!(!submit.enabled, "no name yet");
    let effects = app.apply(add(AddGuildAction::Create));
    assert!(requests(&effects).is_empty(), "{effects:?}");

    app.apply(add(AddGuildAction::SetName("   ".to_owned())));
    let AddGuildBody::Create { submit, .. } = create(&app).body else {
        unreachable!()
    };
    assert!(!submit.enabled, "a blank name");
    app.apply(add(AddGuildAction::SetName("é".repeat(150))));
    let AddGuildBody::Create { name, .. } = create(&app).body else {
        unreachable!()
    };
    assert_eq!(name.chars().count(), 100);

    // An animated icon is refused with the original's words; a static one is kept.
    app.apply(add(AddGuildAction::SetIcon(Some(image(
        "dance.gif",
        "image/gif",
        1_000,
    )))));
    let AddGuildBody::Create {
        icon, icon_error, ..
    } = create(&app).body
    else {
        unreachable!()
    };
    assert_eq!(icon, None);
    let error = icon_error.expect("refused");
    assert_eq!(error.title, "Image couldn't be used");
    assert_eq!(
        error.message,
        "Animated icons are not supported when creating a new community. Use a static image."
    );
    app.apply(add(AddGuildAction::SetIcon(Some(image(
        "huge.png",
        "image/png",
        11 * 1024 * 1024,
    )))));
    let AddGuildBody::Create { icon_error, .. } = create(&app).body else {
        unreachable!()
    };
    assert_eq!(
        icon_error.expect("refused").message,
        "Icon file is too large. Choose a file smaller than 10MB."
    );
    let png = image("icon.png", "image/png", 2_000);
    app.apply(add(AddGuildAction::SetIcon(Some(png.clone()))));
    app.apply(add(AddGuildAction::SetName("Weekend club".to_owned())));
    let AddGuildBody::Create {
        icon,
        icon_error,
        icon_button,
        remove_icon,
        submit,
        ..
    } = create(&app).body
    else {
        unreachable!()
    };
    assert_eq!(icon, Some(png.clone()));
    assert_eq!(icon_error, None);
    assert_eq!(icon_button, "Change icon");
    assert_eq!(remove_icon.as_deref(), Some("Remove icon"));
    assert!(submit.enabled);

    let effects = app.apply(add(AddGuildAction::Create));
    let made: Vec<_> = requests(&effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::CreateGuild {
                name,
                icon,
                template: None,
            } => Some((name, icon)),
            _ => None,
        })
        .collect();
    assert_eq!(made, [("Weekend club".to_owned(), Some(png))]);
    let AddGuildBody::Create {
        submit, submitting, ..
    } = create(&app).body
    else {
        unreachable!()
    };
    assert!(submitting);
    assert!(!submit.enabled);
    app.apply(CoreEvent::Api(ApiResult::GuildCreated(Box::new(
        created_guild(),
    ))));
    assert!(add_guild(&app).modal.is_none(), "created: the modal closes");

    // A refused create keeps the form and says why.
    app.apply(add(AddGuildAction::Open(AddGuildStep::Create)));
    app.apply(add(AddGuildAction::SetName("Again".to_owned())));
    let effects = app.apply(add(AddGuildAction::Create));
    let (id, _) = requests(&effects).into_iter().next().expect("create");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("MAX_GUILDS".to_owned()),
            message: "Maximum number of guilds reached".to_owned(),
        },
    });
    let AddGuildBody::Create {
        name_error,
        submitting,
        ..
    } = create(&app).body
    else {
        unreachable!()
    };
    assert!(!submitting);
    assert_eq!(
        name_error.as_deref(),
        Some("Maximum number of guilds reached")
    );

    // Back returns to the landing view with an empty form.
    app.apply(add(AddGuildAction::Back));
    assert_eq!(
        add_guild(&app).modal.expect("open").step,
        AddGuildStep::Landing
    );
    app.apply(add(AddGuildAction::Close));
    assert!(add_guild(&app).modal.is_none());

    // Join: by link through the accept flow of Daily use 16a.
    app.apply(add(AddGuildAction::Open(AddGuildStep::Join)));
    let join = add_guild(&app).modal.expect("open");
    assert_eq!(join.title, "Join a community");
    let AddGuildBody::Join {
        text,
        label,
        submit,
        ..
    } = &join.body
    else {
        panic!("{join:?}")
    };
    assert_eq!(text, "Enter the invite link to join a community.");
    assert_eq!(label, "Invite link");
    assert_eq!(submit.label, "Join community");
    assert!(!submit.enabled);

    app.apply(add(AddGuildAction::SetInviteLink(format!(
        "  {}",
        "x".repeat(120)
    ))));
    let AddGuildBody::Join { value, .. } = add_guild(&app).modal.expect("open").body else {
        unreachable!()
    };
    assert_eq!(value.chars().count(), 100);

    let guild_invite: InviteResponse = serde_json::from_str(INVITE_GUILD).expect("fixture");
    let code = guild_invite.code.clone();
    app.apply(add(AddGuildAction::SetInviteLink(format!(
        "https://fluxer.forked.io/invite/{code}"
    ))));
    let effects = app.apply(add(AddGuildAction::Join));
    let fetched: Vec<_> = requests(&effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::FetchInvite { code } => Some(code),
            _ => None,
        })
        .collect();
    assert_eq!(fetched, std::slice::from_ref(&code));
    let effects = app.apply(CoreEvent::Api(ApiResult::Invite {
        code: code.clone(),
        invite: Box::new(guild_invite.clone()),
    }));
    assert!(
        requests(&effects).iter().any(
            |(_, req)| matches!(req, ApiRequest::AcceptInvite { code: asked } if *asked == code)
        ),
        "{effects:?}"
    );
    assert!(add_guild(&app).modal.is_some(), "open until joined");
    app.apply(CoreEvent::Api(ApiResult::InviteAccepted {
        code: code.clone(),
        invite: Box::new(guild_invite),
    }));
    assert!(add_guild(&app).modal.is_none(), "joined: the modal closes");
    assert_eq!(app.ui.selected_guild, Some(FORKED));

    // A raw code is used as it is.
    app.apply(add(AddGuildAction::Open(AddGuildStep::Join)));
    app.apply(add(AddGuildAction::SetInviteLink(" abc123 ".to_owned())));
    let effects = app.apply(add(AddGuildAction::Join));
    assert!(
        requests(&effects)
            .iter()
            .any(|(_, req)| matches!(req, ApiRequest::FetchInvite { code } if code == "abc123")),
        "{effects:?}"
    );
}

#[test]
fn leave_guild_owner_hidden_and_confirm() {
    let mut app = app();

    // The owner cannot leave: no item, and the action does nothing.
    assert!(!invites::can_leave_guild(&app, MY_GUILD));
    let effects = app.apply(user(UserAction::LeaveGuild {
        guild_id: MY_GUILD,
        confirmed: false,
    }));
    assert!(requests(&effects).is_empty());
    assert_eq!(app.chat.confirm, None);
    // Nor a guild the user is not in.
    assert!(!invites::can_leave_guild(&app, FORKED));

    // A member asks first; no Shift bypass exists (the action has no such flag).
    assert!(invites::can_leave_guild(&app, ADA_GUILD));
    let effects = app.apply(user(UserAction::LeaveGuild {
        guild_id: ADA_GUILD,
        confirmed: false,
    }));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::LeaveGuild {
            guild_id: ADA_GUILD
        })
    );
    assert_eq!(LEAVE_COMMUNITY_TITLE, "Leave community");
    assert_eq!(
        LEAVE_COMMUNITY_BODY,
        "Leave this community? You won't see its messages anymore."
    );
    app.apply(user(UserAction::CloseConfirm));
    assert_eq!(app.chat.confirm, None);

    // Confirmed: `DELETE /users/@me/guilds/{id}`, never with `delete_messages` (spec §13).
    app.apply(user(UserAction::LeaveGuild {
        guild_id: ADA_GUILD,
        confirmed: false,
    }));
    let effects = app.apply(user(UserAction::LeaveGuild {
        guild_id: ADA_GUILD,
        confirmed: true,
    }));
    let left: Vec<_> = requests(&effects)
        .into_iter()
        .filter_map(|(id, req)| match req {
            ApiRequest::LeaveGuild {
                guild_id,
                delete_messages,
            } => Some((id, guild_id, delete_messages)),
            _ => None,
        })
        .collect();
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].1, left[0].2), (ADA_GUILD, false));
    assert_eq!(app.chat.confirm, None, "the answer closes the confirm");

    // A refusal: the original's error modal, and the guild stays.
    app.apply(CoreEvent::EffectFailed {
        id: left[0].0,
        error: http(500),
    });
    let error = invites::invite_accept_modal(&app)
        .error
        .expect("the error modal");
    assert_eq!(error.title, "Failed to leave community");
    assert_eq!(
        error.message,
        "Couldn't leave right now. Try again in a moment."
    );
    assert!(app.guilds.by_id.contains_key(&ADA_GUILD));
    app.apply(invite(InviteAction::Close));
    assert!(invites::invite_accept_modal(&app).error.is_none());
}

#[test]
fn leave_guild_selected_goes_to_dms() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(MY_GUILD))));
    app.apply(user(UserAction::SelectChannel(TEXT)));

    // Leaving a guild that is not selected keeps the selection.
    app.apply(user(UserAction::LeaveGuild {
        guild_id: ADA_GUILD,
        confirmed: true,
    }));
    app.apply(CoreEvent::Api(ApiResult::GuildLeft {
        guild_id: ADA_GUILD,
    }));
    assert!(!app.guilds.by_id.contains_key(&ADA_GUILD));
    assert!(!app.channels.by_id.contains_key(&ADA_GENERAL));
    assert_eq!(app.ui.selected_guild, Some(MY_GUILD));
    assert_eq!(app.ui.selected_channel, Some(TEXT));
    assert_eq!(app.invites.toast.as_deref(), Some("Left community"));

    // Leaving the selected guild goes to the DMs.
    let mut app = self::app();
    app.apply(user(UserAction::SelectGuild(None)));
    app.apply(user(UserAction::SelectChannel(DM_WITH_ADA)));
    app.apply(user(UserAction::SelectGuild(Some(ADA_GUILD))));
    app.apply(user(UserAction::SelectChannel(ADA_GENERAL)));
    app.apply(user(UserAction::LeaveGuild {
        guild_id: ADA_GUILD,
        confirmed: true,
    }));
    app.apply(CoreEvent::Api(ApiResult::GuildLeft {
        guild_id: ADA_GUILD,
    }));
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, Some(DM_WITH_ADA));
    assert!(!app.guilds.by_id.contains_key(&ADA_GUILD));

    // The `GUILD_DELETE` that follows changes nothing more.
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildDelete {
        id: ADA_GUILD,
        unavailable: false,
    }));
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, Some(DM_WITH_ADA));
}

#[test]
fn create_selects_system_channel() {
    // The REST answer first: the guild opens on its system channel once it is in the store.
    let mut app = app();
    app.apply(add(AddGuildAction::Open(AddGuildStep::Create)));
    app.apply(add(AddGuildAction::SetName("Forked".to_owned())));
    app.apply(add(AddGuildAction::Create));
    app.apply(CoreEvent::Api(ApiResult::GuildCreated(Box::new(
        created_guild(),
    ))));
    assert_ne!(app.ui.selected_guild, Some(FORKED), "not in the store yet");
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        forked_guild_create(),
    ))));
    assert_eq!(app.ui.selected_guild, Some(FORKED));
    assert_eq!(app.ui.selected_channel, Some(FORKED_GENERAL));
    // Another `GUILD_CREATE` of it later does not select it again.
    app.apply(user(UserAction::SelectGuild(Some(MY_GUILD))));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        forked_guild_create(),
    ))));
    assert_eq!(app.ui.selected_guild, Some(MY_GUILD));

    // The `GUILD_CREATE` first: the answer selects at once.
    let mut app = self::app();
    app.apply(add(AddGuildAction::Open(AddGuildStep::Create)));
    app.apply(add(AddGuildAction::SetName("Forked".to_owned())));
    app.apply(add(AddGuildAction::Create));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        forked_guild_create(),
    ))));
    assert_ne!(app.ui.selected_guild, Some(FORKED));
    app.apply(CoreEvent::Api(ApiResult::GuildCreated(Box::new(
        created_guild(),
    ))));
    assert_eq!(app.ui.selected_guild, Some(FORKED));
    assert_eq!(app.ui.selected_channel, Some(FORKED_GENERAL));

    // A guild someone else created is never selected.
    let mut app = self::app();
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        forked_guild_create(),
    ))));
    assert_eq!(app.ui.selected_guild, None);
}

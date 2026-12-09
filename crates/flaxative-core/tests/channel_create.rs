//! Creating channels and categories (#663): who may open the modals, the browser's checks,
//! the request, the refusals shown under the name, and the new channel opening once its
//! `CHANNEL_CREATE` is in, whichever of it and the answer comes first
//! (`ChannelCreateModal.tsx`, `CategoryCreateModal.tsx`, `ChannelCreateModalUtils.ts`).

use flaxative_core::channel_create::{
    self, CreateKind, ENTER_A_URL, FILL_OUT_THIS_FIELD, UNEXPECTED_ERROR, create_modal,
};
use flaxative_core::menus::{self, MenuItemKind, MenuModel};
use flaxative_core::selectors::sidebar::ChannelIcon;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, ChannelCreateAction, CoreConfig, CoreError, CoreEvent,
    Effect, EffectId, UserAction,
};
use fluxer_proto::models::GuildChannelCreate;
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, GuildReadyData, LoginResponse, ReadyPayload, Snowflake,
    WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");

/// The `READY` guild, owned by the user, with threads; its category "Lobby".
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Ada's guild, where `@everyone` may not manage channels, and a category of it.
const ADA_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_393);
const ADA_CATEGORY: Snowflake = Snowflake(1_554_247_000_000_000_009);
/// What the server makes.
const NEW: Snowflake = Snowflake(1_570_000_000_000_000_100);

fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    let frame: Value = serde_json::from_str(GUILD_CREATE).expect("guild_create fixture");
    let ada: GuildReadyData = serde_json::from_value(frame["d"].clone()).expect("guild");
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(ada))));
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        channel(ADA_CATEGORY, ADA_GUILD, 4, "Ada's", None),
    ))));
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    app.apply(user(UserAction::SelectChannel(GENERAL)));
    app
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn act(app: &mut App, action: ChannelCreateAction) -> Vec<Effect> {
    app.apply(user(UserAction::ChannelCreate(action)))
}

fn channel(
    id: Snowflake,
    guild: Snowflake,
    kind: u16,
    name: &str,
    parent: Option<Snowflake>,
) -> Channel {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "guild_id": guild.to_string(),
        "name": name,
        "type": kind,
        "position": 9,
        "parent_id": parent.map(|p| p.to_string()),
        "permission_overwrites": [],
    }))
    .expect("channel")
}

/// The one `POST /guilds/{id}/channels` among `effects`.
fn request(effects: &[Effect]) -> (EffectId, Snowflake, GuildChannelCreate) {
    let found: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::CreateGuildChannel { guild_id, request },
            } => Some((*id, *guild_id, request.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(found.len(), 1, "{effects:?}");
    found.into_iter().next().unwrap()
}

fn no_request(effects: &[Effect]) {
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::CreateGuildChannel { .. },
                ..
            }
        )),
        "{effects:?}"
    );
}

fn ids(menu: &MenuModel) -> Vec<&str> {
    menu.groups
        .iter()
        .flatten()
        .map(|item| item.id.as_str())
        .collect()
}

fn action_of(menu: &MenuModel, id: &str) -> UserAction {
    let item = menu
        .groups
        .iter()
        .flatten()
        .find(|item| item.id.as_str() == id)
        .unwrap_or_else(|| panic!("no {id} in {:?}", ids(menu)));
    match &item.kind {
        MenuItemKind::Action(action) => action.clone(),
        other => panic!("{id} is {other:?}"),
    }
}

#[test]
fn menus_offer_create_rows_only_with_manage_channels() {
    let app = app();
    let guild = menus::guild(&app, GUILD);
    let rows = ids(&guild);
    let at = rows
        .iter()
        .position(|id| *id == "create-channel")
        .expect("create-channel");
    assert_eq!(rows[at + 1], "create-category");
    // In the first group, after "Invite members" (`GuildMenuData.tsx` `quickActions`).
    assert_eq!(
        &guild.groups[0][guild.groups[0].len() - 2..]
            .iter()
            .map(|i| i.id.as_str())
            .collect::<Vec<_>>(),
        &["create-channel", "create-category"]
    );
    assert!(!ids(&menus::guild(&app, ADA_GUILD)).contains(&"create-channel"));
    assert!(!ids(&menus::guild(&app, ADA_GUILD)).contains(&"create-category"));

    // The channel list's empty area (`ChannelListContextMenu.tsx`).
    let list = menus::channel_list(&app, GUILD);
    let groups: Vec<Vec<&str>> = list
        .groups
        .iter()
        .map(|group| group.iter().map(|item| item.id.as_str()).collect())
        .collect();
    assert_eq!(
        groups,
        [
            vec!["hide-muted-channels"],
            vec!["create-channel", "create-category"],
            vec!["invite-people"],
        ]
    );
    let ada = menus::channel_list(&app, ADA_GUILD);
    assert!(!ids(&ada).contains(&"create-channel"));
    assert_eq!(ids(&ada)[0], "hide-muted-channels");
    assert!(menus::channel_list(&app, Snowflake(1)).is_empty());

    assert!(matches!(
        action_of(&list, "create-channel"),
        UserAction::ChannelCreate(ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: None
        })
    ));
    assert!(matches!(
        action_of(&guild, "create-category"),
        UserAction::ChannelCreate(ChannelCreateAction::OpenCategory { guild_id: GUILD })
    ));
    assert!(channel_create::can_create_in_category(&app, LOBBY));
    assert!(!channel_create::can_create_in_category(&app, ADA_CATEGORY));
    // Not a category.
    assert!(!channel_create::can_create_in_category(&app, GENERAL));
}

#[test]
fn open_refused_without_manage_channels() {
    let mut app = app();
    act(
        &mut app,
        ChannelCreateAction::Open {
            guild_id: ADA_GUILD,
            parent_id: None,
        },
    );
    assert!(create_modal(&app).is_none());
    act(
        &mut app,
        ChannelCreateAction::OpenCategory {
            guild_id: ADA_GUILD,
        },
    );
    assert!(create_modal(&app).is_none());
    act(
        &mut app,
        ChannelCreateAction::Open {
            guild_id: ADA_GUILD,
            parent_id: Some(ADA_CATEGORY),
        },
    );
    assert!(create_modal(&app).is_none());
    // A category of another guild.
    act(
        &mut app,
        ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: Some(ADA_CATEGORY),
        },
    );
    assert!(create_modal(&app).is_none());
    // Typing into no modal does nothing.
    let effects = act(&mut app, ChannelCreateAction::Submit);
    no_request(&effects);
}

#[test]
fn channel_modal_defaults_and_types() {
    let mut app = app();
    act(
        &mut app,
        ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: Some(LOBBY),
        },
    );
    let modal = create_modal(&app).expect("open");
    assert_eq!(
        modal.kind,
        CreateKind::Channel {
            parent_id: Some(LOBBY)
        }
    );
    assert_eq!(modal.title, "Create channel");
    assert_eq!(modal.type_label, "Channel type");
    assert_eq!(modal.submit, "Create channel");
    assert_eq!(modal.cancel, "Cancel");
    assert_eq!(modal.name.label, "Channel name");
    assert_eq!(modal.name.placeholder, "new-channel");
    assert_eq!(modal.name_icon, Some(ChannelIcon::Text));
    assert!(modal.url.is_none());
    // The guild has threads: forum and media come last.
    let types: Vec<(ChannelType, &str, &str, bool)> = modal
        .types
        .iter()
        .map(|option| {
            (
                option.kind,
                option.name,
                option.description,
                option.selected,
            )
        })
        .collect();
    assert_eq!(
        types,
        [
            (
                ChannelType::GuildText,
                "Text",
                "Send messages, images, GIFs and emoji",
                true
            ),
            (
                ChannelType::GuildVoice,
                "Voice",
                "Hang out with voice, video and screen share",
                false
            ),
            (
                ChannelType::GuildAnnouncement,
                "Announcement",
                "Post updates other communities can follow",
                false
            ),
            (
                ChannelType::GuildLink,
                "Link",
                "Shortcut to an external website",
                false
            ),
            (
                ChannelType::GuildForum,
                "Forum",
                "Posts organized by topic and tags",
                false
            ),
            (
                ChannelType::GuildMedia,
                "Media",
                "Posts built around images and videos",
                false
            ),
        ]
    );
    // A link channel asks for its URL; the name's icon follows the type.
    act(
        &mut app,
        ChannelCreateAction::SetType(ChannelType::GuildLink),
    );
    let modal = create_modal(&app).unwrap();
    assert_eq!(modal.name_icon, Some(ChannelIcon::Link));
    let url = modal.url.expect("a URL field");
    assert_eq!((url.label, url.placeholder), ("URL", "https://example.com"));
    // A type the modal does not offer is ignored.
    act(
        &mut app,
        ChannelCreateAction::SetType(ChannelType::GuildCategory),
    );
    assert_eq!(
        app.channel_create.modal.as_ref().unwrap().channel_type,
        ChannelType::GuildLink
    );
    // Without threads there is no forum nor media.
    assert_eq!(channel_create::channel_types(false).len(), 4);

    // The name keeps 100 characters (`maxLength`).
    act(&mut app, ChannelCreateAction::SetName("x".repeat(150)));
    assert_eq!(
        app.channel_create
            .modal
            .as_ref()
            .unwrap()
            .name
            .chars()
            .count(),
        100
    );

    act(&mut app, ChannelCreateAction::Close);
    assert!(create_modal(&app).is_none());
}

#[test]
fn category_modal_has_a_name_only() {
    let mut app = app();
    act(
        &mut app,
        ChannelCreateAction::OpenCategory { guild_id: GUILD },
    );
    let modal = create_modal(&app).expect("open");
    assert_eq!(modal.kind, CreateKind::Category);
    assert_eq!(modal.title, "Create category");
    assert_eq!(modal.submit, "Create category");
    assert!(modal.types.is_empty());
    assert_eq!(
        (modal.name.label, modal.name.placeholder),
        ("Name", "New category")
    );
    assert!(modal.name_icon.is_none());
    act(&mut app, ChannelCreateAction::SetName("Games".to_owned()));
    let (_, guild, body) = request(&act(&mut app, ChannelCreateAction::Submit));
    assert_eq!(guild, GUILD);
    assert_eq!(body, GuildChannelCreate::category("Games".to_owned()));
    // A category does not open: the modal closes, nothing is selected.
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        channel(NEW, GUILD, 4, "Games", None),
    ))));
    app.apply(CoreEvent::Api(ApiResult::GuildChannelCreated(Box::new(
        channel(NEW, GUILD, 4, "Games", None),
    ))));
    assert!(create_modal(&app).is_none());
    assert_eq!(app.ui.selected_channel, Some(GENERAL));
}

/// The browser checks the form before it is sent: a name is `required`, a link channel's
/// URL too, and `type="url"` wants a URL.
#[test]
fn validation_before_sending() {
    let mut app = app();
    act(
        &mut app,
        ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: None,
        },
    );
    no_request(&act(&mut app, ChannelCreateAction::Submit));
    assert_eq!(
        create_modal(&app).unwrap().name.error.as_deref(),
        Some(FILL_OUT_THIS_FIELD)
    );
    // Typing clears it.
    act(&mut app, ChannelCreateAction::SetName("Docs".to_owned()));
    assert_eq!(create_modal(&app).unwrap().name.error, None);

    act(
        &mut app,
        ChannelCreateAction::SetType(ChannelType::GuildLink),
    );
    no_request(&act(&mut app, ChannelCreateAction::Submit));
    assert_eq!(
        create_modal(&app).unwrap().url.unwrap().error.as_deref(),
        Some(FILL_OUT_THIS_FIELD)
    );
    act(
        &mut app,
        ChannelCreateAction::SetUrl("not a url".to_owned()),
    );
    no_request(&act(&mut app, ChannelCreateAction::Submit));
    assert_eq!(
        create_modal(&app).unwrap().url.unwrap().error.as_deref(),
        Some(ENTER_A_URL)
    );

    act(
        &mut app,
        ChannelCreateAction::SetUrl("https://example.com/docs".to_owned()),
    );
    let (_, _, body) = request(&act(&mut app, ChannelCreateAction::Submit));
    assert_eq!(body.r#type, ChannelType::GuildLink);
    assert_eq!(body.url.as_deref(), Some("https://example.com/docs"));
    assert_eq!(body.name, "Docs");
    // A whitespace name passes the browser (it is not empty); the server answers.
    let mut app = self::app();
    act(
        &mut app,
        ChannelCreateAction::OpenCategory { guild_id: GUILD },
    );
    act(&mut app, ChannelCreateAction::SetName("   ".to_owned()));
    let (_, _, body) = request(&act(&mut app, ChannelCreateAction::Submit));
    assert_eq!(body.name, "   ");
}

/// A custom emoji token travels verbatim in the create request (the server keeps it); the
/// 100 character limit never cuts one in half: a token the cut would split goes whole.
#[test]
fn a_name_emoji_token_travels_verbatim() {
    let token = "<:wave:1554247100000000001>";
    let mut app = app();
    act(
        &mut app,
        ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: None,
        },
    );
    act(
        &mut app,
        ChannelCreateAction::SetName(format!("{token} lobby")),
    );
    let (_, _, body) = request(&act(&mut app, ChannelCreateAction::Submit));
    assert_eq!(body.name, format!("{token} lobby"));

    let mut app = self::app();
    act(
        &mut app,
        ChannelCreateAction::OpenCategory { guild_id: GUILD },
    );
    act(
        &mut app,
        ChannelCreateAction::SetName(format!("{}{token}", "a".repeat(90))),
    );
    assert_eq!(
        create_modal(&app).expect("the modal").name.value,
        "a".repeat(90)
    );
}

/// A voice channel under a category, with the voice defaults; the answer closes the modal
/// but the channel is only opened once its `CHANNEL_CREATE` is in.
#[test]
fn answer_first_then_channel_create_opens_it() {
    let mut app = app();
    act(
        &mut app,
        ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: Some(LOBBY),
        },
    );
    act(
        &mut app,
        ChannelCreateAction::SetType(ChannelType::GuildVoice),
    );
    act(
        &mut app,
        ChannelCreateAction::SetName("Late night".to_owned()),
    );
    let effects = act(&mut app, ChannelCreateAction::Submit);
    let (_, guild, body) = request(&effects);
    assert_eq!(guild, GUILD);
    assert_eq!(
        body,
        GuildChannelCreate::channel(
            ChannelType::GuildVoice,
            "Late night".to_owned(),
            None,
            Some(LOBBY)
        )
    );
    assert!(create_modal(&app).unwrap().submitting);
    // A second press while it is out sends nothing.
    no_request(&act(&mut app, ChannelCreateAction::Submit));

    let created = channel(NEW, GUILD, 2, "Late night", Some(LOBBY));
    app.apply(CoreEvent::Api(ApiResult::GuildChannelCreated(Box::new(
        created.clone(),
    ))));
    assert!(create_modal(&app).is_none());
    // Not from the answer: the store does not have it yet, nothing opened.
    assert!(!app.channels.by_id.contains_key(&NEW));
    assert_eq!(app.ui.selected_channel, Some(GENERAL));

    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        created,
    ))));
    assert!(app.channels.by_id.contains_key(&NEW));
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(NEW));
}

/// The usual order on a live server: the dispatch comes before the answer.
#[test]
fn channel_create_first_then_answer_opens_it() {
    let mut app = app();
    // From the guild menu of another guild than the one shown: the new channel's guild opens.
    app.apply(user(UserAction::SelectGuild(None)));
    act(
        &mut app,
        ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: None,
        },
    );
    act(
        &mut app,
        ChannelCreateAction::SetName("Board Games".to_owned()),
    );
    let (_, _, body) = request(&act(&mut app, ChannelCreateAction::Submit));
    assert_eq!(body.r#type, ChannelType::GuildText);
    assert_eq!(body.parent_id, None);
    let created = channel(NEW, GUILD, 0, "board-games", None);
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        created.clone(),
    ))));
    // Someone else's channel arriving does not open anything either.
    assert_eq!(app.ui.selected_guild, None);
    app.apply(CoreEvent::Api(ApiResult::GuildChannelCreated(Box::new(
        created,
    ))));
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(NEW));
}

/// A link channel is created but not opened (`GUILD_TEXT_BASED_CHANNEL_TYPES` and the
/// thread-only types open); a `CHANNEL_CREATE` of another channel opens nothing.
#[test]
fn link_channel_does_not_open() {
    let mut app = app();
    act(
        &mut app,
        ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: None,
        },
    );
    act(
        &mut app,
        ChannelCreateAction::SetType(ChannelType::GuildLink),
    );
    act(&mut app, ChannelCreateAction::SetName("Docs".to_owned()));
    act(
        &mut app,
        ChannelCreateAction::SetUrl("https://example.com".to_owned()),
    );
    request(&act(&mut app, ChannelCreateAction::Submit));
    let created = channel(NEW, GUILD, 998, "Docs", None);
    app.apply(CoreEvent::Api(ApiResult::GuildChannelCreated(Box::new(
        created.clone(),
    ))));
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        created,
    ))));
    assert_eq!(app.ui.selected_channel, Some(GENERAL));
}

/// A refusal shows the server's message under the name and keeps the modal and what was
/// typed; without the API's body it is the generic error.
#[test]
fn server_errors_shown_under_the_name() {
    let refusals = [
        (
            CoreError::Http {
                status: 403,
                code: Some("MISSING_PERMISSIONS".to_owned()),
                message: "You don't have the permissions required to perform this action."
                    .to_owned(),
            },
            "You don't have the permissions required to perform this action.",
        ),
        (
            CoreError::Http {
                status: 400,
                code: Some("MAX_GUILD_CHANNELS".to_owned()),
                message: "You've reached the maximum of 500 community channels.".to_owned(),
            },
            "You've reached the maximum of 500 community channels.",
        ),
        (
            CoreError::Http {
                status: 400,
                code: Some("INVALID_FORM_BODY".to_owned()),
                message: "Name can't be empty after normalization.".to_owned(),
            },
            "Name can't be empty after normalization.",
        ),
        (
            CoreError::Http {
                status: 502,
                code: None,
                message: "Bad Gateway".to_owned(),
            },
            UNEXPECTED_ERROR,
        ),
        (
            CoreError::Network("connection reset".to_owned()),
            UNEXPECTED_ERROR,
        ),
    ];
    for (error, shown) in refusals {
        let mut app = app();
        act(
            &mut app,
            ChannelCreateAction::Open {
                guild_id: GUILD,
                parent_id: None,
            },
        );
        act(&mut app, ChannelCreateAction::SetName("x".to_owned()));
        let (id, _, _) = request(&act(&mut app, ChannelCreateAction::Submit));
        app.apply(CoreEvent::EffectFailed { id, error });
        let modal = create_modal(&app).expect("still open");
        assert_eq!(modal.name.error.as_deref(), Some(shown));
        assert_eq!(modal.name.value, "x");
        assert!(!modal.submitting);
        // It can be sent again.
        request(&act(&mut app, ChannelCreateAction::Submit));
        assert_eq!(create_modal(&app).unwrap().name.error, None);
    }
}

#[test]
fn logout_forgets_the_modal() {
    let mut app = app();
    act(
        &mut app,
        ChannelCreateAction::OpenCategory { guild_id: GUILD },
    );
    app.apply(user(UserAction::Logout));
    assert!(app.channel_create.modal.is_none());
}

/// "Private channel" (#776): "Next" opens "Add members or roles"; "Skip" while nothing is
/// picked; the request denies @everyone VIEW_CHANNEL and allows it to the picks and the user;
/// "Go back" returns to the details; a link channel cannot be private.
#[test]
fn private_channel_adds_members_or_roles() {
    use flaxative_core::admin::OverwriteTarget;
    use flaxative_core::channel_create::{CreateStep, private_overwrites};
    use fluxer_proto::Permissions;

    let mut app = app();
    let me = app.session.user().expect("logged in").id;
    act(
        &mut app,
        ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: None,
        },
    );
    assert_eq!(create_modal(&app).expect("open").private, Some(false));
    act(
        &mut app,
        ChannelCreateAction::SetType(ChannelType::GuildLink),
    );
    assert_eq!(create_modal(&app).expect("open").private, None);
    act(
        &mut app,
        ChannelCreateAction::SetType(ChannelType::GuildVoice),
    );
    act(&mut app, ChannelCreateAction::SetPrivate(true));
    act(&mut app, ChannelCreateAction::SetName("secret".to_owned()));
    let modal = create_modal(&app).expect("open");
    assert_eq!(modal.submit, "Next");
    assert_eq!(modal.name_icon, Some(ChannelIcon::VoiceLocked));

    no_request(&act(&mut app, ChannelCreateAction::Submit));
    let modal = create_modal(&app).expect("open");
    assert_eq!(modal.title, "Add members or roles");
    assert_eq!(modal.cancel, "Go back");
    assert_eq!(modal.submit, "Skip");
    let access = modal.access.expect("the access step");
    assert!(
        access
            .roles
            .iter()
            .all(|role| role.target != OverwriteTarget::Role(GUILD)),
        "@everyone is not offered: {access:?}"
    );

    act(&mut app, ChannelCreateAction::Back);
    let modal = create_modal(&app).expect("open");
    assert!(modal.access.is_none());
    assert_eq!(modal.name.value, "secret");
    act(&mut app, ChannelCreateAction::Submit);
    assert_eq!(
        app.channel_create.modal.as_ref().map(|form| form.step),
        Some(CreateStep::Access)
    );

    let picked = OverwriteTarget::Role(Snowflake(42));
    act(&mut app, ChannelCreateAction::ToggleAccess(picked, true));
    assert_eq!(create_modal(&app).expect("open").submit, "Create channel");
    let (_, guild_id, sent) = request(&act(&mut app, ChannelCreateAction::Submit));
    assert_eq!(guild_id, GUILD);
    assert_eq!(
        sent.permission_overwrites,
        private_overwrites(
            GUILD,
            ChannelType::GuildVoice,
            &[picked, OverwriteTarget::Member(me)]
        )
    );
    let everyone = &sent.permission_overwrites[0];
    assert_eq!((everyone.id, everyone.kind), (GUILD, 0));
    assert_eq!(everyone.deny, Permissions::VIEW_CHANNEL);
    assert_eq!(
        sent.permission_overwrites[1].allow,
        Permissions::VIEW_CHANNEL | Permissions::CONNECT
    );
    assert_eq!(sent.permission_overwrites[2].kind, 1);
}

/// Unchecking a pick removes it; a text channel's picks get VIEW_CHANNEL only.
#[test]
fn private_overwrites_of_a_text_channel() {
    use flaxative_core::admin::OverwriteTarget;
    use flaxative_core::channel_create::private_overwrites;
    use fluxer_proto::Permissions;

    let list = private_overwrites(
        GUILD,
        ChannelType::GuildText,
        &[OverwriteTarget::Member(Snowflake(7))],
    );
    assert_eq!(list.len(), 2);
    assert_eq!(list[1].allow, Permissions::VIEW_CHANNEL);
    assert_eq!((list[1].id, list[1].kind), (Snowflake(7), 1));

    let mut app = app();
    act(
        &mut app,
        ChannelCreateAction::Open {
            guild_id: GUILD,
            parent_id: None,
        },
    );
    act(&mut app, ChannelCreateAction::SetPrivate(true));
    act(&mut app, ChannelCreateAction::SetName("x".to_owned()));
    act(&mut app, ChannelCreateAction::Submit);
    let target = OverwriteTarget::Member(Snowflake(7));
    act(&mut app, ChannelCreateAction::ToggleAccess(target, true));
    act(&mut app, ChannelCreateAction::ToggleAccess(target, false));
    assert_eq!(create_modal(&app).expect("open").submit, "Skip");
    // The switch off again: a plain channel, no overrides.
    act(&mut app, ChannelCreateAction::Back);
    act(&mut app, ChannelCreateAction::SetPrivate(false));
    let (_, _, sent) = request(&act(&mut app, ChannelCreateAction::Submit));
    assert!(sent.permission_overwrites.is_empty());
}

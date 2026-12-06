//! DMs, group DMs and relationships (Text chat spec §6.2 "DMs", Text chat plan Task 19):
//! creating DMs and groups, the recipient cap, recipient events, closing, the group icon,
//! the DM list rows (#207's avatar cluster), the welcome sections and the friend picker.

use std::path::PathBuf;

use flaxative_core::chat::{DmRefusal, FilePurpose, FileRef, FileSource, FilesPicked, IconRefusal};
use flaxative_core::media_urls::Avatar;
use flaxative_core::selectors::{DmAvatar, DmWelcome, dm_row, dm_welcome, friend_picker};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, UserAction,
};
use fluxer_proto::models::{EditChannelRequest, Relationship, RelationshipType};
use fluxer_proto::{Channel, GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GROUP_DM: &str = include_str!("../../../fixtures/rest/group_dm.json");
const CHANNEL_DM: &str = include_str!("../../../fixtures/rest/channel_dm.json");
const RELATIONSHIPS: &str = include_str!("../../../fixtures/rest/relationships.json");
const RECIPIENT_ADD: &str = include_str!("../../../fixtures/gateway/channel_recipient_add.json");
const RECIPIENT_REMOVE: &str =
    include_str!("../../../fixtures/gateway/channel_recipient_remove.json");
const RELATIONSHIP_ADD: &str = include_str!("../../../fixtures/gateway/relationship_add.json");
const RELATIONSHIP_REMOVE: &str =
    include_str!("../../../fixtures/gateway/relationship_remove.json");

/// The logged-in user of the fixtures.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const BOB: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// The DM with Ada of the `READY` fixture.
const ADA_DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The group DM of `group_dm.json` (Ada and Bob, owned by the user).
const GROUP: Snowflake = Snowflake(1_554_246_065_299_914_760);
/// A guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn well_known() -> WellKnown {
    serde_json::from_str(WELL_KNOWN).expect("well_known fixture")
}

fn app_with(well_known: WellKnown) -> App {
    let mut app = new_app();
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

/// Logged in, `READY` received, and the group DM of `group_dm.json` known.
fn app() -> App {
    let mut app = app_with(well_known());
    app.apply(gateway_channel_create(group()));
    app
}

/// An instance whose group DMs hold at most `cap` members, the user included.
fn app_with_group_cap(cap: u32) -> App {
    let mut value: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    value["limits"]["rules"][0]["overrides"]["max_group_dm_recipients"] = json!(cap);
    let mut app = app_with(serde_json::from_value(value).expect("well_known"));
    app.apply(gateway_channel_create(group()));
    app
}

fn group() -> Channel {
    serde_json::from_str(GROUP_DM).expect("group_dm fixture")
}

fn gateway_channel_create(channel: Channel) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(channel)))
}

fn dispatch(app: &mut App, fixture: &str) -> Vec<Effect> {
    let frame: Value = serde_json::from_str(fixture).expect("dispatch fixture");
    let name = frame["t"].as_str().expect("dispatch name");
    let event = GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn requests(effects: &[Effect]) -> Vec<&ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req),
            _ => None,
        })
        .collect()
}

/// The one request of `effects`, besides the message loads of a channel being selected.
fn only_request(effects: &[Effect]) -> (flaxative_core::EffectId, ApiRequest) {
    let found: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::FetchMessages { .. },
                ..
            } => None,
            Effect::Api { id, req } => Some((*id, req.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(found.len(), 1, "{effects:?}");
    found.into_iter().next().expect("one request")
}

fn image(name: &str, content_type: &str, size: u64) -> FileRef {
    FileRef {
        id: 41,
        source: FileSource::Path(PathBuf::from(format!("/home/someone/{name}"))),
        name: name.to_owned(),
        size,
        content_type: content_type.to_owned(),
    }
}

fn ids(n: u64) -> Vec<Snowflake> {
    (0..n)
        .map(|i| Snowflake(1_554_241_000_000_000_000 + i))
        .collect()
}

#[test]
fn create_dm_one_vs_group() {
    // One recipient with a DM already open: it is selected, nothing is asked.
    let mut app = app();
    let effects = user(
        &mut app,
        UserAction::CreateDm {
            recipients: vec![ADA],
        },
    );
    // (Selecting it loads its messages.)
    assert!(
        requests(&effects)
            .iter()
            .all(|request| matches!(request, ApiRequest::FetchMessages { .. })),
        "{effects:?}"
    );
    assert_eq!(app.ui.selected_channel, Some(ADA_DM));
    assert_eq!(app.ui.selected_guild, None);

    // One recipient without a DM: `POST /users/@me/channels {recipient_id}`, then the DM is
    // the store's and selected.
    let effects = user(
        &mut app,
        UserAction::CreateDm {
            recipients: vec![BOB],
        },
    );
    let (_, request) = only_request(&effects);
    assert!(
        matches!(request, ApiRequest::OpenDm { recipient_id } if recipient_id == BOB),
        "{request:?}"
    );
    let mut dm: Channel = serde_json::from_str(CHANNEL_DM).expect("channel_dm fixture");
    dm.id = Snowflake(1_554_246_065_299_914_799);
    dm.recipients[0].id = BOB;
    app.apply(CoreEvent::Api(ApiResult::DmOpened(Box::new(dm.clone()))));
    assert!(app.channels.by_id.contains_key(&dm.id));
    assert_eq!(app.ui.selected_channel, Some(dm.id));

    // Several recipients: a group DM, with the user and duplicates left out.
    let effects = user(
        &mut app,
        UserAction::CreateDm {
            recipients: vec![ADA, BOB, ADA, ME],
        },
    );
    let (_, request) = only_request(&effects);
    match request {
        ApiRequest::CreateGroupDm(body) => assert_eq!(body.recipients, vec![ADA, BOB]),
        other => panic!("expected a group DM, got {other:?}"),
    }
    let mut created = group();
    created.id = Snowflake(1_554_246_065_299_914_800);
    app.apply(CoreEvent::Api(ApiResult::DmOpened(Box::new(
        created.clone(),
    ))));
    assert!(app.channels.by_id.contains_key(&created.id));
    assert_eq!(app.ui.selected_channel, Some(created.id));

    // Nobody (or only the user) asks nothing.
    assert!(user(&mut app, UserAction::CreateDm { recipients: vec![] }).is_empty());
    assert!(
        user(
            &mut app,
            UserAction::CreateDm {
                recipients: vec![ME]
            }
        )
        .is_empty()
    );
}

#[test]
fn recipient_cap() {
    // The default cap: 50 members, so at most 49 others in a new group.
    let mut app = app();
    let too_many = ids(50);
    let effects = user(
        &mut app,
        UserAction::CreateDm {
            recipients: too_many,
        },
    );
    assert!(requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.chat.dms.refusal,
        Some(DmRefusal::TooManyRecipients { max: 49 })
    );
    let effects = user(
        &mut app,
        UserAction::CreateDm {
            recipients: ids(49),
        },
    );
    assert!(matches!(
        requests(&effects).as_slice(),
        [ApiRequest::CreateGroupDm(body)] if body.recipients.len() == 49
    ));
    assert_eq!(app.chat.dms.refusal, None);

    // Adding to a group of three (the user, Ada, Bob) with a cap of five: two more fit,
    // members already in it are skipped.
    let mut app = app_with_group_cap(5);
    let mut wanted = vec![ADA];
    wanted.extend(ids(3));
    let effects = user(
        &mut app,
        UserAction::AddRecipients {
            channel_id: GROUP,
            users: wanted.clone(),
        },
    );
    let added: Vec<Snowflake> = requests(&effects)
        .into_iter()
        .map(|request| match request {
            ApiRequest::AddRecipient {
                channel_id,
                user_id,
            } => {
                assert_eq!(*channel_id, GROUP);
                *user_id
            }
            other => panic!("unexpected request {other:?}"),
        })
        .collect();
    assert_eq!(added, wanted[1..3].to_vec());
    assert_eq!(
        app.chat.dms.refusal,
        Some(DmRefusal::TooManyRecipients { max: 2 })
    );

    // The picker of a new group allows cap - 1; adding to the group allows what is left.
    assert_eq!(friend_picker(&app, "").max, 4);
    user(&mut app, UserAction::OpenFriendPicker(Some(GROUP)));
    assert_eq!(friend_picker(&app, "").max, 2);

    // Not a group DM: nothing.
    assert!(
        user(
            &mut app,
            UserAction::AddRecipients {
                channel_id: TEXT,
                users: vec![BOB],
            }
        )
        .is_empty()
    );
}

#[test]
fn recipient_events_update_channel() {
    let mut app = app();
    let recipients = |app: &App| -> Vec<Snowflake> {
        app.channels.by_id[&GROUP]
            .recipients
            .iter()
            .map(|user| user.id)
            .collect()
    };
    assert_eq!(recipients(&app), vec![ADA, BOB]);

    dispatch(&mut app, RECIPIENT_REMOVE);
    assert_eq!(recipients(&app), vec![ADA]);
    // Removing someone who is not there changes nothing.
    dispatch(&mut app, RECIPIENT_REMOVE);
    assert_eq!(recipients(&app), vec![ADA]);

    dispatch(&mut app, RECIPIENT_ADD);
    assert_eq!(recipients(&app), vec![ADA, BOB]);
    // An add for a member already there does not duplicate them.
    dispatch(&mut app, RECIPIENT_ADD);
    assert_eq!(recipients(&app), vec![ADA, BOB]);
    // The user who joined is known by name.
    assert_eq!(app.users.get(BOB).map(|u| u.username.as_str()), Some("bob"));

    // Events for a channel the client does not know are dropped.
    let mut frame: Value = serde_json::from_str(RECIPIENT_ADD).expect("fixture");
    frame["d"]["channel_id"] = json!("42");
    let event =
        GatewayEvent::from_dispatch("CHANNEL_RECIPIENT_ADD", frame["d"].clone()).expect("event");
    app.apply(CoreEvent::Gateway(event));
    assert!(!app.channels.by_id.contains_key(&Snowflake(42)));

    // Removing a member is the owner's: `DELETE /channels/{id}/recipients/{user}`.
    let effects = user(
        &mut app,
        UserAction::RemoveRecipient {
            channel_id: GROUP,
            user_id: BOB,
        },
    );
    assert!(matches!(
        requests(&effects).as_slice(),
        [ApiRequest::RemoveRecipient { channel_id, user_id }] if *channel_id == GROUP && *user_id == BOB
    ));
    // The answer removes them before the gateway says so.
    app.apply(CoreEvent::Api(ApiResult::RecipientRemoved {
        channel_id: GROUP,
        user_id: BOB,
    }));
    assert_eq!(recipients(&app), vec![ADA]);
    app.apply(CoreEvent::Api(ApiResult::RecipientAdded {
        channel_id: GROUP,
        user_id: BOB,
    }));
    assert_eq!(recipients(&app), vec![ADA, BOB]);

    // Someone else's group: the user may not remove members.
    let mut theirs = group();
    theirs.id = Snowflake(1_554_246_065_299_914_801);
    theirs.owner_id = Some(ADA);
    app.apply(gateway_channel_create(theirs.clone()));
    assert!(
        user(
            &mut app,
            UserAction::RemoveRecipient {
                channel_id: theirs.id,
                user_id: BOB,
            }
        )
        .is_empty()
    );
}

#[test]
fn close_dm_removes_on_success() {
    let mut app = app();
    user(&mut app, UserAction::SelectGuild(None));
    user(&mut app, UserAction::SelectChannel(ADA_DM));

    // A failure keeps the DM.
    let effects = user(
        &mut app,
        UserAction::CloseDm {
            channel_id: ADA_DM,
            confirmed: true,
        },
    );
    let (id, request) = only_request(&effects);
    assert!(matches!(request, ApiRequest::CloseChannel { channel_id } if channel_id == ADA_DM));
    assert!(app.channels.by_id.contains_key(&ADA_DM));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert!(app.channels.by_id.contains_key(&ADA_DM));
    assert!(app.chat.dms.error.is_some());

    // Success removes it, and it is no longer selected.
    let effects = user(
        &mut app,
        UserAction::CloseDm {
            channel_id: ADA_DM,
            confirmed: true,
        },
    );
    assert_eq!(requests(&effects).len(), 1);
    app.apply(CoreEvent::Api(ApiResult::ChannelClosed {
        channel_id: ADA_DM,
    }));
    assert!(!app.channels.by_id.contains_key(&ADA_DM));
    assert_ne!(app.ui.selected_channel, Some(ADA_DM));
    assert!(app.chat.dms.error.is_none());

    // Leaving a group is the same request.
    let effects = user(
        &mut app,
        UserAction::CloseDm {
            channel_id: GROUP,
            confirmed: true,
        },
    );
    assert!(matches!(
        requests(&effects).as_slice(),
        [ApiRequest::CloseChannel { channel_id }] if *channel_id == GROUP
    ));
    app.apply(CoreEvent::Api(ApiResult::ChannelClosed {
        channel_id: GROUP,
    }));
    assert!(!app.channels.by_id.contains_key(&GROUP));

    // A guild channel is not a DM.
    assert!(
        user(
            &mut app,
            UserAction::CloseDm {
                channel_id: TEXT,
                confirmed: false,
            }
        )
        .is_empty()
    );
}

#[test]
fn group_icon_data_uri_static_only() {
    let mut app = app();

    // A static image: the runtime reads it and sends it as a data URI with the name.
    let png = image("cat.png", "image/png", 200_000);
    let effects = user(
        &mut app,
        UserAction::EditGroupDm {
            channel_id: GROUP,
            name: Some("  Cats  ".to_owned()),
            icon: Some(Some(png.clone())),
        },
    );
    let (_, request) = only_request(&effects);
    match request {
        ApiRequest::EditGroupDmIcon {
            channel_id,
            name,
            icon,
        } => {
            assert_eq!(channel_id, GROUP);
            assert_eq!(name.as_deref(), Some("Cats"));
            assert_eq!(icon, png);
        }
        other => panic!("expected an icon edit, got {other:?}"),
    }

    // Animated formats are refused, as the original's picker does (no GIF, no APNG), with
    // their own error since Daily use 22a; other files as unsupported.
    for (refused, refusal) in [
        (image("cat.gif", "image/gif", 1000), IconRefusal::Animated),
        (image("cat.apng", "image/apng", 1000), IconRefusal::Animated),
        (
            image("notes.txt", "text/plain", 10),
            IconRefusal::Unsupported,
        ),
    ] {
        let effects = user(
            &mut app,
            UserAction::EditGroupDm {
                channel_id: GROUP,
                name: None,
                icon: Some(Some(refused)),
            },
        );
        assert!(requests(&effects).is_empty(), "{effects:?}");
        assert_eq!(app.chat.dms.refusal, Some(DmRefusal::Icon(refusal)));
    }
    // Over the avatar size limit (10 MiB).
    let effects = user(
        &mut app,
        UserAction::EditGroupDm {
            channel_id: GROUP,
            name: None,
            icon: Some(Some(image("big.png", "image/png", 10 * 1024 * 1024 + 1))),
        },
    );
    assert!(requests(&effects).is_empty());
    assert_eq!(
        app.chat.dms.refusal,
        Some(DmRefusal::Icon(IconRefusal::TooLarge {
            max: 10 * 1024 * 1024
        }))
    );

    // Removing the icon, keeping the name: `PATCH {name, icon: null}`; the current name
    // is always sent, a blank one clears it.
    let mut named = group();
    named.name = Some("Book club".to_owned());
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        named,
    ))));
    let effects = user(
        &mut app,
        UserAction::EditGroupDm {
            channel_id: GROUP,
            name: None,
            icon: Some(None),
        },
    );
    let (id, request) = only_request(&effects);
    match request {
        ApiRequest::EditChannel {
            channel_id,
            request,
        } => {
            assert_eq!(channel_id, GROUP);
            assert_eq!(
                request,
                EditChannelRequest {
                    name: Some("Book club".to_owned()),
                    icon: Some(None),
                }
            );
        }
        other => panic!("expected an edit, got {other:?}"),
    }
    assert_eq!(app.chat.dms.edits.get(&id), Some(&GROUP));
    let effects = user(
        &mut app,
        UserAction::EditGroupDm {
            channel_id: GROUP,
            name: Some("   ".to_owned()),
            icon: None,
        },
    );
    match only_request(&effects).1 {
        ApiRequest::EditChannel { request, .. } => {
            assert_eq!(
                request,
                EditChannelRequest {
                    name: None,
                    icon: None,
                }
            );
        }
        other => panic!("expected an edit, got {other:?}"),
    }
    // Names are cut to 100 characters.
    let long = "é".repeat(150);
    let effects = user(
        &mut app,
        UserAction::EditGroupDm {
            channel_id: GROUP,
            name: Some(long),
            icon: None,
        },
    );
    match only_request(&effects).1 {
        ApiRequest::EditChannel { request, .. } => {
            assert_eq!(request.name.map(|name| name.chars().count()), Some(100));
        }
        other => panic!("expected an edit, got {other:?}"),
    }

    // The answer is the edited channel, which replaces the store's.
    let mut edited = group();
    edited.name = Some("Cats".to_owned());
    edited.icon = Some("0123456789abcdef".to_owned());
    app.apply(CoreEvent::Api(ApiResult::ChannelEdited(Box::new(edited))));
    assert_eq!(app.channels.by_id[&GROUP].name.as_deref(), Some("Cats"));
    assert!(app.chat.dms.edits.is_empty());

    // The icon dialog: `GroupIcon` opens it, and a static image picked there is kept for
    // the group settings; anything else is refused.
    let effects = user(
        &mut app,
        UserAction::OpenFileDialog(flaxative_core::chat::FileDialog::GroupIcon {
            channel_id: GROUP,
        }),
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::OpenFileDialog(flaxative_core::chat::FileDialog::GroupIcon { channel_id })] if *channel_id == GROUP
    ));
    app.apply(CoreEvent::Files(FilesPicked {
        purpose: FilePurpose::GroupIcon { channel_id: GROUP },
        files: vec![image("cat.webp", "image/webp", 5000)],
    }));
    let picked = app.chat.dms.icon.as_ref().expect("icon kept");
    assert_eq!(picked.channel_id, GROUP);
    assert_eq!(picked.file.name, "cat.webp");
    app.apply(CoreEvent::Files(FilesPicked {
        purpose: FilePurpose::GroupIcon { channel_id: GROUP },
        files: vec![image("cat.gif", "image/gif", 5000)],
    }));
    assert_eq!(
        app.chat.dms.refusal,
        Some(DmRefusal::Icon(IconRefusal::Animated))
    );
    // A guild channel has no group icon.
    assert!(
        user(
            &mut app,
            UserAction::EditGroupDm {
                channel_id: TEXT,
                name: Some("x".to_owned()),
                icon: None,
            }
        )
        .is_empty()
    );
}

/// A recipient typing turns the DM row's status dot into the typing pill
/// (`DMListItem.tsx:130`, #383): the other user of a DM, any recipient of a group; the user
/// typing elsewhere does not count.
#[test]
fn dm_row_typing_follows_the_recipients() {
    let mut app = app();
    let typing = |channel: Snowflake, user: Snowflake| {
        CoreEvent::Gateway(GatewayEvent::TypingStart {
            channel_id: channel,
            user_id: user,
            timestamp: 1_794_492_130,
            guild_id: None,
        })
    };
    assert!(!dm_row(&app, ADA_DM).expect("DM row").typing);
    assert!(!dm_row(&app, GROUP).expect("group row").typing);

    app.apply(typing(ADA_DM, ADA));
    assert!(dm_row(&app, ADA_DM).expect("DM row").typing);
    assert!(!dm_row(&app, GROUP).expect("group row").typing);

    app.apply(typing(GROUP, BOB));
    assert!(dm_row(&app, GROUP).expect("group row").typing);

    // Someone who is not a recipient of the DM does not light it.
    let mut other = app_with(well_known());
    other.apply(typing(ADA_DM, BOB));
    assert!(!dm_row(&other, ADA_DM).expect("DM row").typing);
}

#[test]
fn dm_row_cluster_two_and_three() {
    let mut app = app();

    // A one-to-one DM: the other user's avatar and name.
    let row = dm_row(&app, ADA_DM).expect("DM row");
    assert_eq!(row.name, "Ada L.");
    assert!(matches!(row.avatar, DmAvatar::User(Avatar::Remote(_))));
    assert_eq!(row.subtext, None);
    assert!(!row.muted);

    // A group of the user, Ada and Bob without a name or icon: two avatars, the names of
    // the others (the group nickname first), newest id first, and the member count.
    let row = dm_row(&app, GROUP).expect("group row");
    assert_eq!(row.name, "Bobby, Ada L.");
    assert_eq!(row.subtext.as_deref(), Some("3 members"));
    match &row.avatar {
        DmAvatar::Cluster(avatars) => {
            assert_eq!(avatars.len(), 2);
            assert!(matches!(avatars[0], Avatar::Remote(_)));
            assert!(matches!(avatars[1], Avatar::Default(_)));
        }
        other => panic!("expected a cluster, got {other:?}"),
    }

    // Three or more others: three avatars.
    let mut big = group();
    let mut third = big.recipients[1].clone();
    third.id = Snowflake(1_554_240_000_000_000_004);
    third.username = "cy".to_owned();
    let mut fourth = third.clone();
    fourth.id = Snowflake(1_554_240_000_000_000_005);
    big.recipients.extend([third, fourth]);
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        big,
    ))));
    let row = dm_row(&app, GROUP).expect("group row");
    assert!(matches!(&row.avatar, DmAvatar::Cluster(avatars) if avatars.len() == 3));
    assert_eq!(row.subtext.as_deref(), Some("5 members"));

    // One other: that user and the user themselves.
    let mut small = group();
    small.recipients.truncate(1);
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        small,
    ))));
    let row = dm_row(&app, GROUP).expect("group row");
    assert!(matches!(&row.avatar, DmAvatar::Cluster(avatars) if avatars.len() == 2));
    assert_eq!(row.name, "Ada L.");
    assert_eq!(row.subtext.as_deref(), Some("2 members"));

    // Nobody else: the default group icon (an empty cluster) and "{name}'s Group".
    let mut alone = group();
    alone.recipients.clear();
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        alone,
    ))));
    let row = dm_row(&app, GROUP).expect("group row");
    assert!(matches!(&row.avatar, DmAvatar::Cluster(avatars) if avatars.is_empty()));
    assert_eq!(row.name, "Charlie's Group");
    assert_eq!(row.subtext.as_deref(), Some("1 member"));

    // A named group with an icon: its name and icon.
    let mut named = group();
    named.name = Some("Book club".to_owned());
    named.icon = Some("0123456789abcdef".to_owned());
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        named,
    ))));
    let row = dm_row(&app, GROUP).expect("group row");
    assert_eq!(row.name, "Book club");
    assert!(matches!(row.avatar, DmAvatar::GroupIcon(_)));

    // Unread follows the read state; a guild channel has no DM row.
    assert!(dm_row(&app, TEXT).is_none());

    // The welcome sections.
    match dm_welcome(&app, ADA_DM) {
        Some(DmWelcome::Dm {
            name,
            user_id,
            relationship,
            ..
        }) => {
            assert_eq!(name, "Ada L.");
            assert_eq!(user_id, ADA);
            assert_eq!(relationship, Some(RelationshipType::Friend));
        }
        other => panic!("expected a DM welcome, got {other:?}"),
    }
    match dm_welcome(&app, GROUP) {
        Some(DmWelcome::Group { name, can_add, .. }) => {
            assert_eq!(name, "Book club");
            assert!(can_add);
        }
        other => panic!("expected a group welcome, got {other:?}"),
    }
    assert!(dm_welcome(&app, TEXT).is_none());
}

#[test]
fn friend_picker_filters_friends_only() {
    let mut app = app();
    // `READY`: Ada is a friend.
    assert_eq!(
        app.social.relationships.get(&ADA).map(|r| r.r#type),
        Some(RelationshipType::Friend)
    );
    let names = |app: &App, query: &str| -> Vec<String> {
        friend_picker(app, query)
            .friends
            .into_iter()
            .map(|row| row.name)
            .collect()
    };
    assert_eq!(names(&app, ""), vec!["Ada L.".to_owned()]);

    // An incoming request is not a friend.
    dispatch(&mut app, RELATIONSHIP_ADD);
    assert_eq!(
        app.social.relationships.get(&BOB).map(|r| r.r#type),
        Some(RelationshipType::IncomingRequest)
    );
    assert_eq!(names(&app, ""), vec!["Ada L.".to_owned()]);
    dispatch(&mut app, RELATIONSHIP_REMOVE);
    assert!(!app.social.relationships.contains_key(&BOB));

    // Bob accepted: an update makes him a friend.
    let mut bob: Relationship = serde_json::from_value(
        serde_json::from_str::<Value>(RELATIONSHIP_ADD).expect("fixture")["d"].clone(),
    )
    .expect("relationship");
    bob.r#type = RelationshipType::Friend;
    app.apply(CoreEvent::Gateway(GatewayEvent::RelationshipUpdate(bob)));
    assert_eq!(names(&app, ""), vec!["Ada L.".to_owned(), "bob".to_owned()]);
    // The query matches the name, ignoring case.
    assert_eq!(names(&app, "BO"), vec!["bob".to_owned()]);
    assert!(names(&app, "zed").is_empty());

    // `GET /users/@me/relationships` replaces them all (Bob is an outgoing request there).
    // The nickname the user gave a friend is their name (`NicknameUtils.getNickname`), in
    // the picker and in the DM list.
    let list: Vec<Relationship> = serde_json::from_str(RELATIONSHIPS).expect("fixture");
    app.apply(CoreEvent::Api(ApiResult::Relationships(list)));
    assert_eq!(names(&app, ""), vec!["Ada".to_owned()]);
    assert_eq!(
        dm_row(&app, ADA_DM).map(|row| row.name).as_deref(),
        Some("Ada")
    );

    // The picker for an existing group leaves its members out and keeps the selection.
    user(&mut app, UserAction::OpenFriendPicker(Some(GROUP)));
    assert!(names(&app, "").is_empty());
    user(&mut app, UserAction::OpenFriendPicker(None));
    user(&mut app, UserAction::ToggleFriendPick(ADA));
    let model = friend_picker(&app, "");
    assert_eq!(model.selected, vec![ADA]);
    assert!(model.friends[0].selected);
    user(&mut app, UserAction::ToggleFriendPick(ADA));
    assert!(friend_picker(&app, "").selected.is_empty());
    // Someone who is not a friend cannot be picked.
    user(&mut app, UserAction::ToggleFriendPick(BOB));
    assert!(friend_picker(&app, "").selected.is_empty());
    user(&mut app, UserAction::CloseFriendPicker);
    assert!(app.chat.dms.picker.is_none());

    // Logging out forgets them.
    user(&mut app, UserAction::Logout);
    assert!(app.social.relationships.is_empty());
}

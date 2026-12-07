//! Labels across accounts (multi-instance spec §8, §6.2; plan Task 30): the call panel shows
//! whichever account is in front, labelled with the owner's group when the owner is not in
//! front, its channel name bringing the owner forward; the incoming-call ring names the
//! account it rings on when there are several; the quick switcher draws the "Switch to" rows
//! after the channels.
//!
//! The scenes of the task are screenshot tests of `tests/screenshots.rs`, where the suite
//! looks for every golden (`tests/screenshot_suite.rs`).

use std::sync::Arc;

use flaxative_core::machine::{AccountBrief, AccountHealth};
use flaxative_core::voice::VoiceEvent;
use flaxative_core::{
    AccountKey, App, ClientAction, ClientEvent, ClientSnapshot, CoreConfig, CoreEvent,
    SwitcherAction, UserAction,
};
use flaxative_ui::app::{TestDaemon, window_input};
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::screens::main::calls::incoming;
use flaxative_ui::screens::main::{self, voice_panel};
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::{Local, Services, UiMessage};
use flaxative_video::FrameBus;
use iced::futures::future::BoxFuture;
use iced::keyboard::{self, Modifiers, key};
use iced::{Event, Point, Rectangle, event, mouse, window};
use tokio::sync::{mpsc, watch};

mod common;
mod headless;

use common::{
    ADA, CHARLIE, DM_ADA, GUILD, HANGOUT, app_with_history, call_create, client_with, dispatch,
    second_world_app, user, voice_state, voice_update,
};
use headless::Harness;

const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

/// The call panel's channel line for #Hangout of Forked.
const HANGOUT_LINE: &str = "Hangout / Forked";

struct NoFiles;

impl SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<flaxative_core::voice::SoundBytes, FileError>> {
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

/// A shell booted on `client`, with what it sends.
struct Booted {
    daemon: TestDaemon,
    sent: mpsc::Receiver<ClientEvent>,
    _snapshots: watch::Sender<Arc<ClientSnapshot>>,
}

impl Booted {
    fn new(client: ClientSnapshot) -> Self {
        let (snapshots_tx, snapshots) = watch::channel(Arc::new(client));
        let (events, sent) = mpsc::channel(256);
        let services = Services::new(Arc::new(NoFiles), FrameBus::new());
        let daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
        let mut booted = Self {
            daemon,
            sent,
            _snapshots: snapshots_tx,
        };
        // What booting sent is not what the tests are about.
        let _ = booted.drain();
        booted
    }

    fn show(&mut self, client: ClientSnapshot) {
        self.daemon.update(UiMessage::Snapshot(Arc::new(client)));
    }

    /// The events sent since the last call, but the member list's row window, which the
    /// shell tells each account shown on its own (member list ranges, #195).
    fn drain(&mut self) -> Vec<ClientEvent> {
        let mut sent = Vec::new();
        while let Ok(event) = self.sent.try_recv() {
            if !matches!(
                event,
                ClientEvent::Account(
                    _,
                    flaxative_core::CoreEvent::User(
                        flaxative_core::UserAction::MemberListViewport { .. }
                    )
                )
            ) {
                sent.push(event);
            }
        }
        sent
    }

    /// Every text the window draws, with its bounds.
    fn placed(&self) -> Vec<(String, Rectangle)> {
        let mut harness = Harness::new();
        let mut frame = harness.frame(self.daemon.view());
        harness.placed(&mut frame)
    }

    /// A left click at `at`, and what it published, fed back to the shell.
    fn click(&mut self, at: Point) -> Vec<UiMessage> {
        let mut harness = Harness::new();
        let mut frame = harness.frame(self.daemon.view());
        let published = harness.click(&mut frame, at, mouse::Button::Left);
        drop(frame);
        for message in published.clone() {
            self.daemon.update(message);
        }
        published
    }
}

/// `sent` is `expected` (`ClientEvent` has no `PartialEq`: compared as written out).
#[track_caller]
fn assert_sent(sent: Vec<ClientEvent>, expected: Vec<ClientEvent>) {
    assert_eq!(format!("{sent:?}"), format!("{expected:?}"));
}

/// `sent` without what laying the window out reports: where the shown chat scrolled to.
fn without_scrolls(sent: Vec<ClientEvent>) -> Vec<ClientEvent> {
    sent.into_iter()
        .filter(|event| {
            !matches!(
                event,
                ClientEvent::Account(_, CoreEvent::User(UserAction::ScrolledToOldest(_)))
            )
        })
        .collect()
}

/// Where `text` is drawn in `placed`; panics when it is not.
#[track_caller]
fn find(placed: &[(String, Rectangle)], text: &str) -> Rectangle {
    placed
        .iter()
        .find(|(placed, _)| placed == text)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("{text:?} is drawn: {placed:?}"))
}

fn drawn(placed: &[(String, Rectangle)], text: &str) -> bool {
    placed.iter().any(|(placed, _)| placed == text)
}

/// charlie on the fixtures' instance (`fluxer.example`) in #Hangout of Forked with ada,
/// the room up.
fn in_hangout() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    app.apply(CoreEvent::Gateway(dispatch(VOICE_SERVER_UPDATE)));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, "amber-kestrel"));
    voice_update(&mut app, voice_state(ADA, "brisk-marten"));
    app
}

/// `apps` with the account `front` (an index) in front, the call owned by account `owner`
/// (a key) as the client records it.
fn client_owned(apps: Vec<App>, front: usize, owner: Option<AccountKey>) -> ClientSnapshot {
    let mut client = client_with(apps, front);
    Arc::make_mut(&mut client.machine).voice.owner = owner;
    client
}

/// The call is charlie's on the first account; otto's second world is in front.
fn owner_behind() -> ClientSnapshot {
    client_owned(vec![in_hangout(), second_world_app()], 1, Some(key(1)))
}

/// With several accounts the call panel shows whichever account is in front (spec §8): when
/// the front account is not in the call, the owner's panel is drawn in its sidebar; when the
/// front account is the owner, its own panel is, as with one account.
#[test]
fn call_panel_visible_when_owner_not_in_front() {
    let client = owner_behind();
    let panel = voice_panel::elsewhere(&client).expect("the owner's panel");
    assert_eq!(panel.status, voice_panel::PanelStatus::Connected);
    assert_eq!(
        panel.channel,
        Some(voice_panel::ChannelSource {
            channel: "Hangout".to_owned(),
            guild: Some("Forked".to_owned()),
        })
    );
    assert_eq!(panel.owner.as_ref().map(|owner| owner.key), Some(key(1)));
    let booted = Booted::new(owner_behind());
    assert_eq!(booted.daemon.shown(), key(2));
    let placed = booted.placed();
    assert!(drawn(&placed, voice_panel::CONNECTED), "{placed:?}");
    assert!(drawn(&placed, HANGOUT_LINE), "{placed:?}");

    // The panel follows the account in voice when the client has not recorded an owner
    // yet (still connecting): the first account in rail order whose connection is anywhere.
    let connecting = client_owned(vec![second_world_app(), in_hangout()], 0, None);
    let panel = voice_panel::elsewhere(&connecting).expect("the panel of the account in voice");
    assert_eq!(panel.owner.as_ref().map(|owner| owner.key), Some(key(2)));

    // The owner in front: its own panel, drawn as with one account.
    let front = client_owned(vec![in_hangout(), second_world_app()], 0, Some(key(1)));
    assert_eq!(voice_panel::elsewhere(&front), None);
    let placed = Booted::new(front).placed();
    assert!(drawn(&placed, HANGOUT_LINE), "{placed:?}");

    // Nobody in voice: no panel anywhere.
    let idle = client_owned(
        vec![app_with_history(Vec::new()), second_world_app()],
        1,
        None,
    );
    assert_eq!(voice_panel::elsewhere(&idle), None);
    let placed = Booted::new(idle).placed();
    assert!(!drawn(&placed, voice_panel::CONNECTED), "{placed:?}");
}

/// The panel carries the owner's group label only when the owner is not in front (spec §8):
/// never with one account, never on the owner's own screen. The label is what the rail
/// calls the group.
#[test]
fn call_panel_label_only_when_owner_not_in_front() {
    // One account: today's panel, no label.
    let solo = client_owned(vec![in_hangout()], 0, Some(key(1)));
    assert_eq!(voice_panel::elsewhere(&solo), None);
    let own = voice_panel::model(&solo.accounts[0].1).expect("the panel");
    assert_eq!(own.owner, None);
    let placed = Booted::new(solo).placed();
    assert!(drawn(&placed, HANGOUT_LINE), "{placed:?}");
    assert!(!drawn(&placed, "fluxer.example"), "{placed:?}");

    // Two accounts, the owner in front: its own panel, no label.
    let front = client_owned(vec![in_hangout(), second_world_app()], 0, Some(key(1)));
    let own = voice_panel::model(&front.accounts[0].1).expect("the panel");
    assert_eq!(own.owner, None);

    // The owner behind: its group label, as the rail shows it.
    let client = owner_behind();
    let panel = voice_panel::elsewhere(&client).expect("the owner's panel");
    assert_eq!(
        panel.owner,
        Some(voice_panel::CallOwner {
            key: key(1),
            label: "fluxer.example".to_owned(),
        })
    );
    let rail = main::rail_model(&client);
    assert_eq!(
        rail.groups[0]
            .label
            .as_ref()
            .map(|(label, _)| label.as_str()),
        Some("fluxer.example")
    );
    // Drawn under the channel line: the rail's label is over the first group, at the top.
    let placed = Booted::new(owner_behind()).placed();
    let line = find(&placed, HANGOUT_LINE);
    let under = placed
        .iter()
        .filter(|(text, _)| text == "fluxer.example")
        .find(|(_, bounds)| bounds.y > line.y);
    assert!(
        under.is_some(),
        "the owner's label under the channel: {placed:?}"
    );

    // The client's own list names the group: the panel says the same.
    let mut listed = owner_behind();
    Arc::make_mut(&mut listed.machine).accounts = vec![
        AccountBrief {
            key: key(1),
            label: "home".to_owned(),
            tooltip: None,
            health: AccountHealth::Online,
            collapsed: false,
        },
        AccountBrief {
            key: key(2),
            label: "away".to_owned(),
            tooltip: None,
            health: AccountHealth::Online,
            collapsed: false,
        },
    ];
    let panel = voice_panel::elsewhere(&listed).expect("the owner's panel");
    assert_eq!(
        panel.owner.map(|owner| owner.label),
        Some("home".to_owned())
    );
}

/// Clicking the channel name of a call on another account brings the owner to the front
/// (spec §8), through the rail's path (`InAccount`); nothing else is done there. The
/// panel's disconnect leaves the call on the owner without bringing it forward.
#[test]
fn clicking_the_channel_name_brings_the_owner_forward() {
    let mut booted = Booted::new(owner_behind());
    let line = find(&booted.placed(), HANGOUT_LINE);
    let published = booted.click(line.center());
    assert!(
        published.iter().any(|message| matches!(
            message,
            UiMessage::Main(main::Message::InAccount(to, inner))
                if *to == key(1)
                    && **inner == main::Message::Voice(voice_panel::Message::GoToCall)
        )),
        "the click is the owner's: {published:?}"
    );
    assert_sent(
        without_scrolls(booted.drain()),
        vec![ClientEvent::Client(ClientAction::BringToFront(key(1)))],
    );
    // Once the owner is shown, nothing more is sent.
    booted.show(client_owned(
        vec![in_hangout(), second_world_app()],
        0,
        Some(key(1)),
    ));
    assert_eq!(booted.daemon.shown(), key(1));
    assert!(without_scrolls(booted.drain()).is_empty());

    // The disconnect of the owner's panel, from another account's screen: the owner leaves,
    // the front account stays in front.
    let mut booted = Booted::new(owner_behind());
    let owner = voice_panel::elsewhere(&owner_behind()).and_then(|panel| panel.owner);
    booted.daemon.update(UiMessage::Main(voice_panel::routed(
        owner.as_ref(),
        voice_panel::Message::Disconnect,
    )));
    assert_sent(
        booted.drain(),
        vec![ClientEvent::Account(
            key(1),
            CoreEvent::User(UserAction::LeaveVoice),
        )],
    );
    // The front account's own panel says its messages as before.
    assert_eq!(
        voice_panel::routed(None, voice_panel::Message::Disconnect),
        main::Message::Voice(voice_panel::Message::Disconnect)
    );
}

/// charlie on the fixtures' instance, rung by ada in their DM.
fn rung() -> App {
    let mut app = app_with_history(Vec::new());
    call_create(&mut app, &[ADA], &[CHARLIE]);
    app
}

/// A call that rings on any account shows (spec §8); its header names the account it rings
/// on only when the client has several. Its answer goes to that account, which stays where
/// it is.
#[test]
fn ring_names_the_account_only_with_several() {
    // One account: today's card.
    let solo = client_with(vec![rung()], 0);
    let (account, card) = incoming::client_model(&solo).expect("the ring");
    assert_eq!(account, key(1));
    assert_eq!(card.account, None);
    assert_eq!(incoming::header_text(None), incoming::INCOMING_CALL);
    assert_eq!(Some(card), incoming::model(&solo.accounts[0].1));
    let placed = Booted::new(solo).placed();
    assert!(drawn(&placed, incoming::INCOMING_CALL), "{placed:?}");

    // Two accounts, the ring on the one behind: named by its group label.
    let behind = || client_with(vec![rung(), second_world_app()], 1);
    let (account, card) = incoming::client_model(&behind()).expect("the ring");
    assert_eq!(account, key(1));
    assert_eq!(card.account.as_deref(), Some("fluxer.example"));
    let header = "Incoming call · fluxer.example";
    assert_eq!(incoming::header_text(card.account.as_deref()), header);
    let mut booted = Booted::new(behind());
    let placed = booted.placed();
    assert!(drawn(&placed, header), "{placed:?}");

    // Accept: the call is answered on that account; the front account stays in front.
    let accept = find(&placed, incoming::ACCEPT);
    let published = booted.click(Point::new(accept.center_x(), accept.y - 10.0 - 32.0));
    assert!(
        published.iter().any(|message| matches!(
            message,
            UiMessage::Main(main::Message::ForAccount(to, _)) if *to == key(1)
        )),
        "the answer is the ringing account's: {published:?}"
    );
    assert_sent(
        booted.drain(),
        vec![ClientEvent::Account(
            key(1),
            CoreEvent::User(UserAction::AcceptCall(DM_ADA)),
        )],
    );

    // Two accounts, the ring on the one in front: named too.
    let (_, card) =
        incoming::client_model(&client_with(vec![rung(), second_world_app()], 0)).expect("ring");
    assert_eq!(card.account.as_deref(), Some("fluxer.example"));

    // A long label is cut where the card's content ends.
    let long = incoming::header_text(Some(&"a-very-long-instance-name.".repeat(4)));
    assert!(long.starts_with("Incoming call · a-very-long"), "{long}");
    assert!(long.ends_with('…'), "{long}");
}

/// charlie's store with the quick switcher open, the client listing a second account
/// (`elsewhere.example`) besides charlie's in front.
fn switcher_with_two_accounts() -> App {
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    user(&mut app, UserAction::SelectChannel(common::GROUP_DM));
    let machine = Arc::make_mut(&mut app.machine);
    machine.front = Some(key(1));
    machine.accounts = vec![
        AccountBrief {
            key: key(1),
            label: "fluxer.example".to_owned(),
            tooltip: None,
            health: AccountHealth::Online,
            collapsed: false,
        },
        AccountBrief {
            key: key(2),
            label: "elsewhere.example".to_owned(),
            tooltip: None,
            health: AccountHealth::Online,
            collapsed: false,
        },
    ];
    user(&mut app, UserAction::Switcher(SwitcherAction::Open));
    app
}

/// The quick switcher draws the "Switch to" rows (spec §6.2) after the channels, the last
/// rows of the list; choosing one asks the client to bring that account forward.
#[test]
fn switcher_rows_drawn_after_the_channels() {
    let app = switcher_with_two_accounts();
    let model = flaxative_core::switcher::switcher(&app);
    let rows: Vec<&flaxative_core::switcher::SwitcherRow> = model
        .sections
        .iter()
        .flat_map(|section| section.rows.iter())
        .collect();
    let last = rows.last().expect("rows");
    assert_eq!(last.title, "Switch to elsewhere.example");
    assert!(rows.len() > 1, "channels before it");
    let mut local = Local::default();
    common::load_fixture_images(&app, &mut local);
    let mut harness = Harness::new();
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let placed = harness.placed(&mut frame);
    drop(frame);
    let switch = find(&placed, "Switch to elsewhere.example");
    for row in &rows[..rows.len() - 1] {
        if let Some((_, bounds)) = placed.iter().find(|(text, _)| *text == row.title) {
            assert!(
                bounds.y < switch.y,
                "{:?} is above the \"Switch to\" row: {placed:?}",
                row.title
            );
        }
    }

    // With one account there is none.
    let mut solo = switcher_with_two_accounts();
    Arc::make_mut(&mut solo.machine).accounts.truncate(1);
    let model = flaxative_core::switcher::switcher(&solo);
    assert!(
        model
            .sections
            .iter()
            .flat_map(|section| section.rows.iter())
            .all(|row| !row.title.starts_with(flaxative_core::switcher::SWITCH_TO))
    );

    // A click on it chooses it: the store hands the client the request to bring that
    // account forward (`flaxative_core::switcher`, plan Task 17).
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let published = harness.click(&mut frame, switch.center(), mouse::Button::Left);
    drop(frame);
    let index = rows.len() - 1;
    assert!(
        published.iter().any(|message| matches!(
            message,
            UiMessage::Main(main::Message::QuickSwitcher(
                main::quick_switcher::Message::Select(chosen)
            )) if *chosen == index
        )),
        "the click chooses the \"Switch to\" row: {published:?}"
    );
}

/// The soundboard button of a call on another account (spec §8; review of PR #1398): the
/// click brings the owner to the front and nothing more is sent yet; once the owner is
/// shown the popout opens there, anchored to the button, and the store is told, as a click
/// on the owner's own panel does.
#[test]
fn soundboard_on_another_accounts_panel_opens_on_the_owner() {
    let mut booted = Booted::new(owner_behind());
    let line = find(&booted.placed(), HANGOUT_LINE);
    // The media buttons are under the channel line and the owner's label.
    let mut harness = Harness::new();
    let mut found = None;
    'probe: for dy in (0u16..120).step_by(6) {
        for dx in (0u16..240).step_by(6) {
            let at = Point::new(
                line.x - 8.0 + f32::from(dx),
                line.y + line.height + f32::from(dy),
            );
            let mut frame = harness.frame(booted.daemon.view());
            let published = harness.click(&mut frame, at, mouse::Button::Left);
            drop(frame);
            let bounds = published.iter().find_map(|message| match message {
                UiMessage::Main(main::Message::InAccount(to, inner)) if *to == key(1) => {
                    match **inner {
                        main::Message::Voice(voice_panel::Message::OpenSoundboard(bounds)) => {
                            Some(bounds)
                        }
                        _ => None,
                    }
                }
                _ => None,
            });
            if let Some(bounds) = bounds {
                found = Some((published, bounds));
                break 'probe;
            }
        }
    }
    let (published, bounds) = found.expect("the owner's soundboard button is offered");
    for message in published {
        booted.daemon.update(message);
    }
    assert_sent(
        without_scrolls(booted.drain()),
        vec![ClientEvent::Client(ClientAction::BringToFront(key(1)))],
    );
    assert!(!booted.daemon.local().soundboard.open);

    // The owner shown: the popout opens there, above the button, and the store fetches the
    // sounds for that account.
    booted.show(client_owned(
        vec![in_hangout(), second_world_app()],
        0,
        Some(key(1)),
    ));
    assert_eq!(booted.daemon.shown(), key(1));
    assert_sent(
        without_scrolls(booted.drain()),
        vec![ClientEvent::Account(
            key(1),
            CoreEvent::User(UserAction::OpenSoundboard),
        )],
    );
    assert!(booted.daemon.local().soundboard.open);
    assert_eq!(booted.daemon.local().soundboard.anchor, Some(bounds));
}

/// The soundboard of a call on another account follows the owner's instance, not the shown
/// account's (#1407): the owner's panel has the button only when the owner's instance has
/// the soundboard, and a press from a view drawn before it was known brings the owner forward
/// but opens nothing there and tells its store nothing.
#[test]
fn soundboard_on_another_accounts_panel_follows_the_owners_instance() {
    use flaxative_core::SoundboardSupport;

    // The owner's instance has it; the shown one (the second world's discovery document has
    // no `features.soundboard`, and no probe answered) does not: the button is there.
    let client = owner_behind();
    assert!(!client.accounts[1].1.session.soundboard.is_supported());
    assert!(client.accounts[0].1.session.soundboard.is_supported());
    let panel = voice_panel::elsewhere(&client).expect("the owner's panel");
    assert!(panel.soundboard.is_some());
    let owner = panel.owner;

    // The owner's instance without it, the shown one with it: no button.
    let mut without = in_hangout();
    without.session.soundboard = SoundboardSupport::Unsupported;
    let mut with = second_world_app();
    with.session.soundboard = SoundboardSupport::Supported;
    let behind = || client_owned(vec![without.clone(), with.clone()], 1, Some(key(1)));
    let panel = voice_panel::elsewhere(&behind()).expect("the owner's panel");
    assert_eq!(panel.owner.as_ref().map(|owner| owner.key), Some(key(1)));
    assert!(panel.soundboard.is_none());

    // A press of the button from a view drawn before: the owner comes forward, and once it is
    // shown nothing opens and its store is not told.
    let mut booted = Booted::new(behind());
    let bounds = Rectangle::new(Point::new(100.0, 600.0), iced::Size::new(32.0, 32.0));
    booted.daemon.update(UiMessage::Main(voice_panel::routed(
        owner.as_ref(),
        voice_panel::Message::OpenSoundboard(bounds),
    )));
    assert_sent(
        without_scrolls(booted.drain()),
        vec![ClientEvent::Client(ClientAction::BringToFront(key(1)))],
    );
    booted.show(client_owned(vec![without, with], 0, Some(key(1))));
    assert_eq!(booted.daemon.shown(), key(1));
    assert!(without_scrolls(booted.drain()).is_empty());
    assert!(!booted.daemon.local().soundboard.open);
}

/// A key press, no widget taking it.
fn press(booted: &mut Booted, named: key::Named, code: key::Code, modifiers: Modifiers) {
    for pressed in [true, false] {
        let physical_key = key::Physical::Code(code);
        let key = keyboard::Key::Named(named);
        let event = Event::Keyboard(if pressed {
            keyboard::Event::KeyPressed {
                modified_key: key.clone(),
                key,
                physical_key,
                location: keyboard::Location::Standard,
                modifiers,
                text: None,
                repeat: false,
            }
        } else {
            keyboard::Event::KeyReleased {
                modified_key: key.clone(),
                key,
                physical_key,
                location: keyboard::Location::Standard,
                modifiers,
            }
        });
        if let Some(message) = window_input(event, event::Status::Ignored, window::Id::unique()) {
            booted.daemon.update(message);
        }
    }
}

/// The answer and decline keys follow the card (spec §8; review of PR #1398): a call that
/// rings on an account behind is answered (Ctrl+Enter) or declined (Escape) on that
/// account, the front account staying in front, as its card's buttons do.
#[test]
fn call_keys_answer_a_ring_on_another_account() {
    let behind = || client_with(vec![rung(), second_world_app()], 1);

    let mut booted = Booted::new(behind());
    assert_eq!(booted.daemon.shown(), key(2));
    press(
        &mut booted,
        key::Named::Enter,
        key::Code::Enter,
        Modifiers::CTRL,
    );
    assert_sent(
        without_scrolls(booted.drain()),
        vec![ClientEvent::Account(
            key(1),
            CoreEvent::User(UserAction::AcceptCall(DM_ADA)),
        )],
    );
    assert_eq!(booted.daemon.shown(), key(2));

    let mut booted = Booted::new(behind());
    press(
        &mut booted,
        key::Named::Escape,
        key::Code::Escape,
        Modifiers::empty(),
    );
    let sent = without_scrolls(booted.drain());
    let declined = format!(
        "{:?}",
        ClientEvent::Account(key(1), CoreEvent::User(UserAction::DeclineCall(DM_ADA)))
    );
    assert!(
        sent.iter().any(|event| format!("{event:?}") == declined),
        "declined on the ringing account: {sent:?}"
    );

    // Nothing rings: the answer key is not armed and sends nothing.
    let mut booted = Booted::new(client_with(
        vec![app_with_history(Vec::new()), second_world_app()],
        1,
    ));
    press(
        &mut booted,
        key::Named::Enter,
        key::Code::Enter,
        Modifiers::CTRL,
    );
    let sent = without_scrolls(booted.drain());
    assert!(
        !sent.iter().any(|event| matches!(
            event,
            ClientEvent::Account(_, CoreEvent::User(UserAction::AcceptCall(_)))
        )),
        "{sent:?}"
    );
}

/// `client` with an account being added (`a3`, a fresh login on the fixtures' instance)
/// shown beside its listed accounts.
fn adding(mut client: ClientSnapshot) -> ClientSnapshot {
    let instance = url::Url::parse("https://fluxer.example/").expect("instance URL");
    client.adding = Some((key(3), Arc::new(App::new(CoreConfig::new(instance)))));
    client
}

/// Beside the account being added (spec §6.3) the paths of this task follow the rule of a
/// press in the rail there (`Shell::leave_adding`): the adding is given up first, and
/// nothing reaches the account being added. The ring card of a listed account shows over
/// the add-account screen; its answer gives the adding up, then goes to the ringing account,
/// the front staying where it was (spec §6.2). Another account's call panel is not drawn
/// there; a press on it from a view drawn before the adding started gives the adding up,
/// as a rail press does. The call keys are not armed: the account being added is not logged
/// in.
#[test]
fn labels_paths_beside_the_account_being_added_give_the_adding_up_first() {
    // The ring on a1, behind a2, while a3 is being added: its card shows, named.
    let ring_behind = || adding(client_with(vec![rung(), second_world_app()], 1));
    let mut booted = Booted::new(ring_behind());
    assert_eq!(booted.daemon.shown(), key(3), "the adding is shown");
    let placed = booted.placed();
    assert!(
        drawn(&placed, "Incoming call · fluxer.example"),
        "{placed:?}"
    );
    let accept = find(&placed, incoming::ACCEPT);
    let published = booted.click(Point::new(accept.center_x(), accept.y - 10.0 - 32.0));
    assert!(
        published.iter().any(|message| matches!(
            message,
            UiMessage::Main(main::Message::ForAccount(to, _)) if *to == key(1)
        )),
        "the answer is the ringing account's: {published:?}"
    );
    assert_sent(
        booted.drain(),
        vec![
            ClientEvent::Client(ClientAction::CancelAdding),
            ClientEvent::Account(key(1), CoreEvent::User(UserAction::AcceptCall(DM_ADA))),
        ],
    );

    // The ring on the front account (a1) beside the adding: the same, for a1.
    let mut booted = Booted::new(adding(client_with(vec![rung(), second_world_app()], 0)));
    booted
        .daemon
        .update(UiMessage::Main(main::Message::ForAccount(
            key(1),
            Box::new(main::Message::Calls(main::calls::Message::Decline(DM_ADA))),
        )));
    assert_sent(
        booted.drain(),
        vec![
            ClientEvent::Client(ClientAction::CancelAdding),
            ClientEvent::Account(key(1), CoreEvent::User(UserAction::DeclineCall(DM_ADA))),
        ],
    );

    // The answer key beside the adding: not armed, nothing is sent.
    let mut booted = Booted::new(ring_behind());
    press(
        &mut booted,
        key::Named::Enter,
        key::Code::Enter,
        Modifiers::CTRL,
    );
    let sent = without_scrolls(booted.drain());
    assert!(
        !sent.iter().any(|event| matches!(
            event,
            ClientEvent::Account(_, CoreEvent::User(UserAction::AcceptCall(_)))
                | ClientEvent::Client(_)
        )),
        "{sent:?}"
    );

    // The call on a1, a2 in front, a3 being added: the panel is not drawn beside the adding.
    let owner_behind_adding = || adding(owner_behind());
    let mut booted = Booted::new(owner_behind_adding());
    assert_eq!(booted.daemon.shown(), key(3));
    let placed = booted.placed();
    assert!(!drawn(&placed, HANGOUT_LINE), "{placed:?}");
    let owner = voice_panel::elsewhere(&owner_behind()).and_then(|panel| panel.owner);

    // Its disconnect (from a view drawn before the adding): the adding is given up, then a1
    // leaves; a2 stays in front.
    booted.daemon.update(UiMessage::Main(voice_panel::routed(
        owner.as_ref(),
        voice_panel::Message::Disconnect,
    )));
    assert_sent(
        booted.drain(),
        vec![
            ClientEvent::Client(ClientAction::CancelAdding),
            ClientEvent::Account(key(1), CoreEvent::User(UserAction::LeaveVoice)),
        ],
    );

    // Its channel line: the adding is given up and a1 comes to the front, as a press in a1's
    // rail group beside the adding.
    let mut booted = Booted::new(owner_behind_adding());
    booted.daemon.update(UiMessage::Main(voice_panel::routed(
        owner.as_ref(),
        voice_panel::Message::GoToCall,
    )));
    assert_sent(
        booted.drain(),
        vec![
            ClientEvent::Client(ClientAction::CancelAdding),
            ClientEvent::Client(ClientAction::BringToFront(key(1))),
        ],
    );

    // Its soundboard button: the same two, and the popout waits for a1 to show (it opens
    // there and tells the store then), never on the account being added.
    let mut booted = Booted::new(owner_behind_adding());
    let bounds = Rectangle::new(Point::new(100.0, 600.0), iced::Size::new(32.0, 32.0));
    booted.daemon.update(UiMessage::Main(voice_panel::routed(
        owner.as_ref(),
        voice_panel::Message::OpenSoundboard(bounds),
    )));
    assert_sent(
        booted.drain(),
        vec![
            ClientEvent::Client(ClientAction::CancelAdding),
            ClientEvent::Client(ClientAction::BringToFront(key(1))),
        ],
    );
    assert!(!booted.daemon.local().soundboard.open);
    // A snapshot from before the adding was given up: still nothing.
    booted.show(owner_behind_adding());
    assert!(without_scrolls(booted.drain()).is_empty());
    assert!(!booted.daemon.local().soundboard.open);
    // a1 shown, the adding gone: the popout opens there and a1's store is told.
    booted.show(client_owned(
        vec![in_hangout(), second_world_app()],
        0,
        Some(key(1)),
    ));
    assert_eq!(booted.daemon.shown(), key(1));
    assert_sent(
        without_scrolls(booted.drain()),
        vec![ClientEvent::Account(
            key(1),
            CoreEvent::User(UserAction::OpenSoundboard),
        )],
    );
    assert!(booted.daemon.local().soundboard.open);
}

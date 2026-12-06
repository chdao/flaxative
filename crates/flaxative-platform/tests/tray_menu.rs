//! The tray menu as the back ends build it (multi-instance plan, Task 28; spec §7): the
//! model `flaxative-core` computes for a client of two accounts, flattened as both back ends
//! flatten it, has "Accounts ▸" with a row per account and "Add an account", and a click on
//! a row maps back to its action through each back end's path (the StatusNotifierItem's
//! dbusmenu ids on Linux, the native menu ids on Windows). No tray is shown.
//!
//! Every instance here is a local one (the devserver's two worlds); nothing is sent.

use flaxative_core::shell::tray::{ACCOUNTS, ADD_AN_ACCOUNT, tray_model};
use flaxative_core::shell::{ShellEvent, TrayAction, TrayAvailability, TrayModel};
use flaxative_core::{
    AccountKey, AccountRecord, AccountsStored, Client, ClientAction, ClientEvent, ClientLoad,
    CoreConfig, CoreEvent, LocalSettings,
};
use flaxative_platform::tray::{
    ACCOUNT_IDS, FlatKind, FlatMenu, ROOT_ID, action_for_id, action_id, flatten, menu_click,
    menu_item_id,
};
use url::Url;
use uuid::Uuid;

fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn second() -> Url {
    Url::parse("http://localhost:4568/").expect("instance URL")
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

/// Two stored accounts, `a1` on the first world and `a2` (in front) on the second, and a tray
/// the platform has. Neither has a token.
fn two_accounts() -> Client {
    let record = |n: u32, instance: Url| AccountRecord {
        key: key(n),
        instance,
        user_id: None,
        username: None,
        avatar: None,
        collapsed: false,
    };
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = first();
    let load = ClientLoad {
        machine: settings.split().0,
        stored: AccountsStored {
            accounts: vec![record(1, first()), record(2, second())],
            front: Some(key(2)),
            next_key: 3,
            last_instance: None,
        },
        accounts: Vec::new(),
    };
    let (mut client, _) = Client::from_load(CoreConfig::new(first()), load);
    client.apply(ClientEvent::Machine(CoreEvent::Shell(
        ShellEvent::TrayAvailability(TrayAvailability::Available),
    )));
    client
}

fn model(client: &Client) -> TrayModel {
    tray_model(&client.view()).expect("a tray")
}

/// The id of the "Accounts" submenu among the root's rows.
fn accounts_submenu(menu: &FlatMenu) -> i32 {
    menu.children(ROOT_ID)
        .find(|item| matches!(&item.kind, FlatKind::Submenu { label } if label == ACCOUNTS))
        .map(|item| item.id)
        .expect("an Accounts submenu")
}

#[test]
fn tray_menu_has_an_accounts_submenu_on_each_backend() {
    let mut client = two_accounts();
    let flat = flatten(&model(&client).menu);
    let submenu = accounts_submenu(&flat);
    let rows: Vec<_> = flat.children(submenu).collect();
    assert_eq!(rows.len(), 4, "{rows:?}");
    let expected = [
        ("127.0.0.1:4567", key(1), false),
        ("localhost:4568", key(2), true),
    ];
    for (row, (host, account, front)) in rows.iter().zip(expected) {
        assert_eq!(
            row.kind,
            FlatKind::Radio {
                label: host.to_owned(),
                action: TrayAction::Account(account),
                checked: front,
            }
        );
        let id = ACCOUNT_IDS + i32::try_from(account.get()).expect("small");
        assert_eq!(row.id, id);
        assert_eq!(action_id(&TrayAction::Account(account)), Some(id));
        assert_eq!(action_for_id(id), Some(TrayAction::Account(account)));
        // Linux: the dbusmenu row's id is the flat id; Windows: the native id carries it.
        assert_eq!(flat.action(id), Some(&TrayAction::Account(account)));
        assert_eq!(
            menu_click(&flat, &menu_item_id(id)),
            Some(TrayAction::Account(account))
        );
    }
    assert_eq!(rows[2].kind, FlatKind::Separator);
    assert_eq!(
        rows[3].kind,
        FlatKind::Action {
            label: ADD_AN_ACCOUNT.to_owned(),
            action: TrayAction::AddAccount,
            enabled: true,
        }
    );
    let add = action_id(&TrayAction::AddAccount).expect("listed in ALL");
    assert_eq!(rows[3].id, add);
    assert_eq!(
        menu_click(&flat, &menu_item_id(add)),
        Some(TrayAction::AddAccount)
    );

    // The rows keep their ids when the accounts move: a click on the menu shown before the
    // move still names the account it showed.
    client.apply(ClientEvent::Client(ClientAction::Move {
        key: key(2),
        up: true,
    }));
    let moved = flatten(&model(&client).menu);
    let submenu = accounts_submenu(&moved);
    let order: Vec<_> = moved
        .children(submenu)
        .filter_map(|row| match &row.kind {
            FlatKind::Radio { action, .. } => Some((row.id, action.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        order,
        vec![
            (ACCOUNT_IDS + 2, TrayAction::Account(key(2))),
            (ACCOUNT_IDS + 1, TrayAction::Account(key(1))),
        ]
    );
}

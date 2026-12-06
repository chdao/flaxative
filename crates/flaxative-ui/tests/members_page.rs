//! The members page (Server administration 28; spec §3.5 "Members page"):
//! `feat/channel/components/GuildMembersPage.tsx` and `guild_members_page/*`, drawn from the
//! store's `admin::members::page_model` over the devserver `serveradmin` scenario (the user
//! owns "Forked"; the search answered from the devserver's members), without a window.

use flaxative_core::admin::AdminAction;
use flaxative_core::admin::members::{
    self as core_members, DateFilter, MemberPageSort, MembersFilter, MembersPageAction,
    MembersPageState, PageButton,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, ProfileTab, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::members_page::{self, Popup, date_range};
use flaxative_ui::screens::main::menus::Target;
use flaxative_ui::screens::main::{self, Message};
use flaxative_ui::widgets::context_menu;
use fluxer_proto::Snowflake;
use iced::{Point, Rectangle, mouse};
use secrecy::SecretString;
use time::UtcOffset;
use url::Url;

mod common;
mod headless;
use common::members::{answer, open_page, search_page, search_seq};
use common::{GENERAL, GUILD, LOGIN_OK, WELL_KNOWN, dispatch};
use headless::Harness;

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
/// The Members role of "Forked" (position 1, no colour) and the Helpers role (position 1,
/// green).
const MEMBERS_ROLE: Snowflake = Snowflake(1_554_245_932_155_928_590);
const HELPERS: Snowflake = Snowflake(1_554_245_932_155_928_580);
const ADMINS: Snowflake = Snowflake(1_554_245_932_155_928_570);
/// pixel: a member the store has never seen (`fixtures/serveradmin/members.json`).
const PIXEL: Snowflake = Snowflake(1_554_240_000_000_000_106);
/// mallory: a member of "Forked" in the store (the READY's), with the Members role.
const MALLORY: Snowflake = Snowflake(1_554_240_000_000_000_006);

fn logged_in() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app.notif_settings
        .set_clock(Clock::Fixed("2026-11-15T12:00:00Z".parse().expect("time")));
    app
}

/// The page open on its first 25 members.
fn opened() -> App {
    let mut app = logged_in();
    open_page(&mut app, search_page(25, 0));
    app
}

fn page_action(action: MembersPageAction) -> UserAction {
    UserAction::Admin(AdminAction::MembersPage(action))
}

/// Tells the store `actions`; the effects of the last.
fn apply(app: &mut App, actions: Vec<UserAction>) -> Vec<Effect> {
    let mut effects = Vec::new();
    for action in actions {
        effects = app.apply(CoreEvent::User(action));
    }
    effects
}

fn update(app: &App, local: &mut Local, message: members_page::Message) -> Vec<UserAction> {
    main::update(local, Message::MembersPage(message), app)
}

/// The texts of the main screen with the page's menus and modal.
fn screen_texts(app: &App, local: &Local) -> Vec<String> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.texts(&mut frame)
}

/// The texts of what floats over the screen (an open popover).
fn overlay_texts(app: &App, local: &Local) -> Vec<String> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness
        .overlay(&mut frame)
        .unwrap_or_default()
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// The store's actions are not comparable: compared as they print.
macro_rules! same {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

fn bounds() -> Rectangle {
    Rectangle::new(Point::new(400.0, 200.0), iced::Size::new(20.0, 20.0))
}

/// The search field, the sort menu, the "Member since" presets and the roles filter each
/// tell the store their change; the sort and date menus close on a pick, the roles filter
/// stays open while roles are ticked.
#[test]
fn toolbar_emits_query_filters_sort() {
    let mut app = opened();
    let mut local = Local::default();
    let texts = screen_texts(&app, &local);
    for text in [
        "Members",
        "Recent members",
        "Showing 25 of 40 total members",
        "Sort",
    ] {
        assert!(has(&texts, text), "{text} in {texts:?}");
    }

    same!(
        update(
            &app,
            &mut local,
            members_page::Message::Query("juni".to_owned())
        ),
        vec![page_action(MembersPageAction::Query("juni".to_owned()))]
    );

    update(&app, &mut local, members_page::Message::OpenSort(bounds()));
    assert!(matches!(
        local.account.members_page.popup,
        Some(Popup::Sort(_))
    ));
    let texts = screen_texts(&app, &local);
    assert!(has(&texts, "Newest first") && has(&texts, "Oldest first"));
    same!(
        update(
            &app,
            &mut local,
            members_page::Message::Sort(MemberPageSort::Oldest)
        ),
        vec![page_action(MembersPageAction::Sort(MemberPageSort::Oldest))]
    );
    assert_eq!(local.account.members_page.popup, None);
    // The sort already set sends nothing.
    assert!(
        update(
            &app,
            &mut local,
            members_page::Message::Sort(MemberPageSort::Newest)
        )
        .is_empty()
    );

    update(
        &app,
        &mut local,
        members_page::Message::OpenFilter {
            filter: MembersFilter::MemberSince,
            bounds: bounds(),
        },
    );
    let texts = screen_texts(&app, &local);
    for text in [
        "All",
        "Past 1 hour",
        "Past 24 hours",
        "Past 7 days",
        "Past 2 weeks",
        "Past 3 weeks",
        "Past 4 weeks",
        "Past 3 months",
        "Custom range...",
    ] {
        assert!(has(&texts, text), "{text} in {texts:?}");
    }
    same!(
        update(
            &app,
            &mut local,
            members_page::Message::Joined(DateFilter::Past7d)
        ),
        vec![page_action(MembersPageAction::SetJoined(
            DateFilter::Past7d
        ))]
    );
    assert_eq!(local.account.members_page.popup, None);

    update(
        &app,
        &mut local,
        members_page::Message::OpenFilter {
            filter: MembersFilter::Roles,
            bounds: bounds(),
        },
    );
    let texts = screen_texts(&app, &local);
    for text in ["Clear all", "Admins", "Moderators", "Helpers", "Members"] {
        assert!(has(&texts, text), "{text} in {texts:?}");
    }
    assert!(!has(&texts, "@everyone"));
    let told = update(&app, &mut local, members_page::Message::ToggleRole(HELPERS));
    same!(
        told,
        vec![page_action(MembersPageAction::SetRoles(vec![HELPERS]))]
    );
    apply(&mut app, told);
    assert!(matches!(
        local.account.members_page.popup,
        Some(Popup::Filter(MembersFilter::Roles, _))
    ));
    same!(
        update(&app, &mut local, members_page::Message::ToggleRole(ADMINS)),
        vec![page_action(MembersPageAction::SetRoles(vec![
            HELPERS, ADMINS
        ]))]
    );
    same!(
        update(&app, &mut local, members_page::Message::ToggleRole(HELPERS)),
        vec![page_action(MembersPageAction::SetRoles(Vec::new()))]
    );
    same!(
        update(&app, &mut local, members_page::Message::ClearRoles),
        vec![page_action(MembersPageAction::SetRoles(Vec::new()))]
    );
    // The column shows its filter set.
    let model = core_members::page_model(&app).expect("the page");
    assert!(
        model.columns[4]
            .filter
            .is_some_and(|filter| filter.active && filter.kind == MembersFilter::Roles)
    );
}

/// The rows are the model's: name, tag, the two dates, the join method, the first role and
/// "+n"; the column headers are the original's, uppercase.
#[test]
fn table_rows_from_model() {
    let mut app = logged_in();
    let mut response = search_page(25, 0);
    // pixel with three roles: Admins first (the highest), "+2".
    let pixel = response
        .members
        .iter_mut()
        .find(|member| member.user_id == PIXEL)
        .expect("pixel on the first page");
    pixel.role_ids = vec![MEMBERS_ROLE, ADMINS, HELPERS];
    open_page(&mut app, response);
    let local = Local::default();
    let texts = screen_texts(&app, &local);
    for text in [
        "NAME",
        "MEMBER SINCE",
        "JOINED FLUXER",
        "JOIN METHOD",
        "ROLES",
        "pixel",
        "pixel#0185",
        "Nettle",
        "nettle#0999",
        "Invite (forked)",
        "Explore",
        "Admins",
        "+2",
    ] {
        assert!(has(&texts, text), "{text} in {texts:?}");
    }
    let model = core_members::page_model(&app).expect("the page");
    assert_eq!(model.state, MembersPageState::Rows);
    for row in &model.rows {
        assert!(has(&texts, &row.name), "{} in {texts:?}", row.name);
        assert!(has(&texts, &row.join_method));
        assert!(has(&texts, &row.joined));
    }

    // A click on a row opens the member's full profile: the first row, in view.
    let first = model.rows[0].clone();
    let model = main::model(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let (_, at) = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| *text == first.name)
        .expect("the first row");
    let messages = harness.click(&mut frame, at.center(), mouse::Button::Left);
    let mut local = Local::default();
    let told: Vec<UserAction> = messages
        .into_iter()
        .flat_map(|message| main::update(&mut local, message, &app))
        .collect();
    same!(
        told,
        vec![UserAction::OpenProfileModal {
            user_id: first.user,
            guild_id: Some(GUILD),
            tab: ProfileTab::default(),
        }]
    );
}

/// The footer: "Rows per page" and its select (12, 25, 50, 100), the page buttons; a page
/// button and a size tell the store, the current page and a page while a search is on its
/// way do nothing.
#[test]
fn page_buttons_and_size() {
    let mut app = opened();
    let mut local = Local::default();
    let texts = screen_texts(&app, &local);
    assert!(has(&texts, "Rows per page"));
    assert!(has(&texts, "25"));
    assert!(has(&texts, "1") && has(&texts, "2"));
    let model = core_members::page_model(&app).expect("the page");
    assert_eq!(
        model.pages,
        vec![
            PageButton::Page {
                index: 0,
                current: true
            },
            PageButton::Page {
                index: 1,
                current: false
            },
        ]
    );
    assert!(update(&app, &mut local, members_page::Message::Page(0)).is_empty());
    let told = update(&app, &mut local, members_page::Message::Page(1));
    same!(told, vec![page_action(MembersPageAction::Page(1))]);
    let effects = apply(&mut app, told);
    // While page 2's search is on its way, the buttons do nothing.
    assert!(update(&app, &mut local, members_page::Message::Page(0)).is_empty());
    answer(
        &mut app,
        search_seq(&effects).expect("a search"),
        search_page(25, 25),
    );
    assert!(has(
        &screen_texts(&app, &local),
        "Showing 15 of 40 total members"
    ));

    update(
        &app,
        &mut local,
        members_page::Message::OpenPageSize(bounds()),
    );
    let texts = screen_texts(&app, &local);
    for size in ["12", "50", "100"] {
        assert!(has(&texts, size), "{size} in {texts:?}");
    }
    same!(
        update(&app, &mut local, members_page::Message::PageSize(50)),
        vec![page_action(MembersPageAction::PageSize(50))]
    );
    assert_eq!(local.account.members_page.popup, None);
    assert!(update(&app, &mut local, members_page::Message::PageSize(25)).is_empty());
}

/// A row's "…" and a right click on it open the member menu of Server administration 27
/// with the community's context. The "…" opens it under the button, their right edges
/// aligned (`openFromElementBottomRight`), every time, even over the menu a right click on
/// the same row opened.
#[test]
fn row_more_opens_member_menu() {
    let app = opened();
    let mut local = Local::default();
    let target = members_page::row_target(GUILD, MALLORY);
    assert!(matches!(
        target,
        Target::User(context) if context.guild_id == Some(GUILD) && context.user_id == MALLORY
    ));
    let more = members_page::Message::RowMore {
        user_id: MALLORY,
        bounds: bounds(),
    };
    let told = update(&app, &mut local, more.clone());
    assert!(told.is_empty());
    let open = local.account.menus.open.as_ref().expect("the member menu");
    assert_eq!(open.target, target);
    assert_eq!(open.position, Point::new(420.0, 220.0));
    assert!(open.top_right);
    let texts = screen_texts(&app, &local);
    for row in ["Kick member", "Ban member", "Timeout", "Change nickname"] {
        assert!(has(&texts, row), "{row} in {texts:?}");
    }

    update(
        &app,
        &mut local,
        members_page::Message::RowMenu {
            user_id: MALLORY,
            position: Point::new(500.0, 300.0),
        },
    );
    let open = local.account.menus.open.as_ref().expect("the member menu");
    assert_eq!(open.target, target);
    assert_eq!(open.position, Point::new(500.0, 300.0));
    assert!(!open.top_right);

    update(&app, &mut local, more.clone());
    let open = local
        .account
        .menus
        .open
        .as_ref()
        .expect("the menu again, at the button");
    assert_eq!(open.target, target);
    assert_eq!(open.position, Point::new(420.0, 220.0));
    assert!(open.top_right);
    update(&app, &mut local, more);
    assert!(
        local.account.menus.open.is_some(),
        "the \"…\" opens the menu again"
    );
}

/// The sort, the funnels and a row's "+n" open their menus under the button with the
/// right edges aligned: the card's top-right corner is the button's bottom-right corner.
#[test]
fn toolbar_menus_open_from_bottom_right() {
    let app = opened();
    let mut local = Local::default();
    update(&app, &mut local, members_page::Message::OpenSort(bounds()));
    assert_eq!(
        local.account.members_page.popup,
        Some(Popup::Sort(Point::new(420.0, 220.0)))
    );
    update(
        &app,
        &mut local,
        members_page::Message::OpenFilter {
            filter: MembersFilter::Roles,
            bounds: bounds(),
        },
    );
    assert_eq!(
        local.account.members_page.popup,
        Some(Popup::Filter(
            MembersFilter::Roles,
            Point::new(420.0, 220.0)
        ))
    );
    let items: Vec<context_menu::Item<'_, ()>> = vec![context_menu::Item::Action {
        label: "Newest first".to_owned(),
        on_press: (),
        danger: false,
        hint: None,
        disabled: false,
        icon: None,
    }];
    let width = context_menu::card_width(&items);
    assert_eq!(
        context_menu::top_right_anchor(Point::new(420.0, 220.0), &items),
        Point::new(420.0 - width, 220.0)
    );
}

/// While the server indexes: the progress bar, no rows, no count, no empty notice; the
/// search field and "Sort" are disabled. A failed search shows the original's notice, a
/// search without a match its own.
#[test]
fn indexing_state_text() {
    let mut app = logged_in();
    let mut indexing = search_page(25, 0);
    indexing.members.clear();
    indexing.total_result_count = 0;
    indexing.page_result_count = 0;
    indexing.indexing = true;
    open_page(&mut app, indexing);
    let mut local = Local::default();
    let model = core_members::page_model(&app).expect("the page");
    assert_eq!(model.state, MembersPageState::Indexing);
    assert!(members_page::progress(&model));
    assert!(model.toolbar.disabled);
    let texts = screen_texts(&app, &local);
    assert!(has(&texts, "Recent members"));
    assert!(!texts.iter().any(|text| text.starts_with("Showing")));
    assert!(!has(&texts, core_members::NO_MATCH));
    assert!(!has(&texts, "Rows per page"));
    // "Sort" is not a menu while indexing.
    {
        let model = main::model(&app);
        let mut harness = Harness::new();
        let mut frame = harness.frame(main::view(
            &model,
            &main::RailModel::solo(&app),
            &local,
            &app,
        ));
        let (_, at) = harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == "Sort")
            .expect("Sort");
        let messages = harness.click(&mut frame, at.center(), mouse::Button::Left);
        assert!(
            !messages
                .iter()
                .any(|message| matches!(message, Message::MembersPage(_))),
            "{messages:?}"
        );
    }

    let mut app = logged_in();
    let mut empty = search_page(25, 0);
    empty.members.clear();
    empty.total_result_count = 0;
    empty.page_result_count = 0;
    open_page(&mut app, empty);
    let texts = screen_texts(&app, &local);
    assert!(has(&texts, core_members::NO_MATCH), "{texts:?}");
    assert!(!members_page::progress(
        &core_members::page_model(&app).expect("the page")
    ));
    update(&app, &mut local, members_page::Message::OpenSort(bounds()));
    assert!(local.account.members_page.popup.is_some());
}

/// A day of 2026.
fn day(month: time::Month, day: u8) -> time::Date {
    time::Date::from_calendar_date(2026, month, day).expect("a date")
}

/// "Custom range...": the modal with "After date" and "Before date", each a date and time
/// picker (#1548); "Apply" sets the two bounds, either may stay open, "Clear" removes the
/// filter; it opens again on the range set. The before date's calendar starts at the after
/// date's day.
#[test]
fn custom_range_modal_emits_bounds() {
    use flaxative_ui::widgets::date_time_picker::{self, Event};
    use time::Month::{October, September};
    let mut app = opened();
    let mut local = Local::default();
    update(&app, &mut local, members_page::Message::CustomRange);
    assert!(main::open_modals(&local, &app).contains(&main::Modal::MembersDateRange));
    let texts = screen_texts(&app, &local);
    for text in [
        "Custom date range",
        "After date",
        "Before date",
        "Clear",
        "Apply",
        date_time_picker::PLACEHOLDER,
    ] {
        assert!(has(&texts, text), "{text} in {texts:?}");
    }

    let range = |message| Message::MembersPage(members_page::Message::DateRange(message));
    let after = |event| range(date_range::Message::After(event));
    let before = |event| range(date_range::Message::Before(event));
    // The calendar button opens the popover: the weekdays and "Time".
    main::update(&mut local, after(Event::Toggle), &app);
    let texts = overlay_texts(&app, &local);
    for text in ["Su", "Sa", date_time_picker::TIME] {
        assert!(has(&texts, text), "{text} in {texts:?}");
    }
    main::update(&mut local, after(Event::Day(day(October, 1))), &app);
    main::update(&mut local, after(Event::Time("00:00".to_owned())), &app);
    // Opening the other one closes this one.
    main::update(&mut local, before(Event::Toggle), &app);
    let form = local.account.members_page.date_range.clone().expect("open");
    assert!(!form.after_picker.open && form.before_picker.open);
    // Before the after date: not pickable.
    main::update(&mut local, before(Event::Day(day(September, 30))), &app);
    assert_eq!(
        local
            .account
            .members_page
            .date_range
            .as_ref()
            .expect("open")
            .before,
        None
    );
    main::update(&mut local, before(Event::Day(day(October, 15))), &app);
    main::update(&mut local, before(Event::Time("18:30".to_owned())), &app);
    main::update(&mut local, before(Event::Dismiss), &app);
    assert!(has(&screen_texts(&app, &local), "Oct 15, 2026, 6:30 PM"));
    let told = main::update(&mut local, range(date_range::Message::Apply), &app);
    // 2026-10-01T00:00:00Z and 2026-10-15T18:30:00Z (the screen's offset is UTC here).
    let custom = DateFilter::Custom {
        from: Some(1_790_812_800),
        to: Some(1_792_089_000),
    };
    same!(
        told,
        vec![page_action(MembersPageAction::SetJoined(custom))]
    );
    assert!(local.account.members_page.date_range.is_none());
    apply(&mut app, told);
    assert_eq!(
        core_members::page_model(&app).expect("the page").joined,
        custom
    );

    // It opens again on the range.
    update(&app, &mut local, members_page::Message::CustomRange);
    let texts = screen_texts(&app, &local);
    for text in ["Oct 1, 2026, 12:00 AM", "Oct 15, 2026, 6:30 PM"] {
        assert!(has(&texts, text), "{text} in {texts:?}");
    }
    assert_eq!(
        date_range::parse(
            "2026-10-01 02:00",
            UtcOffset::from_hms(2, 0, 0).expect("offset")
        ),
        Ok(Some(1_790_812_800))
    );

    update(&app, &mut local, members_page::Message::CustomRange);
    same!(
        main::update(&mut local, range(date_range::Message::Clear), &app),
        vec![page_action(MembersPageAction::SetJoined(DateFilter::Any))]
    );
    assert!(local.account.members_page.date_range.is_none());
    // Escape closes an open calendar, then the modal.
    update(&app, &mut local, members_page::Message::CustomRange);
    main::update(&mut local, after(Event::Toggle), &app);
    assert!(local.account.members_page.close());
    assert!(local.account.members_page.date_range.is_some());
    assert!(local.account.members_page.close());
    assert!(local.account.members_page.date_range.is_none());
}

/// The pickers keep the days in order; on the same day the times can still cross: "Apply"
/// refuses a before date earlier than the after date, says so under "Before date", and a
/// change of either clears the notice.
#[test]
fn custom_range_refuses_reversed_dates() {
    use flaxative_ui::widgets::date_time_picker::Event;
    use time::Month::October;
    let app = opened();
    let mut local = Local::default();
    update(&app, &mut local, members_page::Message::CustomRange);
    let range = |message| Message::MembersPage(members_page::Message::DateRange(message));
    let after = |event| range(date_range::Message::After(event));
    let before = |event| range(date_range::Message::Before(event));
    main::update(&mut local, after(Event::Day(day(October, 15))), &app);
    main::update(&mut local, after(Event::Time("18:00".to_owned())), &app);
    main::update(&mut local, before(Event::Day(day(October, 15))), &app);
    main::update(&mut local, before(Event::Time("09:00".to_owned())), &app);
    assert!(main::update(&mut local, range(date_range::Message::Apply), &app).is_empty());
    let form = local
        .account
        .members_page
        .date_range
        .clone()
        .expect("still open");
    assert!(form.out_of_order);
    assert!(has(&screen_texts(&app, &local), date_range::OUT_OF_ORDER));

    main::update(&mut local, before(Event::Time("20:00".to_owned())), &app);
    assert!(
        !local
            .account
            .members_page
            .date_range
            .clone()
            .expect("open")
            .out_of_order
    );
    same!(
        main::update(&mut local, range(date_range::Message::Apply), &app),
        vec![page_action(MembersPageAction::SetJoined(
            DateFilter::Custom {
                from: Some(1_792_087_200),
                to: Some(1_792_094_400),
            }
        ))]
    );
}

/// The calendar's weeks: Sunday first, from the week of the 1st to the week of the last day.
#[test]
fn date_picker_weeks_and_texts() {
    use flaxative_ui::widgets::date_time_picker::{display, parse_time, weeks};
    use time::Month::{February, November, October};
    // October 2026 starts on a Thursday and ends on a Saturday: 5 weeks, from 27 September.
    let october = weeks(day(October, 1));
    assert_eq!(october.len(), 5);
    assert_eq!(october[0][0], day(time::Month::September, 27));
    assert_eq!(october[4][6], day(October, 31));
    // November 2026 starts on a Sunday: its first week starts on the 1st.
    assert_eq!(weeks(day(November, 1))[0][0], day(November, 1));
    assert_eq!(weeks(day(February, 1)).len(), 4);
    assert_eq!(
        display(time::PrimitiveDateTime::new(
            day(October, 1),
            time::Time::from_hms(0, 5, 0).expect("time")
        )),
        "Oct 1, 2026, 12:05 AM"
    );
    assert_eq!(
        display(time::PrimitiveDateTime::new(
            day(October, 1),
            time::Time::from_hms(13, 0, 0).expect("time")
        )),
        "Oct 1, 2026, 1:00 PM"
    );
    assert_eq!(parse_time("9:30"), time::Time::from_hms(9, 30, 0).ok());
    assert_eq!(parse_time("24:00"), None);
    assert_eq!(parse_time("12:5"), None);
}

/// The pager's "…" opens a page-number field in its place (#777 item 1): Enter with a page
/// goes there, a page out of range or the current one does nothing; either way it closes.
#[test]
fn ellipsis_opens_a_page_number_field() {
    let mut app = logged_in();
    let mut many = search_page(25, 0);
    many.total_result_count = 500;
    open_page(&mut app, many);
    let mut local = Local::default();
    let model = core_members::page_model(&app).expect("the page");
    let slot = model
        .pages
        .iter()
        .position(|button| *button == PageButton::Ellipsis)
        .expect("an ellipsis");
    assert!(update(&app, &mut local, members_page::Message::OpenJump(0)).is_empty());
    assert_eq!(
        local.account.members_page.jump, None,
        "a page button is no ellipsis"
    );
    assert!(update(&app, &mut local, members_page::Message::OpenJump(slot)).is_empty());
    assert_eq!(
        local.account.members_page.jump.map(|jump| jump.slot),
        Some(slot)
    );
    assert!(local.account.members_page.take_focus());
    assert!(!local.account.members_page.take_focus());
    // The field stands where the "…" was: one "…" fewer.
    let ellipses = model
        .pages
        .iter()
        .filter(|button| **button == PageButton::Ellipsis)
        .count();
    let texts = screen_texts(&app, &local);
    assert_eq!(
        texts.iter().filter(|text| *text == "…").count(),
        ellipses - 1,
        "{texts:?}"
    );
    same!(
        update(&app, &mut local, members_page::Message::JumpTo(Some(10))),
        vec![page_action(MembersPageAction::Page(9))]
    );
    assert_eq!(local.account.members_page.jump, None);
    update(&app, &mut local, members_page::Message::OpenJump(slot));
    assert!(update(&app, &mut local, members_page::Message::JumpTo(Some(21))).is_empty());
    update(&app, &mut local, members_page::Message::OpenJump(slot));
    assert!(update(&app, &mut local, members_page::Message::JumpTo(Some(1))).is_empty());
    update(&app, &mut local, members_page::Message::OpenJump(slot));
    assert!(local.account.members_page.close());
    assert_eq!(local.account.members_page.jump, None);
}

/// Narrower than the columns' minimums, they keep them (the table scrolls sideways).
#[test]
fn narrow_table_keeps_column_minimums() {
    use flaxative_ui::screens::main::members_page::column_widths;
    assert_eq!(column_widths(600.0), [240.0, 120.0, 120.0, 150.0, 160.0]);
    let wide = column_widths(1200.0);
    assert!(wide.iter().sum::<f32>() + 72.0 - 1200.0 < 0.01);
    assert!(flaxative_ui::screens::main::members_page::progress_offset(0.0) < -0.99);
    assert!(flaxative_ui::screens::main::members_page::progress_offset(1.39) > 3.2);
}

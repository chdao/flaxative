//! Settings → Privacy (Settings plan Task 18; spec §9, rows 40, 41, 43–47, 50, 51): the
//! sections of the original's privacy dashboard
//! (`fork:fluxer_app/src/features/user/components/modals/tabs/privacy_safety_tab/
//! PrivacySafetyTabInline.tsx`), in its order, around the Game activity section of the Game
//! activity plan, which stays where it is:
//!
//! ```text
//! Profile privacy            "Who can see your full profile": three radios
//! Friends & direct messages  "Friend requests": three switches; "Direct messages": two
//! Communication              "Incoming calls": "Allowed callers", the custom switches,
//!                            "Receive calls silently"; "Group chats": "Allowed invites"
//! Activity sharing           "Share your voice activity with friends", the time left
//! Game activity              (game_activity.rs)
//! Data export                the description, the status line, "Download export",
//!                            "Export my data"
//! Data deletion              the description, "Delete my messages"
//! ```
//!
//! Each is a section of the tab's skeleton (`flaxative_core::settings_tabs`); "Friends & direct
//! messages" is the original's "connections" section (#1233). "Sensitive content" (row 49) is
//! not shown ([`hidden`]): this client blurs nothing, and a switch that does nothing would
//! mislead (spec row 49).
//!
//! The page draws `flaxative_core::selectors::settings_pages`' rows and sends
//! `SettingsAction::{Privacy, DataRequest, Write}`; every rule (the flag arithmetic, the
//! apply-to-all question, the cooldown and its time left, the export's state) is the store's.
//! "Now" is the store's clock (`app.notif_settings.now()`). Over the page ([`over`]): the
//! question of a "Direct messages" switch, the voice-activity confirmation, and the
//! data-request wizard ([`data_request`](super::data_request)). The export's download link
//! never reaches the page: the store opens it in the browser (`Effect::OpenUrl`).

use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::data_requests::{
    DataRequestAction, ExportRow, ExportStatus, RequestKind,
};
use flaxative_core::settings::privacy::{
    self, CallsRow, CustomGroup, DmAnswer, DmSenders, FriendRequests, FriendSource, GroupsRow,
    Permission, PrivacyAction, VoiceActivityRow,
};
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::ProfilePrivacy;
use fluxer_proto::models::UserSettingsPatch;
use iced::widget::{Column, column, text};
use iced::{Fill, Length};

use super::security::{Kind, confirm_card, submit_button};
use super::voice_video::overlay::{labelled_dropdown, switch};
use super::{Outcome, data_request, section};
use crate::Element;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::{DARK, Theme, palette};
use crate::widgets::form::{Choice, radio_group};
use crate::widgets::{button as buttons, modal};

// Section titles.
/// `PROFILE_PRIVACY_LABEL_DESCRIPTOR` (`user/utils/UserMessageDescriptors.ts:726`).
pub const PROFILE_PRIVACY: &str = msg!("Profile privacy");
/// `FRIENDS_AND_DIRECT_MESSAGES_DESCRIPTOR`
/// (`settings_utils/section_registry/PrivacySafetySections.ts:247`).
pub const FRIENDS_AND_DIRECT_MESSAGES: &str = msg!("Friends & direct messages");
/// `PrivacySafetyTabInline.tsx:31`.
pub const COMMUNICATION: &str = msg!("Communication");
/// `ACTIVITY_SHARING_DESCRIPTOR` (`user/utils/UserMessageDescriptors.ts:731`).
pub const ACTIVITY_SHARING: &str = msg!("Activity sharing");
/// `PrivacySafetyTabInline.tsx:36`.
pub const DATA_EXPORT: &str = msg!("Data export");
/// `PrivacySafetyTabInline.tsx:40`.
pub const DATA_DELETION: &str = msg!("Data deletion");

// Profile privacy (`T/privacy_safety_tab/ProfilePrivacyTab.tsx`).
/// `ProfilePrivacyTab.tsx:23`.
pub const WHO_CAN_SEE_YOUR_PROFILE: &str = msg!("Who can see your full profile");
/// `ProfilePrivacyTab.tsx:27`, `:31`.
pub const ALL_COMMUNITIES: &str = msg!("Friends and all communities");
pub const ALL_COMMUNITIES_DESCRIPTION: &str =
    msg!("Your full profile is visible to friends and to anyone in your communities");
/// `ProfilePrivacyTab.tsx:35`, `:39`.
pub const SMALL_COMMUNITIES: &str = msg!("Friends and small communities only");
pub const SMALL_COMMUNITIES_DESCRIPTION: &str = msg!(
    "Your full profile is visible to friends and members of your communities with 200 or fewer members"
);
/// `PRIVACY_SETUP_STATE_FRIENDS_DESCRIPTOR` (`user/utils/UserMessageDescriptors.ts:82`),
/// `ProfilePrivacyTab.tsx:44`.
pub const FRIENDS_ONLY: &str = msg!("Friends only");
pub const FRIENDS_ONLY_DESCRIPTION: &str =
    msg!("Your full profile is only visible to your friends");

// Friends & direct messages (`T/privacy_safety_tab/ConnectionsTab.tsx`).
/// `ConnectionsTab.tsx:299`, `:300`.
pub const FRIEND_REQUESTS: &str = msg!("Friend requests");
pub const FRIEND_REQUESTS_DESCRIPTION: &str = msg!("Choose who can send you a friend request.");
/// `ConnectionsTab.tsx:304`, `:305`.
pub const EVERYONE: &str = msg!("Everyone");
pub const EVERYONE_DESCRIPTION: &str =
    msg!("Anyone who finds you can send a request. Turn this off to pick groups below.");
/// `FRIENDS_OF_FRIENDS_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:460`).
pub const FRIENDS_OF_FRIENDS: &str = msg!("Friends of friends");
/// `ConnectionsTab.tsx:312`.
pub const FRIENDS_OF_FRIENDS_DESCRIPTION: &str =
    msg!("People who share at least one friend with you.");
/// `COMMUNITY_MEMBERS_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:464`).
pub const COMMUNITY_MEMBERS: &str = msg!("Community members");
/// `ConnectionsTab.tsx:320`.
pub const COMMUNITY_MEMBERS_DESCRIPTION: &str = msg!("People who share a community with you.");
/// `ConnectionsTab.tsx:332`, `:335`.
pub const DIRECT_MESSAGES: &str = msg!("Direct messages");
pub const DIRECT_MESSAGES_DESCRIPTION: &str = msg!(
    "Friends can always message you. These settings cover people and bots you only share a community with."
);
/// `ConnectionsTab.tsx:341`, `:343`.
pub const ALLOW_MEMBER_DMS: &str = msg!("Allow direct messages from community members");
pub const ALLOW_MEMBER_DMS_DESCRIPTION: &str =
    msg!("Applies to communities you join from now on. You can also change it for each community.");
/// `ConnectionsTab.tsx:350`, `:353`.
pub const ALLOW_BOT_DMS: &str = msg!("Allow direct messages from community bots");
pub const ALLOW_BOT_DMS_DESCRIPTION: &str = msg!(
    "Applies to bots in communities you join from now on. You can also change it for each community."
);

// The question of a "Direct messages" switch (`ConnectionsTab.tsx:30-69,94-191`).
pub const ALLOW_BOTS_TITLE: &str = msg!("Allow bots to send you direct messages?");
pub const ALLOW_MEMBERS_TITLE: &str = msg!("Allow direct messages from community members?");
pub const BLOCK_BOTS_TITLE: &str = msg!("Block bots from sending you direct messages?");
pub const BLOCK_MEMBERS_TITLE: &str = msg!("Block direct messages from community members?");
pub const ALLOW_BOTS_QUESTION: &str = msg!(
    "Do you also want to allow bots from your existing communities to send you direct messages?"
);
pub const ALLOW_MEMBERS_QUESTION: &str =
    msg!("Do you also want to allow direct messages from members of your existing communities?");
pub const BLOCK_BOTS_QUESTION: &str =
    msg!("Do you also want to block direct messages from bots in your existing communities?");
pub const BLOCK_MEMBERS_QUESTION: &str =
    msg!("Do you also want to block direct messages from members of your existing communities?");
/// `ConnectionsTab.tsx:162-163`.
pub const PER_COMMUNITY_NOTE: &str = msg!(
    "You can also change this setting per-community by right-clicking the community name and selecting privacy settings."
);
/// `ConnectionsTab.tsx:175`.
pub const SKIP_THIS_STEP: &str = msg!("Skip this step");
/// `ConnectionsTab.tsx:63`, `:67`.
pub const ALLOW_FOR_ALL: &str = msg!("Allow for all communities");
pub const BLOCK_FOR_ALL: &str = msg!("Block for all communities");

// Communication (`T/privacy_safety_tab/CommunicationTab.tsx`).
/// `CommunicationTab.tsx:182`, `:183`, `:187`.
pub const INCOMING_CALLS: &str = msg!("Incoming calls");
pub const INCOMING_CALLS_DESCRIPTION: &str = msg!("Choose who can start a call with you.");
pub const ALLOWED_CALLERS: &str = msg!("Allowed callers");
/// The choices of "Allowed callers" in `Permission::ALL`'s order (`CommunicationTab.tsx:22-34`).
pub const CALLER_CHOICES: [&str; 4] = [
    msg!("Block all incoming calls"),
    msg!("Only friends can call you (recommended)"),
    msg!("Friends and selected groups can call you"),
    msg!("Anyone can call you, including strangers"),
];
/// `CommunicationTab.tsx:218`, `:219`.
pub const CALLS_SILENTLY: &str = msg!("Receive calls silently");
pub const CALLS_SILENTLY_DESCRIPTION: &str =
    msg!("Calls you allow still come through, but they don't ring.");
/// `CommunicationTab.tsx:229`, `:230`, `:234`.
pub const GROUP_CHATS: &str = msg!("Group chats");
pub const GROUP_CHATS_DESCRIPTION: &str =
    msg!("Choose who can add you to a group chat without asking first.");
pub const ALLOWED_INVITES: &str = msg!("Allowed invites");
/// The choices of "Allowed invites" (`CommunicationTab.tsx:38-50`).
pub const INVITE_CHOICES: [&str; 4] = [
    msg!("No one can add you to group chats without asking"),
    msg!("Only friends can add you without asking (recommended)"),
    msg!("Friends and selected groups can add you without asking"),
    msg!("Anyone can add you to group chats"),
];

// Activity sharing (`T/privacy_safety_tab/ActiveNowTab.tsx`).
/// `ActiveNowTab.tsx:31`, `:75`.
pub const SHARE_VOICE_ACTIVITY: &str = msg!("Share your voice activity with friends");
pub const SHARE_VOICE_ACTIVITY_DESCRIPTION: &str = msg!(
    "Friends see which voice channel you're in on their Active now list. You can change this once every 24 hours."
);
/// `ActiveNowTab.tsx:35-58`: the confirmation, turning sharing on and off.
pub const SHARE_TITLE: &str = msg!("Share voice activity with all friends?");
pub const STOP_TITLE: &str = msg!("Stop sharing voice activity with all friends?");
pub const SHARE_BODY: &str = msg!(
    "You're about to start sharing your voice activity with every friend you have, including future ones. This sends an update to all of them and can only be changed again in 24 hours."
);
pub const STOP_BODY: &str = msg!(
    "You're about to stop sharing your voice activity with every friend you have, including future ones. This sends an update to all of them and can only be changed again in 24 hours."
);
pub const SHARE_CONFIRM: &str = msg!("Yes, share with all friends");
pub const STOP_CONFIRM: &str = msg!("Yes, stop sharing");

// Data export and deletion (`T/privacy_safety_tab/{DataExportTab,DataDeletionTab}.tsx`,
// `data_request_modal/DataRequestModal.tsx`).
/// `EXPORT_TAB_DESCRIPTION_DESCRIPTOR` (`DataRequestModal.tsx:285`).
pub const EXPORT_DESCRIPTION: &str = msg!(
    "Build a downloadable archive of your account data, including messages and attachment URLs. Most people want everything, but you can narrow the scope below."
);
/// `DataExportTab.tsx:94`, `:177`.
pub const DOWNLOAD_EXPORT: &str = msg!("Download export");
pub const EXPORT_MY_DATA: &str = msg!("Export my data");
/// `DELETE_TAB_DESCRIPTION_DESCRIPTORS.dm` (`DataRequestModal.tsx:291`): this instance
/// sends the result as a direct message, as the store's toast says
/// (`data_requests::DELETION_REQUESTED`).
pub const DELETE_DESCRIPTION: &str = msg!(
    "Permanently remove messages you have sent across DMs, group DMs, and communities. The work runs in the background, and you will get a DM when it finishes."
);
/// `DataDeletionTab.tsx:42`.
pub const DELETE_MY_MESSAGES: &str = msg!("Delete my messages");

/// `CompactComboboxRow controlWidth="wide"`: at most `24rem`.
const DROPDOWN_WIDTH: f32 = 384.0;
/// `.sectionContent` of a `SettingsTabSection`: its title, 1rem semibold.
const SUBSECTION_TITLE_SIZE: f32 = 16.0;
/// `.cooldownHint { font-size: 0.75rem }`.
const HINT_SIZE: f32 = 12.0;
/// `.deleteSection { gap: 0.75rem }`.
const DATA_GAP: f32 = 12.0;

/// The sections of the tab this page draws; "game-activity" is `game_activity.rs`'s.
const SECTIONS: [&str; 6] = [
    "profile-privacy",
    "connections",
    "communication",
    "active-now",
    "data-export",
    "data-deletion",
];

/// A section of the tab that is not shown: "Sensitive content" (spec row 49).
#[must_use]
pub fn hidden(tab: SettingsTab, section: &str) -> bool {
    tab == SettingsTab::PrivacySafety && section == "sensitive-content"
}

/// One section of the page as shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrivacyPanel {
    /// "Profile privacy".
    Profile { profile_privacy: ProfilePrivacy },
    /// "Friends & direct messages": friend requests and direct messages.
    Connections {
        friends: FriendRequests,
        /// "Allow direct messages from community members".
        members: bool,
        /// "Allow direct messages from community bots".
        bots: bool,
    },
    /// "Communication": incoming calls and group chats.
    Communication { calls: CallsRow, groups: GroupsRow },
    /// "Activity sharing": the switch, and "Available again in …" while on cooldown.
    Activity {
        voice: VoiceActivityRow,
        time_left: Option<String>,
    },
    /// "Data export": the status line, and whether "Download export" is offered.
    Export {
        row: ExportRow,
        status: Option<String>,
        downloadable: bool,
    },
    /// "Data deletion".
    Deletion,
}

/// The panel of the tab's section `id`, or `None` for a section this page does not draw.
#[must_use]
pub fn model(app: &App, id: &str) -> Option<PrivacyPanel> {
    if !SECTIONS.contains(&id) {
        return None;
    }
    let now = app.notif_settings.now();
    Some(match id {
        "profile-privacy" => PrivacyPanel::Profile {
            profile_privacy: app
                .user_settings
                .queue
                .settings()
                .map_or(ProfilePrivacy::AllGuilds, |settings| {
                    settings.profile_privacy()
                }),
        },
        "connections" => {
            let dms = settings_pages::direct_messages(app);
            PrivacyPanel::Connections {
                friends: settings_pages::friend_requests(app),
                members: dms.members,
                bots: dms.bots,
            }
        }
        "communication" => PrivacyPanel::Communication {
            calls: settings_pages::incoming_calls(app),
            groups: settings_pages::group_invites(app),
        },
        "active-now" => {
            let voice = settings_pages::voice_activity(app, now);
            PrivacyPanel::Activity {
                voice,
                time_left: voice
                    .time_left
                    .map(|left| available_again(privacy::remaining(left))),
            }
        }
        "data-export" => {
            let row = settings_pages::data_export(app, now);
            PrivacyPanel::Export {
                status: export_status(app, &row),
                downloadable: matches!(row.status, Some(ExportStatus::Ready { .. })),
                row,
            }
        }
        _ => PrivacyPanel::Deletion,
    })
}

/// `formatRemaining` (`ActiveNowTab.tsx:79-93`) in "Available again in {time}" (`:61`),
/// with `CommonMessageDescriptors.ts:45-69`'s plurals.
#[must_use]
pub fn available_again(left: privacy::Remaining) -> String {
    let time = if left.hours > 0 {
        if left.minutes > 0 {
            tf!(
                msg!(
                    "{hours, plural, one {# hour} other {# hours}} and {minutes, plural, one {# minute} other {# minutes}}"
                ),
                hours = left.hours,
                minutes = left.minutes
            )
        } else {
            tf!(
                msg!("{hours, plural, one {# hour} other {# hours}}"),
                hours = left.hours
            )
        }
    } else if left.minutes > 0 {
        tf!(
            msg!("{minutes, plural, one {# minute} other {# minutes}}"),
            minutes = left.minutes
        )
    } else {
        tf!(
            msg!("{seconds, plural, one {# second} other {# seconds}}"),
            seconds = left.seconds
        )
    };
    tf!(msg!("Available again in {time}"), time = time)
}

/// The export's status line (`DataExportTab.tsx:40-99`): `requestedAt` as
/// `getRelativeDateString`, `expiresAt` as `getFormattedDateTime`.
fn export_status(app: &App, row: &ExportRow) -> Option<String> {
    let status = row.status?;
    let requested = super::security::relative_date(app, row.requested_at?);
    Some(match status {
        // `DataExportTab.tsx:57`.
        ExportStatus::InProgress { percent } => {
            tf!(
                msg!("Your export from {requestedAt} is being prepared ({progress}%)."),
                requestedAt = requested,
                progress = percent
            )
        }
        // `:65`.
        ExportStatus::Failed => {
            tf!(
                msg!("Your export from {requestedAt} failed. You can request a new one."),
                requestedAt = requested
            )
        }
        // `:72`.
        ExportStatus::Expired => {
            tf!(
                msg!("Your export from {requestedAt} has expired. You can request a new one."),
                requestedAt = requested
            )
        }
        // `:82`, `:85`.
        ExportStatus::Ready {
            expires_at: Some(end),
        } => {
            let expires = flaxative_core::time::format::date_time(
                end.as_offset_date_time(),
                app.utc_offset(),
                settings_pages::time_settings(app),
            );
            tf!(
                msg!(
                    "Your export from {requestedAt} is ready. The download expires on {expiresAt}."
                ),
                requestedAt = requested,
                expiresAt = expires
            )
        }
        ExportStatus::Ready { expires_at: None } => {
            tf!(
                msg!("Your export from {requestedAt} is ready."),
                requestedAt = requested
            )
        }
    })
}

/// What the user did on the page or one of its modals.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A radio of "Who can see your full profile".
    ProfilePrivacy(ProfilePrivacy),
    /// A switch of "Friend requests".
    FriendSource(FriendSource, bool),
    /// A choice of "Allowed callers".
    Callers(Permission),
    /// A custom switch under "Allowed callers".
    CallCustom(CustomGroup, bool),
    /// "Receive calls silently".
    CallsSilent(bool),
    /// A choice of "Allowed invites".
    GroupInvites(Permission),
    /// A custom switch under "Allowed invites".
    GroupCustom(CustomGroup, bool),
    /// A switch of "Direct messages".
    DirectMessages(DmSenders, bool),
    /// "Allow/Block for all communities" or "Skip this step".
    AnswerDm(DmAnswer),
    /// The question's X, Escape, the backdrop.
    CloseDm,
    /// The voice-activity switch.
    VoiceActivity(bool),
    /// The confirmation's primary button.
    ConfirmVoiceActivity,
    /// Its "Cancel", X, Escape, backdrop.
    CloseVoiceActivity,
    /// "Export my data".
    ExportMyData,
    /// "Download export".
    DownloadExport,
    /// "Delete my messages".
    DeleteMyMessages,
    /// A control of the data-request wizard.
    Wizard(data_request::Message),
}

fn privacy_action(action: PrivacyAction) -> UserAction {
    UserAction::Settings(SettingsAction::Privacy(action))
}

fn data_action(action: DataRequestAction) -> UserAction {
    UserAction::Settings(SettingsAction::DataRequest(action))
}

/// Turns a message into what the store is told; the wizard's date fields are `state`'s.
pub fn update(state: &mut data_request::State, message: Message, app: &App) -> Outcome {
    let action = match message {
        Message::ProfilePrivacy(level) => {
            let current = app
                .user_settings
                .queue
                .settings()
                .map(fluxer_proto::UserSettings::profile_privacy);
            if current == Some(level) {
                return Outcome::None;
            }
            UserAction::Settings(SettingsAction::Write(Box::new(UserSettingsPatch {
                profile_privacy: Some(level),
                ..UserSettingsPatch::default()
            })))
        }
        Message::FriendSource(source, on) => {
            privacy_action(PrivacyAction::SetFriendSource { source, on })
        }
        // Picking the choice shown changes nothing (the combobox's `onChange` fires on a
        // change only).
        Message::Callers(choice) if choice == settings_pages::incoming_calls(app).choice => {
            return Outcome::None;
        }
        Message::Callers(choice) => privacy_action(PrivacyAction::SetCallers(choice)),
        Message::CallCustom(group, on) => {
            privacy_action(PrivacyAction::SetCallCustom { group, on })
        }
        Message::CallsSilent(on) => privacy_action(PrivacyAction::SetCallsSilent(on)),
        Message::GroupInvites(choice) if choice == settings_pages::group_invites(app).choice => {
            return Outcome::None;
        }
        Message::GroupInvites(choice) => privacy_action(PrivacyAction::SetGroupInvites(choice)),
        Message::GroupCustom(group, on) => {
            privacy_action(PrivacyAction::SetGroupCustom { group, on })
        }
        Message::DirectMessages(senders, allow) => {
            privacy_action(PrivacyAction::SetDirectMessages { senders, allow })
        }
        Message::AnswerDm(answer) => privacy_action(PrivacyAction::AnswerDmQuestion(answer)),
        Message::CloseDm => privacy_action(PrivacyAction::CloseDmQuestion),
        Message::VoiceActivity(value) => privacy_action(PrivacyAction::AskVoiceActivity(value)),
        Message::ConfirmVoiceActivity => privacy_action(PrivacyAction::ConfirmVoiceActivity {
            now: app.notif_settings.now(),
        }),
        Message::CloseVoiceActivity => privacy_action(PrivacyAction::CloseVoiceActivity),
        Message::ExportMyData => data_action(DataRequestAction::OpenWizard(RequestKind::Export)),
        Message::DownloadExport => data_action(DataRequestAction::DownloadExport),
        Message::DeleteMyMessages => {
            data_action(DataRequestAction::OpenWizard(RequestKind::Delete))
        }
        Message::Wizard(message) => {
            return data_request::update(state, message, app)
                .map_or(Outcome::None, |action| Outcome::Action(data_action(action)));
        }
    };
    Outcome::Action(action)
}

/// A `SettingsTabSection` inside a section: its title and description over its rows.
fn sub<'a>(
    title: &'static str,
    description: &'static str,
    rows: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let heading: Element<'a, Message> = column![
        text(t(title))
            .size(SUBSECTION_TITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD),
        super::body_text(t(description)),
    ]
    .spacing(spacing.s1)
    .into();
    Column::with_children(std::iter::once(heading).chain(rows))
        .spacing(spacing.s4)
        .width(Fill)
        .into()
}

/// The dropdown choices of a permission set, in the original's order.
fn permission_choices(labels: [&'static str; 4]) -> Vec<Choice<Permission>> {
    Permission::ALL
        .into_iter()
        .zip(labels)
        .map(|(value, label)| Choice::new(value, t(label)))
        .collect()
}

/// Draws one section of the page.
pub fn view<'a>(panel: &PrivacyPanel) -> Element<'a, Message> {
    match panel {
        PrivacyPanel::Profile { profile_privacy } => profile_view(*profile_privacy),
        PrivacyPanel::Connections {
            friends,
            members,
            bots,
        } => connections_view(friends, *members, *bots),
        PrivacyPanel::Communication { calls, groups } => communication_view(calls, groups),
        PrivacyPanel::Activity { voice, time_left } => activity_view(voice, time_left.as_deref()),
        PrivacyPanel::Export {
            row,
            status,
            downloadable,
        } => export_view(row, status.as_deref(), *downloadable),
        PrivacyPanel::Deletion => deletion_view(),
    }
}

fn profile_view<'a>(level: ProfilePrivacy) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let levels = [
        (
            ProfilePrivacy::AllGuilds,
            t(ALL_COMMUNITIES),
            Some(t(ALL_COMMUNITIES_DESCRIPTION)),
        ),
        (
            ProfilePrivacy::SmallGuildsOnly,
            t(SMALL_COMMUNITIES),
            Some(t(SMALL_COMMUNITIES_DESCRIPTION)),
        ),
        (
            ProfilePrivacy::FriendsOnly,
            t(FRIENDS_ONLY),
            Some(t(FRIENDS_ONLY_DESCRIPTION)),
        ),
    ];
    let profile = column![
        text(t(WHO_CAN_SEE_YOUR_PROFILE))
            .size(SUBSECTION_TITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD),
        radio_group(&levels, Some(level), Message::ProfilePrivacy),
    ]
    .spacing(spacing.s4)
    .width(Fill);
    section(t(PROFILE_PRIVACY), None, Some(profile.into()))
}

fn connections_view<'a>(
    friends: &FriendRequests,
    members: bool,
    bots: bool,
) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let others = !friends.others_disabled;
    let friend_requests = sub(
        FRIEND_REQUESTS,
        FRIEND_REQUESTS_DESCRIPTION,
        vec![
            switch(
                t(EVERYONE),
                Some(t(EVERYONE_DESCRIPTION)),
                friends.everyone,
                true,
                |on| Message::FriendSource(FriendSource::Everyone, on),
            ),
            switch(
                t(FRIENDS_OF_FRIENDS),
                Some(t(FRIENDS_OF_FRIENDS_DESCRIPTION)),
                friends.friends_of_friends,
                others,
                |on| Message::FriendSource(FriendSource::FriendsOfFriends, on),
            ),
            switch(
                t(COMMUNITY_MEMBERS),
                Some(t(COMMUNITY_MEMBERS_DESCRIPTION)),
                friends.community_members,
                others,
                |on| Message::FriendSource(FriendSource::CommunityMembers, on),
            ),
        ],
    );
    let direct = sub(
        DIRECT_MESSAGES,
        DIRECT_MESSAGES_DESCRIPTION,
        vec![
            switch(
                t(ALLOW_MEMBER_DMS),
                Some(t(ALLOW_MEMBER_DMS_DESCRIPTION)),
                members,
                true,
                |on| Message::DirectMessages(DmSenders::Members, on),
            ),
            switch(
                t(ALLOW_BOT_DMS),
                Some(t(ALLOW_BOT_DMS_DESCRIPTION)),
                bots,
                true,
                |on| Message::DirectMessages(DmSenders::Bots, on),
            ),
        ],
    );
    section(
        t(FRIENDS_AND_DIRECT_MESSAGES),
        None,
        Some(
            column![friend_requests, direct]
                .spacing(spacing.s6)
                .width(Fill)
                .into(),
        ),
    )
}

fn communication_view<'a>(calls: &CallsRow, groups: &GroupsRow) -> Element<'a, Message> {
    let mut call_rows = vec![labelled_dropdown(
        t(ALLOWED_CALLERS),
        &permission_choices(CALLER_CHOICES),
        &calls.choice,
        DROPDOWN_WIDTH,
        true,
        Message::Callers,
    )];
    if calls.custom_switches {
        call_rows.push(switch(
            t(FRIENDS_OF_FRIENDS),
            None,
            calls.friends_of_friends,
            true,
            |on| Message::CallCustom(CustomGroup::FriendsOfFriends, on),
        ));
        call_rows.push(switch(
            t(COMMUNITY_MEMBERS),
            None,
            calls.community_members,
            true,
            |on| Message::CallCustom(CustomGroup::CommunityMembers, on),
        ));
    }
    if calls.silent_switch {
        call_rows.push(switch(
            t(CALLS_SILENTLY),
            Some(t(CALLS_SILENTLY_DESCRIPTION)),
            calls.silent,
            true,
            Message::CallsSilent,
        ));
    }
    let mut group_rows = vec![labelled_dropdown(
        t(ALLOWED_INVITES),
        &permission_choices(INVITE_CHOICES),
        &groups.choice,
        DROPDOWN_WIDTH,
        true,
        Message::GroupInvites,
    )];
    if groups.custom_switches {
        group_rows.push(switch(
            t(FRIENDS_OF_FRIENDS),
            None,
            groups.friends_of_friends,
            true,
            |on| Message::GroupCustom(CustomGroup::FriendsOfFriends, on),
        ));
        group_rows.push(switch(
            t(COMMUNITY_MEMBERS),
            None,
            groups.community_members,
            true,
            |on| Message::GroupCustom(CustomGroup::CommunityMembers, on),
        ));
    }
    let content = column![
        sub(INCOMING_CALLS, INCOMING_CALLS_DESCRIPTION, call_rows),
        sub(GROUP_CHATS, GROUP_CHATS_DESCRIPTION, group_rows),
    ]
    .spacing(DARK.spacing.s6)
    .width(Fill);
    section(t(COMMUNICATION), None, Some(content.into()))
}

fn activity_view<'a>(voice: &VoiceActivityRow, time_left: Option<&str>) -> Element<'a, Message> {
    let mut content = Column::new().push(switch(
        t(SHARE_VOICE_ACTIVITY),
        Some(t(SHARE_VOICE_ACTIVITY_DESCRIPTION)),
        voice.sharing,
        !voice.disabled,
        Message::VoiceActivity,
    ));
    if let Some(left) = time_left {
        // `.cooldownHint { margin-top: 0.5rem; color: var(--text-tertiary-muted) }`
        content = content.push(
            text(left.to_owned())
                .size(HINT_SIZE)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary_muted),
                }),
        );
    }
    section(
        t(ACTIVITY_SHARING),
        None,
        Some(content.spacing(DARK.spacing.s2).width(Fill).into()),
    )
}

/// `.deleteSection`: the description, then the rest, the buttons at their own width.
fn data_section<'a>(title: &'static str, items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    section(
        t(title),
        None,
        Some(
            Column::with_children(items)
                .spacing(DATA_GAP)
                .width(Fill)
                .into(),
        ),
    )
}

fn export_view<'a>(
    row: &ExportRow,
    status: Option<&str>,
    downloadable: bool,
) -> Element<'a, Message> {
    let mut items = vec![modal::description(t(EXPORT_DESCRIPTION).to_owned())];
    if let Some(status) = status {
        items.push(modal::description(status.to_owned()));
        if downloadable {
            items.push(submit_button(
                t(DOWNLOAD_EXPORT),
                Kind::Secondary,
                row.downloading,
                Some(Message::DownloadExport),
            ));
        }
    }
    items.push(
        buttons::primary(t(EXPORT_MY_DATA))
            .width(Length::Shrink)
            .on_press_maybe(row.can_request.then_some(Message::ExportMyData))
            .into(),
    );
    data_section(DATA_EXPORT, items)
}

fn deletion_view<'a>() -> Element<'a, Message> {
    data_section(
        DATA_DELETION,
        vec![
            modal::description(t(DELETE_DESCRIPTION).to_owned()),
            buttons::primary(t(DELETE_MY_MESSAGES))
                .width(Length::Shrink)
                .style(palette::button::danger)
                .on_press(Message::DeleteMyMessages)
                .into(),
        ],
    )
}

/// `base` with the page's open modal over it: the data-request wizard, the question of a
/// "Direct messages" switch, or the voice-activity confirmation.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &data_request::State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    if let Some(wizard) = settings_pages::data_request_wizard(app) {
        let close = wrap(Message::Wizard(data_request::Message::Close));
        let inner = wrap.clone();
        let card = data_request::view(app, wizard, state)
            .map(move |message| inner(Message::Wizard(message)));
        return modal::over(base, card, close);
    }
    let dms = settings_pages::direct_messages(app);
    if let Some(question) = dms.question {
        let card = dm_question_view(question.senders, question.allow).map(wrap.clone());
        return modal::over(base, card, wrap(Message::CloseDm));
    }
    let now = app.notif_settings.now();
    if let Some(value) = settings_pages::voice_activity(app, now).confirm {
        let (title, body, confirm, kind) = if value {
            (SHARE_TITLE, SHARE_BODY, SHARE_CONFIRM, Kind::Primary)
        } else {
            (STOP_TITLE, STOP_BODY, STOP_CONFIRM, Kind::Danger)
        };
        let card = confirm_card(
            t(title),
            t(body).to_owned(),
            (t(confirm), kind),
            false,
            (Message::ConfirmVoiceActivity, Message::CloseVoiceActivity),
        )
        .map(wrap.clone());
        return modal::over(base, card, wrap(Message::CloseVoiceActivity));
    }
    base
}

/// `DirectMessagesConfirmModal` (`ConnectionsTab.tsx:94-191`): the title and question of
/// `senders` and `allow`, the per-community note, "Skip this step" and "Allow/Block for all
/// communities".
fn dm_question_view<'a>(senders: DmSenders, allow: bool) -> Element<'a, Message> {
    let (title, question) = match (senders, allow) {
        (DmSenders::Bots, true) => (ALLOW_BOTS_TITLE, ALLOW_BOTS_QUESTION),
        (DmSenders::Members, true) => (ALLOW_MEMBERS_TITLE, ALLOW_MEMBERS_QUESTION),
        (DmSenders::Bots, false) => (BLOCK_BOTS_TITLE, BLOCK_BOTS_QUESTION),
        (DmSenders::Members, false) => (BLOCK_MEMBERS_TITLE, BLOCK_MEMBERS_QUESTION),
    };
    let skip = buttons::secondary(t(SKIP_THIS_STEP))
        .width(Length::Shrink)
        .on_press(Message::AnswerDm(DmAnswer::Skip));
    let all = buttons::primary(t(if allow { ALLOW_FOR_ALL } else { BLOCK_FOR_ALL }))
        .width(Length::Shrink)
        .on_press(Message::AnswerDm(DmAnswer::ApplyToAll));
    let content = column![
        modal::description(t(question).to_owned()),
        modal::description(t(PER_COMMUNITY_NOTE).to_owned()),
    ]
    .spacing(DARK.spacing.s4);
    modal::card(
        t(title),
        Some(Message::CloseDm),
        content.into(),
        vec![skip.into(), all.into()],
        modal::SMALL,
    )
}

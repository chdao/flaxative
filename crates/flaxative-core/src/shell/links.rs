//! `fluxer://` and `flaxative://` links (Desktop shell spec §10.3, §12; plan Task 10).
//!
//! [`parse`] is the original's validation (`D/DeepLinks.ts:15-138`,
//! `normalizeDeepLinkForRenderer`) followed by its routes
//! (`feat/navigation/utils/DeepLinkUtils.ts:78-124`, `parseDeepLink`, and
//! `feat/user/components/settings_utils/UserSettingsDeepLinks.ts` for the settings paths):
//!
//! - the scheme is `fluxer` or `flaxative` (any case), the link at most [`MAX_LINK_BYTES`];
//! - no host and no query key that normalises (lower case, letters and digits only) to one
//!   of the instance-designating names — a link resolves against the account in the
//!   foreground and never changes the instance;
//! - none of `"'<>\|` nor a control character;
//! - no user name, password or port (a link never carries a credential).
//!
//! A link that passes is a [`DeepLink`]; one the client has no place for is
//! [`DeepLink::Unknown`], which raises the window and does nothing more. The running client's
//! handling (raise, the 1.5 s duplicate rule, the one link kept while logged out) is
//! [`crate::shell::instance`]'s.
//!
//! A link to an instance (an `http`/`https` link, multi-instance spec §7) is not a
//! [`DeepLink`] by itself: [`parse`] still refuses it. The [`Client`](crate::Client) finds the
//! account on its origin ([`link_origin`]) and hands that account the link without its host
//! ([`hostless`]), which then runs through [`parse`] like any other.
//!
//! Nothing here prints a link: [`LinkError`] names the problem and [`DeepLink`]'s `Debug`
//! names the route kind ([`DeepLink::kind`]), as the logs do.

use std::fmt;
use std::time::Duration;

use fluxer_proto::Snowflake;
use url::Url;

use crate::event::{InviteAction, ProfileTab, SettingsTab, UserAction};
use crate::registration::RegistrationLinkCode;

/// The longest link accepted, in bytes (spec §10.3).
pub const MAX_LINK_BYTES: usize = 2048;

/// The same link again within this long is dropped (`DUPLICATE_URL_SUPPRESS_MS`).
pub const DUPLICATE_WINDOW: Duration = Duration::from_millis(1_500);

/// The schemes the client answers to.
#[cfg(not(feature = "preview"))]
pub const SCHEMES: [&str; 2] = ["fluxer", "flaxative"];
/// The schemes the Flaxative Preview answers to: the daily build's and the
/// `flaxative-preview` scheme it registers (multi-instance spec §13).
#[cfg(feature = "preview")]
pub const SCHEMES: [&str; 3] = ["fluxer", "flaxative", "flaxative-preview"];

/// Host or query names that would designate another instance (`INSTANCE_DESIGNATING_KEYS`).
const INSTANCE_DESIGNATING_KEYS: [&str; 10] = [
    "api",
    "apibase",
    "apiendpoint",
    "domain",
    "endpoint",
    "gateway",
    "host",
    "instance",
    "instancekey",
    "origin",
];

/// The settings tabs a link may open, by the original's tab names
/// (`USER_SETTINGS_TAB_TYPES`); the ones the client has no tab for are left out.
const SETTINGS_TABS: [(&str, SettingsTab); 22] = [
    ("my_profile", SettingsTab::MyProfile),
    ("account_security", SettingsTab::AccountSecurity),
    ("plutonium", SettingsTab::Plutonium),
    ("gift_inventory", SettingsTab::GiftInventory),
    ("privacy_safety", SettingsTab::PrivacySafety),
    ("authorized_apps", SettingsTab::AuthorizedApps),
    ("blocked_users", SettingsTab::BlockedUsers),
    ("devices", SettingsTab::Devices),
    ("appearance", SettingsTab::Appearance),
    ("themes", SettingsTab::Themes),
    ("accessibility", SettingsTab::Accessibility),
    ("chat_settings", SettingsTab::ChatSettings),
    ("voice_video", SettingsTab::VoiceVideo),
    ("notifications", SettingsTab::Notifications),
    ("desktop_settings", SettingsTab::DesktopSettings),
    ("advanced_settings", SettingsTab::AdvancedSettings),
    ("embed_debugger", SettingsTab::EmbedDebugger),
    ("applications", SettingsTab::Applications),
    ("component_gallery", SettingsTab::ComponentGallery),
    ("language", SettingsTab::Language),
    ("keybinds", SettingsTab::Keybinds),
    ("linked_accounts", SettingsTab::LinkedAccounts),
];

/// The settings path (`USER_SETTINGS_DEEP_LINK_PATH`).
const SETTINGS_PATH: &str = "/settings/user";

/// Where a link goes. Its `Debug` names the route kind only.
#[derive(Clone, PartialEq, Eq)]
pub enum DeepLink {
    /// `invite/<code>`: the invite's accept modal. Never joins by itself.
    Invite(String),
    /// `users/<id>`: the user's profile.
    User(Snowflake),
    /// `channels/<guild>/<channel>[/<message>]`, or `channels/@me/<channel>[/<message>]`
    /// (`guild: None`).
    Channel {
        guild: Option<Snowflake>,
        channel: Snowflake,
        message: Option<Snowflake>,
    },
    /// `channels/@me`: the direct messages.
    Dms,
    /// `settings/user?tab=<tab>[&section=<section>]`.
    Settings(SettingsTab),
    /// `register?registration_url=<code>`: an admin's registration link (#1550,
    /// `buildAdminIssuedRegistrationUrl`; `readRegistrationUrlCode`). Signed out, it opens the
    /// registration form with the code, also on a closed instance; signed in it only raises
    /// the window, as the original sends a signed-in visitor of `/register` to the app.
    Register(RegistrationLinkCode),
    /// A valid link to nowhere the client has: the window is raised, nothing more.
    Unknown,
}

impl DeepLink {
    /// The route kind, the only part of a link that is logged.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Invite(_) => "invite",
            Self::User(_) => "user",
            Self::Channel { .. } => "channel",
            Self::Dms => "dms",
            Self::Settings(_) => "settings",
            Self::Register(_) => "register",
            Self::Unknown => "unknown",
        }
    }

    /// The existing actions the link stands for, in order (`navigateForTarget`, logged in).
    #[must_use]
    pub fn actions(&self) -> Vec<UserAction> {
        match self {
            // `InviteCommands.openAcceptModal` and `transitionTo(Routes.ME)`.
            Self::Invite(code) => vec![
                UserAction::SelectGuild(None),
                UserAction::Invite(InviteAction::OpenModal(code.clone())),
            ],
            // `navigateToLinkedUserProfile`: the home, then the profile.
            Self::User(user_id) => vec![
                UserAction::SelectGuild(None),
                UserAction::OpenProfileModal {
                    user_id: *user_id,
                    guild_id: None,
                    tab: ProfileTab::Overview,
                },
            ],
            Self::Channel {
                guild,
                channel,
                message,
            } => {
                let mut actions = vec![
                    UserAction::SelectGuild(*guild),
                    UserAction::SelectChannel(*channel),
                ];
                if let Some(message_id) = message {
                    actions.push(UserAction::JumpToMessage {
                        channel_id: *channel,
                        message_id: *message_id,
                    });
                }
                actions
            }
            Self::Dms => vec![UserAction::SelectGuild(None)],
            Self::Settings(tab) => vec![UserAction::OpenSettings(Some(*tab))],
            // Signed in there is no form to open; signed out, `instance` opens it at once.
            Self::Register(_) | Self::Unknown => Vec::new(),
        }
    }
}

impl fmt::Debug for DeepLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dms => f.write_str("Dms"),
            Self::Unknown => f.write_str("Unknown"),
            Self::Settings(tab) => f.debug_tuple("Settings").field(tab).finish(),
            Self::Invite(_) => f.write_str("Invite(…)"),
            Self::Register(_) => f.write_str("Register(…)"),
            Self::User(_) => f.write_str("User(…)"),
            Self::Channel { .. } => f.write_str("Channel(…)"),
        }
    }
}

/// Why a link was refused. Carries no part of the link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum LinkError {
    #[error("the link is longer than {MAX_LINK_BYTES} bytes")]
    TooLong,
    #[error("the link is not a fluxer:// or flaxative:// link")]
    Scheme,
    #[error("the link contains a forbidden character")]
    ForbiddenCharacter,
    #[error("the link tries to designate an instance")]
    DesignatesInstance,
    #[error("the link is malformed")]
    Malformed,
}

/// Validates a link and finds its route. Never panics, whatever `raw` holds.
///
/// # Errors
///
/// A [`LinkError`] when the link fails the original's validation (see the module).
pub fn parse(raw: &str) -> Result<DeepLink, LinkError> {
    if raw.len() > MAX_LINK_BYTES {
        return Err(LinkError::TooLong);
    }
    // `isAppProtocolUrl`: the scheme and something after it.
    let Some((scheme, rest)) = raw.split_once(':') else {
        return Err(LinkError::Scheme);
    };
    if rest.is_empty()
        || !SCHEMES
            .iter()
            .any(|known| scheme.eq_ignore_ascii_case(known))
    {
        return Err(LinkError::Scheme);
    }
    if raw.chars().any(forbidden) {
        return Err(LinkError::ForbiddenCharacter);
    }
    // `findRawInstanceDesignation`, on every link (the original only on those `URL` cannot
    // parse): it also sees a query hidden in the fragment.
    if raw_designates_instance(raw) {
        return Err(LinkError::DesignatesInstance);
    }
    let url = Url::parse(raw).map_err(|_| LinkError::Malformed)?;
    let host = url.host_str().unwrap_or_default();
    if designates_instance(&percent_decode(host))
        || url
            .query_pairs()
            .any(|(name, _)| designates_instance(&name))
    {
        return Err(LinkError::DesignatesInstance);
    }
    if !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
        return Err(LinkError::Malformed);
    }
    // `normalizeDeepLinkForRenderer`: the host is the path's first segment.
    let path = if host.is_empty() || host == "-" {
        url.path().to_owned()
    } else {
        format!("/{host}{}", url.path())
    };
    Ok(route(&path, &url))
}

/// The origin of a link to an instance: an `http` or `https` link (its web app's or its
/// invite host's), compared by scheme, host and port, never by host alone (multi-instance
/// spec §7, §11). `None` for a link of the client's own schemes, which names no instance and
/// goes to the front account as today, and for anything else.
#[must_use]
pub fn link_origin(url: &Url) -> Option<url::Origin> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let origin = url.origin();
    origin.is_tuple().then_some(origin)
}

/// A link to an instance (`raw`, parsed as `url`, which [`link_origin`] names) as the
/// client's own link without a host, for the account on that instance: `fluxer:/<path>` with
/// the query, or `fluxer:/invite/<code>` when the link is an invite link of that account's
/// invite host (`invite`, the code [`crate::invites::link_code`] found there). The result
/// passes [`parse`], so a link to an instance is held to the rules of every other link (an
/// instance-designating query key is still refused). Multi-instance plan, Task 27.
///
/// # Errors
///
/// A [`LinkError`] when the link is too long, holds a forbidden character, carries a user
/// name or a password, is not a link to an instance, or fails [`parse`] without its host.
pub fn hostless(raw: &str, url: &Url, invite: Option<&str>) -> Result<String, LinkError> {
    if raw.len() > MAX_LINK_BYTES {
        return Err(LinkError::TooLong);
    }
    if raw.chars().any(forbidden) {
        return Err(LinkError::ForbiddenCharacter);
    }
    if link_origin(url).is_none() {
        return Err(LinkError::Scheme);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(LinkError::Malformed);
    }
    let scheme = SCHEMES[0];
    let link = match invite {
        Some(code) => format!("{scheme}:/invite/{code}"),
        None => match url.query() {
            Some(query) => format!("{scheme}:{}?{query}", url.path()),
            None => format!("{scheme}:{}", url.path()),
        },
    };
    parse(&link)?;
    Ok(link)
}

/// `DEEP_LINK_RENDERER_PAYLOAD_BLOCKLIST`, with every control character.
fn forbidden(character: char) -> bool {
    matches!(character, '"' | '\'' | '<' | '>' | '\\' | '|') || character.is_control()
}

/// `designationKey` against `INSTANCE_DESIGNATING_KEYS`.
fn designates_instance(name: &str) -> bool {
    let key: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|character| character.to_ascii_lowercase())
        .collect();
    INSTANCE_DESIGNATING_KEYS.contains(&key.as_str())
}

/// `findRawInstanceDesignation`: every `[?&]name=` of the raw text, its name decoded.
fn raw_designates_instance(raw: &str) -> bool {
    raw.match_indices(['?', '&']).any(|(start, _)| {
        let rest = &raw[start + 1..];
        let end = rest.find(['=', '&', '#']).unwrap_or(rest.len());
        rest[end..].starts_with('=')
            && end > 0
            && designates_instance(&percent_decode(&rest[..end].replace('+', " ")))
    })
}

fn percent_decode(text: &str) -> String {
    url::form_urlencoded::parse(format!("x={}", text.replace('&', "%26")).as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default()
}

/// `parseDeepLink`'s routes, on the normalised path.
fn route(path: &str, url: &Url) -> DeepLink {
    let segments: Vec<&str> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    match segments.as_slice() {
        // `invite/<code>[/login]`.
        ["invite", code, rest @ ..] if rest.len() <= 1 => {
            invite_code(code).map_or(DeepLink::Unknown, |code| DeepLink::Invite(code.to_owned()))
        }
        ["users", id] => snowflake(id).map_or(DeepLink::Unknown, DeepLink::User),
        ["channels", "@me"] => DeepLink::Dms,
        // `readRegistrationUrlCode`: the first `registration_url`, trimmed, not empty.
        ["register"] => url
            .query_pairs()
            .find(|(name, _)| name == "registration_url")
            .and_then(|(_, code)| RegistrationLinkCode::new(&code))
            .map_or(DeepLink::Unknown, DeepLink::Register),
        ["channels", guild, channel, message @ ..] if message.len() <= 1 => {
            let guild = if *guild == "@me" {
                None
            } else {
                match snowflake(guild) {
                    Some(guild) => Some(guild),
                    None => return DeepLink::Unknown,
                }
            };
            let message = match message.first() {
                Some(message) => match snowflake(message) {
                    Some(message) => Some(message),
                    None => return DeepLink::Unknown,
                },
                None => None,
            };
            snowflake(channel).map_or(DeepLink::Unknown, |channel| DeepLink::Channel {
                guild,
                channel,
                message,
            })
        }
        _ => settings(path, url).map_or(DeepLink::Unknown, DeepLink::Settings),
    }
}

/// `parseUserSettingsDeepLinkPath`: the path without trailing slashes, the tab by name, a
/// section of `[A-Za-z0-9_-]` (the client opens the tab; it has no section anchors).
fn settings(path: &str, url: &Url) -> Option<SettingsTab> {
    if path.trim_end_matches('/') != SETTINGS_PATH {
        return None;
    }
    let mut tab = None;
    let mut section = None;
    for (name, value) in url.query_pairs() {
        match name.as_ref() {
            "tab" if tab.is_none() => tab = Some(value),
            "section" if section.is_none() => section = Some(value),
            _ => {}
        }
    }
    let tab = tab?;
    if let Some(section) = section.filter(|section| !section.trim().is_empty())
        && !safe_param(&section)
    {
        return None;
    }
    if !safe_param(&tab) {
        return None;
    }
    SETTINGS_TABS
        .iter()
        .find(|(name, _)| *name == tab)
        .map(|(_, tab)| *tab)
}

/// `SAFE_SETTINGS_PARAM_REGEX`: `^[A-Za-z0-9_-]+$`.
fn safe_param(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// An invite code as the client finds them in messages (letters, digits, `-`).
fn invite_code(code: &str) -> Option<&str> {
    (!code.is_empty()
        && code.len() <= 64
        && code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
    .then_some(code)
}

/// `isProbablyAValidSnowflake`: decimal digits that fit a `u64`.
fn snowflake(text: &str) -> Option<Snowflake> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().map(Snowflake)
}

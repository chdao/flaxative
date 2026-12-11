//! The text of system messages (`fork:fluxer_app/src/features/channel/components/SystemMessage.tsx`
//! and the components `MessageComponentUtils.tsx:33-105` picks per type; strings of
//! `features/messaging/utils/SystemMessageUtils.tsx:17-144` and the components' `<Trans>`),
//! shared by the message list (`flaxative-ui`'s `message_content::system`, which draws it) and
//! read aloud's narration (read aloud plan Task 2).
//!
//! The thread starter (21) is not a system message here ([`model`] returns `None`), nor are
//! plain messages, replies and the client's own system messages.

use flaxative_i18n::{Arg, msg, t, tf};
use fluxer_proto::{Message as ProtoMessage, MessageType, Snowflake, UserPartial};

use crate::App;
use crate::format::{FormatLocale, ListKind};
use crate::selectors::members::display_name;
use crate::voice::{VoiceConnection, VoiceTarget};

/// The welcomes of `SystemMessageUtils.getGuildJoinMessage`, in its order; one is picked by
/// the message id's timestamp modulo their number.
pub const JOIN_MESSAGES: [&str; 17] = [
    msg!("Glad you're here, {username}!"),
    msg!("Welcome, {username}! Make yourself at home."),
    msg!("Hello, {username}! Nice to have you here."),
    msg!("Hello, {username}! Jump in whenever you're ready."),
    msg!("Hey {username}, great to see you here!"),
    msg!("Hey there, {username}! Hope you enjoy your stay."),
    msg!("Hey, {username}, welcome aboard!"),
    msg!("Glad you made it, {username}!"),
    msg!("Welcome in, {username}!"),
    msg!("Welcome, {username}!"),
    msg!("Welcome, {username}! We're glad you're here."),
    msg!("Welcome, {username}! Hope you enjoy your time here."),
    msg!("Welcome, {username}! Your next conversation starts here."),
    msg!("Welcome, {username}. We're happy to have you here."),
    msg!("Great to see you, {username}! Welcome in."),
    msg!("You're here, {username}! Good to have you with us."),
    msg!("You've arrived, {username}! Let's get started."),
];

/// `SEE_ALL_THREADS_DESCRIPTOR`.
pub const SEE_ALL_THREADS: &str = msg!("See all threads");
/// `JOIN_THE_CALL_DESCRIPTOR`: the link of a call message while its call goes on.
pub const JOIN_THE_CALL: &str = msg!("Join the call");
/// `STARTED_A_THREAD_DESCRIPTOR`: the thread created message's words after the author.
pub const STARTED_A_THREAD: &str = msg!("started a thread");
/// `A_FEW_SECONDS_DESCRIPTOR`: a call that lasted under a minute.
pub const A_FEW_SECONDS: &str = msg!("a few seconds");

/// `A_MINUTE_DESCRIPTOR`: a call that lasted about a minute.
const A_MINUTE: &str = msg!("a minute");

/// `DURATION_UNITS` of `CallMessage.tsx`: each unit, its length in minutes, and its words for
/// one (`MESSAGE_1_YEAR_DESCRIPTOR` …) and for more (`YEARS_DESCRIPTOR` …: `countLabel` is the
/// count as the language writes it, `count` picks the plural form).
const CALL_DURATION_UNITS: [(u64, &str, &str); 6] = [
    (
        525_600,
        msg!("1 year"),
        msg!("{count, plural, one {{countLabel} year} other {{countLabel} years}}"),
    ),
    (
        43_800,
        msg!("1 month"),
        msg!("{count, plural, one {{countLabel} month} other {{countLabel} months}}"),
    ),
    (
        10_080,
        msg!("1 week"),
        msg!("{count, plural, one {{countLabel} week} other {{countLabel} weeks}}"),
    ),
    (
        1_440,
        msg!("1 day"),
        msg!("{count, plural, one {{countLabel} day} other {{countLabel} days}}"),
    ),
    (
        60,
        msg!("1 hour"),
        msg!("{count, plural, one {{countLabel} hour} other {{countLabel} hours}}"),
    ),
    (
        1,
        A_MINUTE,
        msg!("{count, plural, one {{countLabel} minute} other {{countLabel} minutes}}"),
    ),
];

/// The locale of the interface language, for its numbers and lists (`en-US` for a language
/// ICU does not know, and for the pseudo-locale).
fn language_locale() -> FormatLocale {
    FormatLocale::from_tag(flaxative_i18n::language())
}

/// How long a call lasted, as a call message says it (`CallMessage.tsx`
/// `formatCallDuration`): "a few seconds" under a minute, else the minutes rounded up, split
/// into years, months, weeks, days, hours and minutes, each that is not zero, joined as a
/// list of the interface language ("1 hour and 5 minutes", [`conjunction`]).
#[must_use]
pub fn call_duration(seconds: u64) -> String {
    if seconds < 60 {
        return t(A_FEW_SECONDS).to_owned();
    }
    let locale = language_locale();
    let mut remaining = seconds.div_ceil(60).max(1);
    let mut parts: Vec<String> = Vec::new();
    for (minutes, one, many) in CALL_DURATION_UNITS {
        if remaining < minutes {
            continue;
        }
        let count = remaining / minutes;
        remaining -= count * minutes;
        parts.push(if count == 1 {
            t(one).to_owned()
        } else {
            // Plain digits in `en-US`, as before; the language's digits and grouping else.
            let label = if locale.is_en_us() {
                count.to_string()
            } else {
                crate::format::number(count as f64, &locale)
            };
            tf!(many, count = count, countLabel = label)
        });
    }
    if parts.is_empty() {
        return t(A_MINUTE).to_owned();
    }
    conjunction(&parts)
}

/// `Intl.ListFormat(locale, {type: 'conjunction', style: 'long'})` in the interface language:
/// in `en-US` "a and b", "a, b, and c" (written here, as before); else
/// [`crate::format::list`].
#[must_use]
pub fn conjunction(parts: &[String]) -> String {
    let locale = language_locale();
    if !locale.is_en_us() {
        return crate::format::list(parts, ListKind::And, &locale);
    }
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// Which icon a system message has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemIcon {
    /// `ArrowRightIcon` in green: a member joined.
    Join,
    /// `PushPinIcon` (fill).
    Pin,
    /// `UserPlusIcon` in green.
    RecipientAdd,
    /// `UserMinusIcon` in red.
    RecipientRemove,
    /// `PencilSimpleIcon`.
    NameChange,
    /// `ImageSquareIcon`.
    IconChange,
    /// `PhoneIcon` (fill) in `--status-online`: a call going on, or one the user was in.
    Call,
    /// `PhoneIcon` (fill) flipped, in `--text-tertiary-muted`: a call the user missed.
    MissedCall,
    /// `ChatsIcon`.
    ThreadCreated,
    /// `ArrowRightIcon` in green: the channel follows an announcement channel.
    FollowAdd,
}

/// What a link of a system message does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    /// "a message" of the pin message: the pinned message.
    JumpToMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// "all pinned messages": the channel's pins.
    OpenPins(Snowflake),
    /// The name of a thread the client knows: open it.
    OpenThread(Snowflake),
    /// "See all threads" of the thread created message: the thread browser of the channel
    /// (`UserAction::OpenThreadBrowser`, Text chat 38).
    SeeAllThreads(Snowflake),
    /// "Join the call" of a call message while its call goes on: join the DM's call
    /// (`CallCommands.joinCall`, `UserAction::AcceptCall`).
    JoinCall(Snowflake),
}

/// A piece of a system message's sentence.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    /// A person (`SystemMessageUsername`): their name in their role colour; a click opens
    /// their profile.
    User {
        user_id: Snowflake,
        name: String,
        /// The highest coloured role's colour, `0xRRGGBB`.
        color: Option<u32>,
    },
    /// A name that is not a link (a group DM's name, a followed channel).
    Name(String),
    /// A guild channel's or thread's name, which may hold custom emoji tokens
    /// ([`crate::channel_name`]): drawn with their images, read as `:name:`; a link when the
    /// thread is known.
    Channel {
        name: String,
        link: Option<Link>,
    },
    /// `.systemMessageLink`.
    Link {
        label: String,
        link: Link,
    },
}

impl Part {
    /// The words of the part: a channel's custom emoji are their `:name:`.
    #[must_use]
    pub fn text(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Text(text) | Self::Name(text) => std::borrow::Cow::Borrowed(text),
            Self::User { name, .. } => std::borrow::Cow::Borrowed(name),
            Self::Link { label, .. } => std::borrow::Cow::Borrowed(label),
            Self::Channel { name, .. } => crate::channel_name::plain(name),
        }
    }
}

/// What a system message shows.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemModel {
    pub icon: SystemIcon,
    pub parts: Vec<Part>,
}

impl SystemModel {
    /// The sentence as plain text.
    #[must_use]
    pub fn text(&self) -> String {
        self.parts.iter().map(Part::text).collect()
    }
}

/// Which of [`JOIN_MESSAGES`] the join `id` shows: its timestamp in milliseconds modulo
/// their number (`SnowflakeUtils.extractTimestamp(messageId) % messageList.length`).
#[must_use]
pub fn join_message_index(id: Snowflake) -> usize {
    // The modulus is 17: the remainder always fits.
    usize::try_from(id.timestamp_millis() % JOIN_MESSAGES.len() as u64).unwrap_or(0)
}

/// The person `user` in the sentence: their nickname in the guild, else their name.
fn person(app: &App, guild: Option<Snowflake>, user: &UserPartial) -> Part {
    Part::User {
        user_id: user.id,
        name: author_name(app, guild, user),
        color: author_color(app, guild, user.id),
    }
}

/// What fills a numbered tag of a system message's sentence ([`sentence`]).
enum Slot {
    /// `<n/>`: this part (a person).
    Part(Part),
    /// `<n>…</n>`: a link whose label is the tag's text.
    Link(Link),
    /// `<n>…</n>`: the tag's text, not a link.
    Text,
}

/// The first of the private-use characters that stand for a component argument while a
/// sentence is rendered ([`sentence`]): `{nameComponent}` and the like are parts (a name drawn
/// in bold), not text.
const COMPONENT_MARK: u32 = 0xE000;

/// The sentence `source` (one message of the original, with the author and the other people
/// as numbered tags and the names as arguments) in the interface language, as parts: tag `n`
/// is filled by `slots[n]`, the argument `components[i].0` by the part `components[i].1` (a
/// [`Part::Text`] one is plain text of the sentence). The text between them is
/// [`Part::Text`], as the pieces of the sentence were before it was one message.
fn sentence(
    source: &'static str,
    slots: Vec<Slot>,
    components: Vec<(&'static str, Part)>,
) -> Vec<Part> {
    let marks: Vec<String> = components
        .iter()
        .enumerate()
        .map(|(index, (_, part))| match part {
            Part::Text(text) => text.clone(),
            _ => u32::try_from(index)
                .ok()
                .and_then(|index| char::from_u32(COMPONENT_MARK + index))
                .map_or_else(String::new, String::from),
        })
        .collect();
    let args: Vec<(&'static str, Arg<'_>)> = components
        .iter()
        .zip(&marks)
        .map(|((name, _), mark)| (*name, Arg::Text(mark)))
        .collect();
    let mut slots: Vec<Option<Slot>> = slots.into_iter().map(Some).collect();
    let mut components: Vec<Option<Part>> =
        components.into_iter().map(|(_, part)| Some(part)).collect();
    let mut parts = Vec::new();
    for piece in flaxative_i18n::t_rich(source, &args) {
        match piece {
            flaxative_i18n::Part::Text(text) => {
                split_components(&text, &mut components, &mut parts);
            }
            flaxative_i18n::Part::Tag(index, inner) => {
                let label = tag_text(&inner);
                match slots.get_mut(usize::from(index)).and_then(Option::take) {
                    Some(Slot::Part(part)) => parts.push(part),
                    Some(Slot::Link(link)) => parts.push(Part::Link { label, link }),
                    Some(Slot::Text) | None => parts.push(Part::Text(label)),
                }
            }
        }
    }
    parts
}

/// The text inside a tag, any tags within it left out.
fn tag_text(parts: &[flaxative_i18n::Part]) -> String {
    parts
        .iter()
        .map(|part| match part {
            flaxative_i18n::Part::Text(text) => text.clone(),
            flaxative_i18n::Part::Tag(_, inner) => tag_text(inner),
        })
        .collect()
}

/// `text` as parts: the marks of [`sentence`] replaced by their components, the rest
/// [`Part::Text`].
fn split_components(text: &str, components: &mut [Option<Part>], parts: &mut Vec<Part>) {
    let mut rest = text;
    while let Some((at, mark)) = rest
        .char_indices()
        .find(|(_, c)| (COMPONENT_MARK..COMPONENT_MARK + 0x100).contains(&u32::from(*c)))
    {
        parts.push(Part::Text(rest[..at].to_owned()));
        let index = (u32::from(mark) - COMPONENT_MARK) as usize;
        if let Some(part) = components.get_mut(index).and_then(Option::take) {
            parts.push(part);
        }
        rest = &rest[at + mark.len_utf8()..];
    }
    parts.push(Part::Text(rest.to_owned()));
}

/// The system message `message` is, or `None` for a message the row draws as a user's.
#[must_use]
pub fn model(app: &App, message: &ProtoMessage, guild: Option<Snowflake>) -> Option<SystemModel> {
    let author = person(app, guild, &message.author);
    let channel_id = message.channel_id;
    let first_mention = message.mentions.first();
    let (icon, parts) = match message.r#type {
        MessageType::UserJoin => {
            let template = JOIN_MESSAGES[join_message_index(message.id)];
            (
                SystemIcon::Join,
                sentence(template, Vec::new(), vec![("username", author)]),
            )
        }
        MessageType::ChannelPinnedMessage => {
            let pinned = message.message_reference.as_ref().and_then(|reference| {
                Some(Link::JumpToMessage {
                    channel_id: reference.channel_id,
                    message_id: reference.message_id?,
                })
            });
            let a_message = pinned.map_or(Slot::Text, Slot::Link);
            (
                SystemIcon::Pin,
                sentence(
                    msg!(
                        "<0/> pinned <1>a message</1> to this channel. See <2>all pinned messages</2>."
                    ),
                    vec![
                        Slot::Part(author),
                        a_message,
                        Slot::Link(Link::OpenPins(channel_id)),
                    ],
                    Vec::new(),
                ),
            )
        }
        MessageType::RecipientAdd => {
            let added = first_mention.filter(|user| app.users.get(user.id).is_some());
            let parts = match added {
                Some(user) => sentence(
                    msg!("<0/> added <1/> to the group."),
                    vec![Slot::Part(author), Slot::Part(person(app, guild, user))],
                    Vec::new(),
                ),
                None => sentence(
                    msg!("<0/> added someone to the group."),
                    vec![Slot::Part(author)],
                    Vec::new(),
                ),
            };
            (SystemIcon::RecipientAdd, parts)
        }
        MessageType::RecipientRemove => {
            let removed = first_mention;
            let parts = match removed {
                Some(user) if user.id == message.author.id => sentence(
                    msg!("<0/> has left the group."),
                    vec![Slot::Part(author)],
                    Vec::new(),
                ),
                Some(user) if app.users.get(user.id).is_some() => sentence(
                    msg!("<0/> removed <1/> from the group."),
                    vec![Slot::Part(author), Slot::Part(person(app, guild, user))],
                    Vec::new(),
                ),
                _ => sentence(
                    msg!("<0/> removed someone from the group."),
                    vec![Slot::Part(author)],
                    Vec::new(),
                ),
            };
            (SystemIcon::RecipientRemove, parts)
        }
        MessageType::ChannelNameChange => {
            let parts = if message.content.is_empty() {
                sentence(
                    msg!("<0/> changed the channel name."),
                    vec![Slot::Part(author)],
                    Vec::new(),
                )
            } else {
                // A guild channel's name may hold custom emoji; a group DM's is text.
                let name = if guild.is_some() {
                    Part::Channel {
                        name: message.content.clone(),
                        link: None,
                    }
                } else {
                    Part::Name(message.content.clone())
                };
                sentence(
                    msg!("<0/> changed the channel name to {nameComponent}."),
                    vec![Slot::Part(author)],
                    vec![("nameComponent", name)],
                )
            };
            (SystemIcon::NameChange, parts)
        }
        MessageType::ChannelIconChange => (
            SystemIcon::IconChange,
            sentence(
                msg!("<0/> changed the channel icon."),
                vec![Slot::Part(author)],
                Vec::new(),
            ),
        ),
        MessageType::Call => call(app, message, author),
        MessageType::ChannelFollowAdd => (
            SystemIcon::FollowAdd,
            sentence(
                msg!(
                    "<0/> followed {sourceComponent} into this channel. Messages published there will appear here."
                ),
                vec![Slot::Part(author)],
                vec![("sourceComponent", Part::Name(message.content.clone()))],
            ),
        ),
        MessageType::ThreadCreated => {
            let thread = message
                .message_reference
                .as_ref()
                .map(|reference| reference.channel_id);
            let known = thread.filter(|id| app.channels.by_id.contains_key(id));
            let name = known
                .and_then(|id| app.channels.by_id.get(&id))
                .and_then(|channel| channel.name.clone())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| message.content.clone());
            let name = Part::Channel {
                name,
                link: known.map(Link::OpenThread),
            };
            // `ThreadSystemMessages.tsx` `ThreadCreatedMessage` draws it in pieces too.
            (
                SystemIcon::ThreadCreated,
                vec![
                    author,
                    Part::Text(format!(" {} ", t(STARTED_A_THREAD))),
                    name,
                    Part::Text(". ".to_owned()),
                    Part::Link {
                        label: t(SEE_ALL_THREADS).to_owned(),
                        link: Link::SeeAllThreads(channel_id),
                    },
                ],
            )
        }
        _ => return None,
    };
    let parts = parts
        .into_iter()
        .filter(|part| !part.text().is_empty())
        .collect();
    Some(SystemModel { icon, parts })
}

/// A call message (`CallMessage.tsx`): a call going on says so, with "Join the call" while it
/// can be joined; an ended one says how long it lasted, to the user who missed it as "You
/// missed a call from ..." with the icon flipped and muted. A message without its `call` reads
/// as a call going on.
fn call(app: &App, message: &ProtoMessage, author: Part) -> (SystemIcon, Vec<Part>) {
    let ended = message
        .call
        .as_ref()
        .and_then(|call| call.ended_timestamp.map(|ended| (call, ended)));
    let Some((call, ended)) = ended else {
        let mut parts = sentence(
            msg!("<0/> started a call."),
            vec![Slot::Part(author)],
            Vec::new(),
        );
        if call_joinable(app, message.channel_id) {
            parts.push(Part::Text(" ".to_owned()));
            parts.push(Part::Link {
                label: t(JOIN_THE_CALL).to_owned(),
                link: Link::JoinCall(message.channel_id),
            });
        }
        return (SystemIcon::Call, parts);
    };
    let millis = ended.unix_millis() - message.timestamp.unix_millis();
    let duration = call_duration(u64::try_from(millis).unwrap_or(0) / 1000);
    let me = app.session.user().map(|user| user.id);
    let missed = me.is_some_and(|me| me != message.author.id && !call.participants.contains(&me));
    if missed {
        (
            SystemIcon::MissedCall,
            sentence(
                msg!("You missed a call from <0/> that lasted {durationText}."),
                vec![Slot::Part(author)],
                vec![("durationText", Part::Text(duration))],
            ),
        )
    } else {
        (
            SystemIcon::Call,
            sentence(
                msg!("<0/> started a call that lasted {durationText}."),
                vec![Slot::Part(author)],
                vec![("durationText", Part::Text(duration))],
            ),
        )
    }
}

/// Whether `message` is a thread's starter (`THREAD_STARTER_MESSAGE`, 21), which the thread
/// view draws (`ThreadSystemMessages.tsx` `ThreadStarterMessage`, Text chat 44).
#[must_use]
pub fn is_thread_starter(message: &ProtoMessage) -> bool {
    message.r#type == MessageType::ThreadStarterMessage
}

/// The colour (`0xRRGGBB`) of the highest role of `user` in `guild` that has a colour.
#[must_use]
pub fn author_color(app: &App, guild: Option<Snowflake>, user: Snowflake) -> Option<u32> {
    let record = app.guilds.by_id.get(&guild?)?;
    let member = record.members.get(&user)?;
    member
        .roles
        .iter()
        .filter_map(|role| record.roles.get(role))
        .filter(|role| role.color != 0)
        .max_by_key(|role| (role.position, std::cmp::Reverse(role.id)))
        .map(|role| role.color)
}

/// The name of `author`: their nickname in `guild`, else their name as the store or the
/// message has it.
#[must_use]
pub fn author_name(app: &App, guild: Option<Snowflake>, author: &UserPartial) -> String {
    // The store knows every author it was shown; a row drawn from anything else still
    // has the name the message came with.
    if app.users.get(author.id).is_some() {
        return display_name(app, author.id, guild);
    }
    [
        author.global_name.as_deref(),
        Some(author.username.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|name| !name.is_empty())
    .map_or_else(|| display_name(app, author.id, guild), str::to_owned)
}

/// Whether the call of the DM `channel_id` can be joined from its call message's "Join the
/// call" (`CallMessage.tsx` `shouldShowJoinLink`, `useCallHeaderState`): the call goes on,
/// with someone in it or rung, and this device is neither in it nor on its way there, nor rung
/// by it.
#[must_use]
pub fn call_joinable(app: &App, channel_id: Snowflake) -> bool {
    let Some(call) = app.voice.calls.by_channel.get(&channel_id) else {
        return false;
    };
    let someone_in_it =
        !call.voice_states.is_empty() || app.voice.states.in_channel(channel_id).next().is_some();
    let going_on = !call.ringing.is_empty() || someone_in_it;
    let connection = &app.voice.connection;
    let in_call = !matches!(connection, VoiceConnection::Failed { .. })
        && connection.target()
            == Some(VoiceTarget {
                guild_id: None,
                channel_id,
            });
    going_on && !in_call && app.voice.calls.incoming != Some(channel_id)
}

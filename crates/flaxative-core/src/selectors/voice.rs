//! Who is in a voice channel, as the sidebar lists them (`VoiceParticipantsList.tsx`,
//! `VoiceParticipantSortUtils.ts` and `ChannelItem.tsx` in the fork), who is speaking and
//! the voice ping.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::iter::Peekable;
use std::str::Chars;
use std::time::Duration;

use fluxer_proto::Snowflake;

use crate::app::App;
use crate::selectors::members::display_name;

/// One connection in a voice channel, as the sidebar shows it. A user in the channel from
/// several devices has one row per device, next to each other, each with the same
/// [`devices`](Self::devices).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceParticipantRow {
    pub user_id: Snowflake,
    /// Which of the user's devices; unique in the list.
    pub connection_id: String,
    /// As [`display_name`] gives it for the channel's guild.
    pub display_name: String,
    /// The user's avatar hash; `None` for the default avatar and for a user the client has
    /// never seen. Turn it into an image with [`avatar_url`](crate::avatar_url).
    pub avatar: Option<String>,
    pub self_mute: bool,
    pub self_deaf: bool,
    /// Muted by a moderator.
    pub server_mute: bool,
    /// Deafened by a moderator.
    pub server_deaf: bool,
    /// The user lacks the permission to speak in the channel.
    pub suppress: bool,
    /// The camera is on.
    pub video: bool,
    /// A screen share is on.
    pub stream: bool,
    pub is_mobile: bool,
    /// This connection is shown speaking: it is in the room with this client (or is this
    /// client's own), makes sound and does not show as muted. For the user as a whole, see
    /// [`is_speaking`].
    pub speaking: bool,
    /// How many connections this user has in the channel, this one included.
    pub devices: u8,
}

/// The participants of a voice channel in the sidebar's order: by display name the way the
/// original's collator compares them (case does not count, digit runs compare as numbers),
/// then by user id; the devices of one user together, by connection id. Users the client
/// has never seen come last.
///
/// Empty for a channel nobody is in, whether the client knows the channel or not.
///
/// Two things the original does are left to the view: it keeps the name a participant had
/// when they joined for as long as they stay, and among equal names it keeps the order of
/// arrival.
#[must_use]
pub fn voice_channel_participants(app: &App, channel_id: Snowflake) -> Vec<VoiceParticipantRow> {
    voice_channels_participants(app, &[channel_id])
}

/// [`voice_channel_participants`] for the people of several voice channels sorted together,
/// as the original's collapsed category sorts the users of all its voice channels
/// (`CollapsedCategoryVoiceParticipants.tsx`, `sortVoiceParticipantItemsWithSnapshot`, #111).
/// `devices` counts a user's connections in their own channel.
#[must_use]
pub fn voice_channels_participants(
    app: &App,
    channel_ids: &[Snowflake],
) -> Vec<VoiceParticipantRow> {
    let states = || {
        channel_ids
            .iter()
            .flat_map(|channel_id| app.voice.states.in_channel(*channel_id))
    };
    let mut devices: HashMap<(Option<Snowflake>, Snowflake), u8> = HashMap::new();
    for state in states() {
        let count = devices
            .entry((state.channel_id, state.user_id))
            .or_default();
        *count = count.saturating_add(1);
    }

    let me = app.session.user().map(|user| user.id);
    let mut rows: Vec<(bool, VoiceParticipantRow)> = states()
        .map(|state| {
            let user = app.users.get(state.user_id);
            let row = VoiceParticipantRow {
                user_id: state.user_id,
                connection_id: state.connection_id.clone(),
                display_name: display_name(app, state.user_id, state.guild_id),
                avatar: user
                    .and_then(|user| user.avatar.clone())
                    .filter(|hash| !hash.is_empty()),
                self_mute: state.self_mute,
                self_deaf: state.self_deaf,
                server_mute: state.mute,
                server_deaf: state.deaf,
                suppress: state.suppress,
                video: state.self_video,
                stream: state.self_stream,
                is_mobile: state.is_mobile,
                speaking: app.voice.connection_speaking(
                    &app.machine.voice,
                    state.user_id,
                    &state.connection_id,
                    me,
                ),
                devices: devices
                    .get(&(state.channel_id, state.user_id))
                    .copied()
                    .unwrap_or(1),
            };
            let known = user.is_some() || known_member(app, state.guild_id, state.user_id);
            (!known, row)
        })
        .collect();
    rows.sort_by(|(a_unknown, a), (b_unknown, b)| {
        a_unknown
            .cmp(b_unknown)
            .then_with(|| collate(&a.display_name, &b.display_name))
            .then_with(|| a.user_id.cmp(&b.user_id))
            .then_with(|| a.connection_id.cmp(&b.connection_id))
    });
    rows.into_iter().map(|(_, row)| row).collect()
}

/// The number shown beside a voice channel with a user limit. As the original, it counts
/// connections: a user in the channel from two devices counts twice.
#[must_use]
pub fn voice_channel_user_count(app: &App, channel_id: Snowflake) -> usize {
    app.voice.states.in_channel(channel_id).count()
}

/// Whether a user is shown speaking (Voice spec §5.2 "Speaking"): one of their devices is
/// in the room with this client, LiveKit counts it among the active speakers or the level
/// of its audio says so, and it does not show as muted. For the logged-in user it is
/// [`self_speaking`], or another of their devices speaking.
#[must_use]
pub fn is_speaking(app: &App, user_id: Snowflake) -> bool {
    let me = app.session.user().map(|user| user.id);
    app.voice.user_speaking(&app.machine.voice, user_id, me)
}

/// Whether this client's own microphone is shown speaking: the processed signal, behind
/// the gate, carries speech while the microphone is not muted or deafened.
#[must_use]
pub fn self_speaking(app: &App) -> bool {
    app.voice.self_speaking(&app.machine.voice)
}

/// The voice ping: the last round-trip time of the room's signalling connection. `None`
/// outside a room and until the room reported one. The samples before it are in
/// [`LiveRoom::rtt_history`](crate::voice::LiveRoom::rtt_history).
#[must_use]
pub fn voice_ping(app: &App) -> Option<Duration> {
    app.voice.live.rtt()
}

/// The voice badge on a guild's icon in the rail (`sidebar_nav/VoiceBadge.tsx`,
/// `useSidebarVoiceSummary.ts` `resolveVoiceBadgeActivity`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VoiceBadge {
    /// Somebody is in a voice channel (`'voice'`).
    Voice,
    /// Somebody shares their screen (`'screenshare'`); wins over the others.
    ScreenShare,
    /// Somebody has a camera on and nobody shares (`'video'`).
    Video,
}

/// The voice badge of a guild, from the voice states of its channels; `None` while nobody is
/// in one.
#[must_use]
pub fn guild_voice_badge(app: &App, guild_id: Snowflake) -> Option<VoiceBadge> {
    voice_badge_of(
        app.voice
            .states
            .iter()
            .filter(|state| state.guild_id == Some(guild_id) && state.channel_id.is_some())
            .map(|state| (state.self_video, state.self_stream)),
    )
}

/// The voice badge of a DM or group DM on the rail (`GuildListDMItem.tsx:197`
/// `voiceBadgeActivity`), from who is in its call: as the gateway announced the call
/// (`CALL_CREATE`, `CALL_UPDATE`) and as the voice states say; `None` while nobody is in it.
#[must_use]
pub fn dm_voice_badge(app: &App, channel_id: Snowflake) -> Option<VoiceBadge> {
    let announced = app
        .voice
        .calls
        .by_channel
        .get(&channel_id)
        .into_iter()
        .flat_map(|call| &call.voice_states)
        .map(|state| (state.self_video, state.self_stream));
    let states = app
        .voice
        .states
        .in_channel(channel_id)
        .map(|state| (state.self_video, state.self_stream));
    voice_badge_of(announced.chain(states))
}

/// `resolveVoiceBadgeActivity` over the `(self_video, self_stream)` of the voice states of a
/// guild or a call: a share wins, then a camera, else plain voice; `None` without a state.
fn voice_badge_of(states: impl Iterator<Item = (bool, bool)>) -> Option<VoiceBadge> {
    let mut states = states.peekable();
    states.peek()?;
    let (mut video, mut stream) = (false, false);
    for (self_video, self_stream) in states {
        video |= self_video;
        stream |= self_stream;
    }
    Some(if stream {
        VoiceBadge::ScreenShare
    } else if video {
        VoiceBadge::Video
    } else {
        VoiceBadge::Voice
    })
}

fn known_member(app: &App, guild_id: Option<Snowflake>, user_id: Snowflake) -> bool {
    guild_id
        .and_then(|guild_id| app.guilds.by_id.get(&guild_id))
        .is_some_and(|record| record.members.contains_key(&user_id))
}

/// `Intl.Collator(undefined, {numeric: true, sensitivity: 'base'})`, as far as it goes
/// without the Unicode collation tables: letters compare without case, runs of ASCII digits
/// by their value. Accents still count and scripts sort by code point.
pub(crate) fn collate(a: &str, b: &str) -> Ordering {
    let mut a = a.chars().peekable();
    let mut b = b.chars().peekable();
    loop {
        let (Some(x), Some(y)) = (a.peek().copied(), b.peek().copied()) else {
            // The shorter one first.
            return a.peek().is_some().cmp(&b.peek().is_some());
        };
        let ordering = if x.is_ascii_digit() && y.is_ascii_digit() {
            let (x, y) = (digit_run(&mut a), digit_run(&mut b));
            // Without leading zeros, the longer run is the larger number.
            x.len().cmp(&y.len()).then_with(|| x.cmp(&y))
        } else {
            a.next();
            b.next();
            x.to_lowercase().cmp(y.to_lowercase())
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
}

/// Takes the digits at the front, without their leading zeros.
fn digit_run(chars: &mut Peekable<Chars<'_>>) -> String {
    let mut digits = String::new();
    while let Some(digit) = chars.next_if(char::is_ascii_digit) {
        if digit != '0' || !digits.is_empty() {
            digits.push(digit);
        }
    }
    digits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collate_ignores_case_and_reads_numbers() {
        assert_eq!(collate("ada", "Ada"), Ordering::Equal);
        assert_eq!(collate("ada", "Bob"), Ordering::Less);
        assert_eq!(collate("Zed", "bob"), Ordering::Greater);
        assert_eq!(collate("user2", "user10"), Ordering::Less);
        assert_eq!(collate("user02", "user2"), Ordering::Equal);
        assert_eq!(collate("user", "user1"), Ordering::Less);
        assert_eq!(collate("", ""), Ordering::Equal);
        assert_eq!(collate("9", "a"), Ordering::Less);
        // Longer than any integer type.
        assert_eq!(
            collate(
                "1000000000000000000000000000001",
                "1000000000000000000000000000000"
            ),
            Ordering::Greater
        );
    }
}

//! What the overlay shows, over time (Overlay spec §5.1, §8.1-§8.2): the [`Presenter`].
//!
//! It takes the voice status snapshot, the settings and the visibility verdict
//! ([`PresenterInput`]) — nothing else, so that it can later run in a separate process fed by
//! the status API — and the time as an argument: `flaxative-core` has no clock. It owns
//! everything that depends on time (the speaking linger, the notes' expiry, the preview's
//! end) and says when it next needs to be asked again ([`Presented::next_deadline_ms`]);
//! between deadlines and input changes nothing changes, so nothing is drawn.

use std::collections::BTreeMap;

use fluxer_proto::Snowflake;
use fluxer_proto::status::{
    VoiceStatusConnectionState, VoiceStatusParticipant, VoiceStatusPayload,
};

use crate::media_urls::default_avatar_index;

use super::frame::{
    AvatarRef, Banner, DeafMark, LINGER_MS, MAX_NOTES, MAX_ROWS, MuteMark, NOTE_MS, NOTE_STORM,
    NoteKind, OverlayFrame, OverlayNote, OverlayRow, PREVIEW_MS,
};
use super::settings::{OverlayList, OverlaySettings};
use super::visibility::{HiddenBecause, Verdict};

/// What the presenter is given: [`overlay::input`](super::input) makes it from the store,
/// except `opaque`, which the runtime knows from its surface.
#[derive(Clone, Debug, PartialEq)]
pub struct PresenterInput {
    /// The voice status snapshot ([`voice_status`](crate::selectors::voice_status::voice_status));
    /// `None` before login.
    pub status: Option<VoiceStatusPayload>,
    pub settings: OverlaySettings,
    pub verdict: Verdict,
    /// The surface cannot blend: the frame is drawn opaque.
    pub opaque: bool,
}

/// What the presenter answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Presented {
    /// The picture; `None` unmaps the window (hidden, or nothing to show).
    pub frame: Option<OverlayFrame>,
    /// When to call [`Presenter::update`] again with the same input, in the caller's
    /// milliseconds; `None` when nothing changes until the input does.
    pub next_deadline_ms: Option<u64>,
}

/// Where a user's speaking stands, for the linger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Speech {
    Speaking,
    /// Stopped at this time; the row lingers until [`LINGER_MS`] after.
    Stopped(u64),
}

/// A participant of the last snapshot, for the notes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Member {
    user_id: String,
    name: String,
    avatar: AvatarRef,
    is_self: bool,
}

/// The overlay's presenter. One per overlay runtime; [`Presenter::update`] after every
/// input change and at every deadline it gave.
#[derive(Clone, Debug, Default)]
pub struct Presenter {
    /// The channel of the last snapshot; another one starts a new call.
    call: Option<String>,
    /// The last snapshot's participants, in its order.
    members: Vec<Member>,
    speech: BTreeMap<String, Speech>,
    /// The notes shown, oldest first, with the time each ends.
    notes: Vec<(OverlayNote, u64)>,
    /// The end of the preview, while one runs.
    preview_until: Option<u64>,
}

impl Presenter {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// "Show a preview": the sample rows for [`PREVIEW_MS`] from `now_ms`, whatever the
    /// verdict says but [`HiddenBecause::NoBackend`] (spec §7, §9). The caller then calls
    /// [`update`](Self::update).
    pub fn preview(&mut self, now_ms: u64) {
        self.preview_until = Some(now_ms.saturating_add(PREVIEW_MS));
    }

    /// The frame for `input` at `now_ms`, and when to ask again.
    pub fn update(&mut self, input: PresenterInput, now_ms: u64) -> Presented {
        let PresenterInput {
            status,
            settings,
            verdict,
            opaque,
        } = input;
        self.notes.retain(|(_, until)| *until > now_ms);
        if self.preview_until.is_some_and(|until| until <= now_ms) {
            self.preview_until = None;
        }
        if !settings.join_leave_notes {
            self.notes.clear();
        }

        let in_room = status.as_ref().and_then(|status| {
            status
                .channel
                .as_ref()
                .map(|channel| (status.connection_state, channel))
        });
        let (state, participants) = match in_room {
            Some((state, channel)) => {
                let first = self.call.as_deref() != Some(channel.channel_id.as_str());
                if first {
                    self.call = Some(channel.channel_id.clone());
                    self.members.clear();
                    self.speech.clear();
                    self.notes.clear();
                }
                let participants = &channel.participants[..];
                if !first && settings.join_leave_notes {
                    self.note_changes(participants, now_ms);
                }
                (Some(state), participants)
            }
            None => {
                *self = Self {
                    preview_until: self.preview_until,
                    ..Self::default()
                };
                (None, &[][..])
            }
        };
        self.members = participants.iter().map(member).collect();
        self.track_speech(participants, now_ms);

        let frame = if self.preview_until.is_some()
            && verdict != Verdict::Hidden(HiddenBecause::NoBackend)
        {
            Some(preview_frame(&settings, opaque))
        } else if verdict.is_shown() {
            self.frame(participants, state, &settings, opaque)
        } else {
            None
        };
        Presented {
            frame,
            next_deadline_ms: self.next_deadline(now_ms),
        }
    }

    /// The notes of a snapshot of the same call: joins in its order, then leaves in the
    /// last one's; none for the local user, none when more than [`NOTE_STORM`] change.
    fn note_changes(&mut self, participants: &[VoiceStatusParticipant], now_ms: u64) {
        let joined: Vec<Member> = participants
            .iter()
            .filter(|now| {
                !self
                    .members
                    .iter()
                    .any(|before| before.user_id == now.user_id)
            })
            .map(member)
            .collect();
        let left: Vec<Member> = self
            .members
            .iter()
            .filter(|before| !participants.iter().any(|now| now.user_id == before.user_id))
            .cloned()
            .collect();
        if joined.len() + left.len() > NOTE_STORM {
            return;
        }
        let until = now_ms.saturating_add(NOTE_MS);
        let changes = joined
            .into_iter()
            .map(|member| (member, NoteKind::Joined))
            .chain(left.into_iter().map(|member| (member, NoteKind::Left)));
        for (member, kind) in changes.filter(|(member, _)| !member.is_self) {
            self.notes.push((
                OverlayNote {
                    user_id: member.user_id,
                    name: member.name,
                    avatar: member.avatar,
                    kind,
                },
                until,
            ));
        }
        let excess = self.notes.len().saturating_sub(MAX_NOTES);
        self.notes.drain(..excess);
    }

    fn track_speech(&mut self, participants: &[VoiceStatusParticipant], now_ms: u64) {
        let mut next = BTreeMap::new();
        for participant in participants {
            let speech = if speaks(participant) {
                Some(Speech::Speaking)
            } else {
                match self.speech.get(&participant.user_id) {
                    Some(Speech::Speaking) => Some(Speech::Stopped(now_ms)),
                    Some(Speech::Stopped(at)) if at.saturating_add(LINGER_MS) > now_ms => {
                        Some(Speech::Stopped(*at))
                    }
                    _ => None,
                }
            };
            if let Some(speech) = speech {
                next.insert(participant.user_id.clone(), speech);
            }
        }
        self.speech = next;
    }

    /// Speaking now, or within the linger.
    fn active(&self, user_id: &str) -> bool {
        self.speech.contains_key(user_id)
    }

    fn frame(
        &self,
        participants: &[VoiceStatusParticipant],
        state: Option<VoiceStatusConnectionState>,
        settings: &OverlaySettings,
        opaque: bool,
    ) -> Option<OverlayFrame> {
        let listed: Vec<&VoiceStatusParticipant> = participants
            .iter()
            .filter(|participant| settings.show_self || !participant.is_self)
            .filter(|participant| {
                settings.list == OverlayList::Everyone || self.active(&participant.user_id)
            })
            .collect();
        let shown = listed.len().min(MAX_ROWS);
        let mut visible: Vec<&VoiceStatusParticipant> = listed[..shown].to_vec();
        // A speaker beyond the limit takes the place of the last quiet row; the slot then
        // holds a speaker, so the next one takes a quiet row before it.
        for speaker in listed[shown..]
            .iter()
            .filter(|participant| self.active(&participant.user_id))
        {
            let quiet = visible
                .iter()
                .rposition(|participant| !self.active(&participant.user_id));
            let Some(slot) = quiet else { break };
            visible[slot] = speaker;
        }
        let rows: Vec<OverlayRow> = visible
            .into_iter()
            .map(|participant| row(participant, settings.media_marks))
            .collect();
        let notes: Vec<OverlayNote> = self.notes.iter().map(|(note, _)| note.clone()).collect();
        let banner = (state == Some(VoiceStatusConnectionState::Reconnecting))
            .then_some(Banner::Reconnecting);
        if rows.is_empty() && notes.is_empty() && banner.is_none() {
            return None;
        }
        Some(OverlayFrame {
            rows,
            more: u16::try_from(listed.len() - shown).unwrap_or(u16::MAX),
            notes,
            banner,
            corner: settings.corner,
            size: settings.size,
            opacity: settings.opacity,
            opaque,
        })
    }

    /// The earliest time something ends: a note, a linger, the preview.
    fn next_deadline(&self, now_ms: u64) -> Option<u64> {
        let notes = self.notes.iter().map(|(_, until)| *until);
        let lingers = self.speech.values().filter_map(|speech| match speech {
            Speech::Speaking => None,
            Speech::Stopped(at) => Some(at.saturating_add(LINGER_MS)),
        });
        notes
            .chain(lingers)
            .chain(self.preview_until)
            .filter(|deadline| *deadline > now_ms)
            .min()
    }
}

/// Speaking, and not showing as muted (the snapshot already says so; this makes sure).
fn speaks(participant: &VoiceStatusParticipant) -> bool {
    participant.speaking
        && !participant.self_mute
        && !participant.server_mute
        && !participant.self_deaf
        && !participant.server_deaf
}

fn avatar(participant: &VoiceStatusParticipant) -> AvatarRef {
    match &participant.avatar_url {
        Some(url) => AvatarRef::Url(url.clone()),
        None => AvatarRef::Default(
            participant
                .user_id
                .parse()
                .map_or(0, |id| default_avatar_index(Snowflake(id))),
        ),
    }
}

fn member(participant: &VoiceStatusParticipant) -> Member {
    Member {
        user_id: participant.user_id.clone(),
        name: participant.display_name.clone(),
        avatar: avatar(participant),
        is_self: participant.is_self,
    }
}

/// The row of a participant, with the marks' priority of spec §8.1.
fn row(participant: &VoiceStatusParticipant, media_marks: bool) -> OverlayRow {
    let deaf = if participant.server_deaf {
        DeafMark::ServerDeafened
    } else if participant.self_deaf {
        DeafMark::Deafened
    } else {
        DeafMark::Hearing
    };
    let mute = if deaf != DeafMark::Hearing {
        MuteMark::Unmuted
    } else if participant.server_mute {
        MuteMark::ServerMuted
    } else if participant.self_mute {
        MuteMark::Muted
    } else {
        MuteMark::Unmuted
    };
    let live = media_marks && participant.streaming;
    OverlayRow {
        user_id: participant.user_id.clone(),
        name: participant.display_name.clone(),
        avatar: avatar(participant),
        speaking: speaks(participant),
        mute,
        deaf,
        live,
        camera: media_marks && !live && participant.camera_on,
        is_self: participant.is_self,
    }
}

/// The preview's made-up users: one speaking, one muted, one live (spec §9).
const SAMPLES: [&str; 5] = ["Juniper", "Marlow", "Sable", "Tamsin", "Wren"];

fn preview_frame(settings: &OverlaySettings, opaque: bool) -> OverlayFrame {
    let rows = SAMPLES
        .iter()
        .zip(0u8..)
        .map(|(name, index)| OverlayRow {
            user_id: format!("preview-{index}"),
            name: (*name).to_owned(),
            avatar: AvatarRef::Default(index),
            speaking: index == 0,
            mute: if index == 1 {
                MuteMark::Muted
            } else {
                MuteMark::Unmuted
            },
            deaf: DeafMark::Hearing,
            live: settings.media_marks && index == 2,
            camera: false,
            is_self: false,
        })
        .collect();
    OverlayFrame {
        rows,
        more: 0,
        notes: Vec::new(),
        banner: None,
        corner: settings.corner,
        size: settings.size,
        opacity: settings.opacity,
        opaque,
    }
}

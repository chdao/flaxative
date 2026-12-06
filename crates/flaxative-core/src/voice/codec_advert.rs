//! The codec advertisement (Voice spec §5.2 "Codec advertisement", facts §6; the original's
//! `ScreenShareCodecNegotiation.ts`).
//!
//! Every client tells the room which codecs it can encode and decode. A client that has
//! said nothing within 3000 ms of being seen counts as unknown and pushes everyone who
//! shares a screen down to the compatibility codecs. Until `flaxative-voice` has reported what
//! this build encodes and decodes ([`VoiceEvent::CodecCapabilities`]) this client says it
//! has no video codec ([`SelectProtocol::voice_only`]); from then on it advertises
//! [`SelectProtocol::with_capabilities`]: as encodable the codecs a share may use, in the
//! order of [`rank_codecs`], and as decodable exactly what the build reported, so that no
//! sharer picks a codec this client cannot show. The advertisement goes out, reliably, on
//! [`CODEC_NEGOTIATION_TOPIC`]:
//!
//! - in the step the room is joined (well inside the 3000 ms);
//! - for each participant that joins;
//! - when the room connection is back after a drop;
//! - once in answer to the first advertisement of each identity. Only the first: two
//!   clients answering every advertisement would never stop;
//! - when what it says changes: the capabilities arrive, or a setting changes the ranking.
//!
//! What arrives on the topic is read with [`CodecMessage::parse`]; a message that does not
//! pass is dropped, and never a reason to leave the room. A sharer's codec announcement
//! (op 14) needs no answer. What the participants advertise counts in this client's own
//! share ([`codec`](crate::voice::stream::codec)).
//!
//! [`rank_codecs`]: crate::voice::stream::rank_codecs

use std::collections::BTreeSet;

use fluxer_proto::Snowflake;
use fluxer_proto::rtc::{
    CODEC_NEGOTIATION_TOPIC, CodecAdvert, CodecMessage, CodecName, SelectProtocol,
};

use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::machine::MachineVoice;
use crate::voice::Voice;
use crate::voice::connection::VoiceConnection;
use crate::voice::port::{VoiceCommand, VoiceEvent};
use crate::voice::stream::rank_codecs;

/// What this client has advertised in the room it is in.
#[derive(Clone, Debug, Default)]
pub struct CodecAdvertiser {
    /// `rtc_<uuid>`: names this connection to the room in every advertisement. `None`
    /// outside a room.
    rtc_connection_id: Option<String>,
    /// The identities whose first advertisement was answered.
    answered: BTreeSet<String>,
    /// How many rooms this store has joined; part of what the id is made from.
    rooms_joined: u64,
    /// The codecs of the last advertisement sent in this room.
    advertised: Option<Vec<CodecAdvert>>,
}

impl CodecAdvertiser {
    /// The `rtc_connection_id` of the current room connection: one per room joined, kept
    /// across the session's own reconnects. `None` outside a room.
    #[must_use]
    pub fn rtc_connection_id(&self) -> Option<&str> {
        self.rtc_connection_id.as_deref()
    }

    /// Forgets the room; the count of rooms goes on.
    fn leave(&mut self) {
        self.rtc_connection_id = None;
        self.answered.clear();
        self.advertised = None;
    }
}

impl Voice {
    /// Advertises the codecs when the rules above say so. Called only while an account is
    /// logged in, after the connection machine took the event in.
    pub(crate) fn reduce_advert(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        me: Snowflake,
        effects: &mut Effects<'_>,
    ) {
        // In a room: joined, also while its connection is being restored or a move away
        // from it waits for the server. A room that is still being joined, or one that was
        // replaced and is being joined again, is a new room connection.
        if !self.connection.is_live() {
            self.advert.leave();
            return;
        }
        let Some(connection_id) = self.connection.connection_id() else {
            return;
        };

        if self.advert.rtc_connection_id.is_none() {
            // The step in which the room was joined.
            self.advert.rooms_joined = self.advert.rooms_joined.wrapping_add(1);
            self.advert.rtc_connection_id = Some(rtc_connection_id(
                me,
                connection_id,
                self.advert.rooms_joined,
            ));
            self.publish_advert(machine, effects);
            return;
        }

        let event = match event {
            CoreEvent::Voice(event) => event,
            CoreEvent::User(UserAction::SetVoiceSetting(_)) => {
                self.readvertise(machine, effects);
                return;
            }
            _ => return,
        };
        match event {
            VoiceEvent::ParticipantJoined { identity } => {
                if !is_own_identity(identity, me, connection_id) {
                    self.publish_advert(machine, effects);
                }
            }
            // Whoever comes back under the same identity is a client that has heard
            // nothing yet.
            VoiceEvent::ParticipantLeft { identity } => {
                self.advert.answered.remove(identity);
            }
            VoiceEvent::Reconnected => self.publish_advert(machine, effects),
            VoiceEvent::CodecCapabilities { .. } => self.readvertise(machine, effects),
            VoiceEvent::Data {
                identity,
                topic,
                payload,
            } if topic == CODEC_NEGOTIATION_TOPIC => {
                if is_own_identity(identity, me, connection_id) {
                    return;
                }
                match CodecMessage::parse(payload) {
                    Ok(CodecMessage::SelectProtocol(_)) => {
                        if self.advert.answered.insert(identity.clone()) {
                            self.publish_advert(machine, effects);
                        }
                    }
                    // A sharer's choice of codec, or an op from a newer client: nothing
                    // for a client without video to do.
                    Ok(CodecMessage::SessionUpdate(_) | CodecMessage::Unknown) => {}
                    Err(error) => {
                        tracing::debug!(%error, "dropping a codec-negotiation message");
                    }
                }
            }
            _ => {}
        }
    }

    /// Advertises again if what this client would say is not what it said last.
    fn readvertise(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        if self.advert.advertised.as_ref() != Some(&self.own_advert_codecs(machine)) {
            self.publish_advert(machine, effects);
        }
    }

    fn publish_advert(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        // Nothing can be sent on a connection that is down; `Reconnected` sends it.
        if matches!(self.connection, VoiceConnection::Reconnecting { .. }) {
            return;
        }
        let Some(rtc_connection_id) = self.advert.rtc_connection_id.clone() else {
            return;
        };
        let advert = self.own_advert(machine, rtc_connection_id);
        self.advert.advertised = Some(advert.codecs.clone());
        effects.push(Effect::Voice(VoiceCommand::PublishData {
            topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
            payload: advert.encode(),
            reliable: true,
        }));
    }

    /// This client's op 1: voice only until the capabilities are known, then the codecs a
    /// share may use as encodable and what the build decodes as decodable.
    fn own_advert(&self, machine: &MachineVoice, rtc_connection_id: String) -> SelectProtocol {
        let Some(codecs) = &self.streams.codecs else {
            return SelectProtocol::voice_only(rtc_connection_id);
        };
        // `rank_codecs` falls back to VP8 when nothing is encodable: claim only what is.
        let encode: Vec<CodecName> = rank_codecs(&codecs.encode, &machine.settings.video)
            .into_iter()
            .filter(|codec| codecs.encode.iter().any(|cap| cap.codec == *codec))
            .map(|codec| codec.codec_name())
            .collect();
        let decode: Vec<CodecName> = codecs
            .decode
            .iter()
            .map(|codec| codec.codec_name())
            .collect();
        SelectProtocol::with_capabilities(rtc_connection_id, &encode, &decode)
    }

    /// The codecs of this client's op 1, as its op 14 repeats them.
    pub(crate) fn own_advert_codecs(&self, machine: &MachineVoice) -> Vec<CodecAdvert> {
        self.own_advert(machine, String::new()).codecs
    }
}

/// Whether `identity` is this client's own connection to the room.
pub(crate) fn is_own_identity(identity: &str, me: Snowflake, connection_id: &str) -> bool {
    identity
        .strip_prefix("user_")
        .and_then(|rest| rest.strip_prefix(me.0.to_string().as_str()))
        .and_then(|rest| rest.strip_prefix('_'))
        == Some(connection_id)
}

/// `rtc_<uuid>` for one room connection.
///
/// The original draws a random UUID. The store has no randomness, so the UUID is derived
/// from what makes a room connection unique: the user, the connection id the server gave
/// (unique per voice connection) and how many rooms this store has joined (a connection
/// joins a new room when its token is renewed). Nothing reads the id for more than
/// telling connections apart, and nothing in it is secret: the user and the connection id
/// are the LiveKit identity every participant sees anyway.
fn rtc_connection_id(me: Snowflake, connection_id: &str, rooms_joined: u64) -> String {
    let half = |seed: u64| {
        let mut hash = Fnv1a::new(seed);
        hash.write(&me.0.to_le_bytes());
        hash.write(&rooms_joined.to_le_bytes());
        hash.write(connection_id.as_bytes());
        u128::from(hash.finish())
    };
    let bytes = ((half(0) << 64) | half(1)).to_le_bytes();
    // Marks the bytes as a version 4 UUID, which is the shape the original sends.
    let uuid = uuid::Builder::from_random_bytes(bytes).into_uuid();
    format!("rtc_{uuid}")
}

/// `media_<uuid>` for the `n`th media session of this store (op 14), derived like
/// [`rtc_connection_id`] and from other seeds, so that it never equals one.
pub(crate) fn media_session_id(me: Snowflake, connection_id: &str, n: u64) -> String {
    let half = |seed: u64| {
        let mut hash = Fnv1a::new(seed);
        hash.write(b"media");
        hash.write(&me.0.to_le_bytes());
        hash.write(&n.to_le_bytes());
        hash.write(connection_id.as_bytes());
        u128::from(hash.finish())
    };
    let bytes = ((half(2) << 64) | half(3)).to_le_bytes();
    let uuid = uuid::Builder::from_random_bytes(bytes).into_uuid();
    format!("media_{uuid}")
}

/// 64-bit FNV-1a with a final avalanche (the finaliser of SplitMix64), so that inputs
/// differing in one bit give unrelated ids.
struct Fnv1a(u64);

impl Fnv1a {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    fn new(seed: u64) -> Self {
        let mut hash = Self(Self::OFFSET);
        hash.write(&seed.to_le_bytes());
        hash
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn finish(&self) -> u64 {
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    #[test]
    fn rtc_connection_ids_are_uuids_and_differ() {
        let me = Snowflake(1_554_240_000_000_000_001);
        let mut seen = BTreeSet::new();
        for connection_id in ["amber-kestrel", "amber-kestrem", ""] {
            for room in 1..=50 {
                for user in [me, Snowflake(me.0 + 1)] {
                    let id = rtc_connection_id(user, connection_id, room);
                    let uuid = id.strip_prefix("rtc_").expect("prefix");
                    let parsed = Uuid::parse_str(uuid).expect("a UUID");
                    assert_eq!(parsed.get_version_num(), 4);
                    assert_eq!(uuid.len(), 36);
                    assert!(seen.insert(id), "a repeated id");
                }
            }
        }
        // The same connection of the same room gets the same id.
        assert_eq!(
            rtc_connection_id(me, "amber-kestrel", 3),
            rtc_connection_id(me, "amber-kestrel", 3)
        );
    }

    #[test]
    fn own_identity_is_user_and_connection() {
        let me = Snowflake(42);
        assert!(is_own_identity(
            "user_42_amber-kestrel",
            me,
            "amber-kestrel"
        ));
        assert!(!is_own_identity(
            "user_42_amber-kestrel-2",
            me,
            "amber-kestrel"
        ));
        assert!(!is_own_identity(
            "user_421_amber-kestrel",
            me,
            "amber-kestrel"
        ));
        assert!(!is_own_identity(
            "user_4_2_amber-kestrel",
            me,
            "amber-kestrel"
        ));
        assert!(!is_own_identity("amber-kestrel", me, "amber-kestrel"));
    }
}

//! Stream details (#1166, a Flaxative addition): the panel the info mark of a video tile
//! opens, with what is known of that video's encoding or decoding (codec, resolution, frame
//! rate, bitrate, encoder, losses).
//!
//! The original has a developer-only statistics overlay (`VoiceDebugStatsHtml.tsx`) and no
//! such panel; the rows here follow WebRTC's statistics names in plain words.
//!
//! Rules:
//!
//! - One panel at a time, about one [`DetailsTarget`]: this client's screen share or camera,
//!   or a received video by its track sid. [`UserAction::OpenStreamDetails`] opens it (again
//!   on the open one: closes it), [`UserAction::CloseStreamDetails`] closes it, and so does
//!   opening another channel (the tile it was anchored to moves).
//! - The statistics are read only while the panel is open: at once when it opens, then every
//!   [`POLL_INTERVAL`] ([`VoiceCommand::ReadStreamStats`], answered with
//!   [`VoiceEvent::StreamStats`]). A tick that finds the video gone closes the panel and
//!   reads nothing more. Nothing is read while no panel is open.
//! - The rates (bitrate, packet loss, received frame rate) come from the last two readings;
//!   the rows of what is not known yet, or not reported, are left out.
//! - What the client knows itself completes the statistics: the bitrate cap, the captured
//!   size, the scalability mode, the encoder the share's own statistics last named
//!   ([`VoiceEvent::EncoderStats`], which names the real encoder of the Windows pre-encoded
//!   path), why a hardware encoder was given up, and what the share's sound carries, as
//!   counts and kinds: never an application, window or device name.
//! - Bit rates read in kbit/s under 1 Mbit/s, otherwise in Mbit/s with one decimal.

use std::fmt::Write as _;
use std::time::Duration;

use flaxative_i18n::{msg, t, tf};

use crate::App;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::ids::TimerId;
use crate::machine::MachineVoice;
use crate::voice::port::{AudioMode, EncoderBackend, VideoCodec, VoiceCommand, VoiceEvent};
use crate::voice::stream::audio_sources::AudioTarget;
use crate::voice::stream::golive::GoLive;
use crate::voice::{ShareId, Voice};

/// How often an open panel reads the statistics again.
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// The panel's title, and the mark's tooltip.
pub const TITLE: &str = msg!("Stream details");
/// The panel's button that copies the rows.
pub const COPY: &str = msg!("Copy");

/// The rows' labels.
pub const RESOLUTION: &str = msg!("Resolution");
pub const CAPTURED: &str = msg!("Captured");
pub const CODEC: &str = msg!("Codec");
pub const ENCODER: &str = msg!("Encoder");
pub const DECODER: &str = msg!("Decoder");
pub const BITRATE: &str = msg!("Bitrate");
pub const QUALITY_LIMIT: &str = msg!("Quality limit");
pub const LAYERS: &str = msg!("Layers");
pub const LAYER_RECEIVED: &str = msg!("Layer received");
pub const AUDIO: &str = msg!("Audio");
pub const ROUND_TRIP: &str = msg!("Round trip");
pub const PACKETS_LOST: &str = msg!("Packets lost");
pub const JITTER: &str = msg!("Jitter");
pub const FRAMES_DROPPED: &str = msg!("Frames dropped");
pub const FREEZES: &str = msg!("Freezes");

/// The sentence under a software encoder that runs where a hardware one was expected and
/// nothing said why.
const SOFTWARE_EXPECTED_HARDWARE: &str = msg!("A hardware encoder was expected for this codec.");

/// Which video a panel is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DetailsTarget {
    /// This client's screen share, as sent.
    OwnScreenShare,
    /// This client's camera, as sent.
    OwnCamera,
    /// A received video (someone's screen share or camera), by its track sid.
    Remote { sid: String },
}

impl DetailsTarget {
    /// Whether this is a video this client sends.
    #[must_use]
    pub fn is_sent(&self) -> bool {
        !matches!(self, Self::Remote { .. })
    }
}

/// What the room read of one video's RTC statistics: the payload of
/// [`VoiceEvent::StreamStats`]. Plain numbers; nothing here names a LiveKit type.
#[derive(Clone, Debug, PartialEq)]
pub enum TrackStats {
    Sent(SentStats),
    Received(ReceivedStats),
}

/// A sent video's statistics (`outbound-rtp` with its `codec`, `media-source` and
/// `remote-inbound-rtp`, and the transport's `candidate-pair`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SentStats {
    /// When the statistics were taken, in microseconds of their own clock.
    pub timestamp_us: i64,
    pub codec: Option<VideoCodec>,
    /// One per encoding (several with simulcast), in the order reported.
    pub layers: Vec<SentLayer>,
    /// The size of the frames handed to the encoder (`media-source`), when reported.
    pub source: Option<(u32, u32)>,
    /// Seconds (`remote-inbound-rtp`, else the candidate pair's current round trip).
    pub round_trip: Option<f64>,
    /// The fraction of packets the receiver reported lost in its last report (0 to 1).
    pub fraction_lost: Option<f64>,
    /// The sound of a screen share, when it has one.
    pub audio: Option<SentAudio>,
}

/// One encoding of a sent video.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SentLayer {
    /// The simulcast layer's id; empty without simulcast.
    pub rid: String,
    pub width: u32,
    pub height: u32,
    /// WebRTC's own measurement; 0 when it has none.
    pub fps: f64,
    pub bytes_sent: u64,
    pub frames_encoded: u32,
    /// Whether the encoding is sent at all.
    pub active: bool,
    /// `encoderImplementation`; empty when not reported.
    pub encoder: String,
    /// `powerEfficientEncoder`: a hardware encoder.
    pub hardware: bool,
    pub limitation: QualityLimit,
    /// `scalabilityMode`; empty when not reported.
    pub scalability_mode: String,
}

/// What holds a sender back (`qualityLimitationReason`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum QualityLimit {
    #[default]
    None,
    Cpu,
    Bandwidth,
    Other,
}

/// The `screen_share_audio` track's sender.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SentAudio {
    pub timestamp_us: i64,
    pub bytes_sent: u64,
}

/// A received video's statistics (`inbound-rtp` with its `codec`), and what the room says
/// of its publication.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReceivedStats {
    pub timestamp_us: i64,
    pub codec: Option<VideoCodec>,
    pub width: u32,
    pub height: u32,
    /// Frames decoded per second, WebRTC's own measurement; 0 when it has none.
    pub fps: f64,
    pub frames_received: u64,
    pub frames_decoded: u32,
    pub frames_dropped: u32,
    pub freeze_count: u32,
    pub bytes_received: u64,
    pub packets_received: u64,
    pub packets_lost: i64,
    /// Seconds.
    pub jitter: f64,
    /// `decoderImplementation`; empty when not reported.
    pub decoder: String,
    /// `powerEfficientDecoder`: a hardware decoder.
    pub hardware: bool,
    /// The sender sends several layers (simulcast) of which the server forwards one.
    pub simulcast: bool,
    /// The size of the publication's top layer, when the room knows it.
    pub published: Option<(u32, u32)>,
}

impl TrackStats {
    fn timestamp_us(&self) -> i64 {
        match self {
            Self::Sent(sent) => sent.timestamp_us,
            Self::Received(received) => received.timestamp_us,
        }
    }
}

/// The open panel and what it read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamDetails {
    open: Option<Open>,
    /// The encoder the own share's statistics last named, and whether it is hardware
    /// ([`VoiceEvent::EncoderStats`]), for the share that was running then.
    share_encoder: Option<(Option<ShareId>, String, bool)>,
    /// Why the own share's hardware encoder was given up, when it was
    /// ([`VoiceEvent::HardwareEncoderFallback`]).
    share_given_up: Option<(Option<ShareId>, String)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Open {
    target: DetailsTarget,
    /// The tick that reads the statistics again.
    timer: TimerId,
    /// The reading before [`Self::now`].
    before: Option<TrackStats>,
    now: Option<TrackStats>,
}

impl StreamDetails {
    /// The video whose panel is open.
    #[must_use]
    pub fn open_target(&self) -> Option<&DetailsTarget> {
        self.open.as_ref().map(|open| &open.target)
    }

    /// Whether a panel is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

impl Voice {
    /// The stream details' reducer: opens and closes the panel, reads the statistics while it
    /// is open and keeps what the share's own statistics say of its encoder.
    pub(crate) fn reduce_stream_details(&mut self, event: &CoreEvent, effects: &mut Effects<'_>) {
        match event {
            CoreEvent::User(UserAction::OpenStreamDetails(target)) => {
                let again = self.details.open_target() == Some(target);
                self.details.open = None;
                if !again && self.details_target_exists(target) {
                    effects.push(Effect::Voice(VoiceCommand::ReadStreamStats(target.clone())));
                    self.details.open = Some(Open {
                        target: target.clone(),
                        timer: effects.schedule(POLL_INTERVAL),
                        before: None,
                        now: None,
                    });
                }
            }
            CoreEvent::User(UserAction::CloseStreamDetails | UserAction::SelectChannel(_)) => {
                self.details.open = None;
            }
            CoreEvent::Timer(id) => {
                let Some(open) = self.details.open.as_ref().filter(|open| open.timer == *id) else {
                    return;
                };
                let target = open.target.clone();
                if self.details_target_exists(&target) {
                    effects.push(Effect::Voice(VoiceCommand::ReadStreamStats(target)));
                    if let Some(open) = self.details.open.as_mut() {
                        open.timer = effects.schedule(POLL_INTERVAL);
                    }
                } else {
                    // The tile went away: nothing more is read.
                    self.details.open = None;
                }
            }
            CoreEvent::Voice(VoiceEvent::StreamStats { target, stats }) => {
                let Some(open) = self
                    .details
                    .open
                    .as_mut()
                    .filter(|open| open.target == *target)
                else {
                    return;
                };
                let Some(stats) = stats else {
                    return;
                };
                // A reading of the same moment again (two answers crossing) adds nothing.
                if open
                    .now
                    .as_ref()
                    .is_some_and(|now| now.timestamp_us() >= stats.timestamp_us())
                {
                    return;
                }
                open.before = open.now.take();
                open.now = Some(stats.clone());
            }
            CoreEvent::Voice(VoiceEvent::EncoderStats {
                implementation,
                hardware,
                ..
            }) if !implementation.is_empty() => {
                self.details.share_encoder =
                    Some((self.streams.own_share(), implementation.clone(), *hardware));
            }
            CoreEvent::Voice(VoiceEvent::HardwareEncoderFallback { reason, .. }) => {
                self.details.share_given_up = Some((self.streams.own_share(), reason.clone()));
            }
            _ => {}
        }
    }

    /// Whether the video of `target` is still there to be read.
    fn details_target_exists(&self, target: &DetailsTarget) -> bool {
        match target {
            DetailsTarget::OwnScreenShare => self.running_share().is_some_and(GoLive::is_published),
            DetailsTarget::OwnCamera => self.camera.is_published(),
            DetailsTarget::Remote { sid } => self
                .live
                .participants()
                .any(|participant| participant.tracks.iter().any(|track| track.sid == *sid)),
        }
    }

    /// What the client itself knows of what it sends as `target`.
    fn sender_context(&self, machine: &MachineVoice, target: &DetailsTarget) -> SenderContext {
        let hardware_listed = |codec: VideoCodec| {
            self.streams.codecs.as_ref().is_some_and(|codecs| {
                codecs
                    .encode
                    .iter()
                    .any(|cap| cap.codec == codec && cap.hardware)
            })
        };
        match target {
            DetailsTarget::OwnScreenShare => {
                let Some(GoLive::Live { codec, params, .. }) = self.running_share() else {
                    return SenderContext::default();
                };
                let share = self.streams.own_share();
                let encoder = self
                    .details
                    .share_encoder
                    .as_ref()
                    .filter(|(of, ..)| *of == share)
                    .map(|(_, name, hardware)| (name.clone(), *hardware));
                let given_up = self
                    .details
                    .share_given_up
                    .as_ref()
                    .filter(|(of, _)| *of == share)
                    .map(|(_, reason)| reason.clone());
                SenderContext {
                    codec: Some(*codec),
                    max_bitrate: Some(params.max_bitrate),
                    captured: self.streams.captured_size(),
                    scalability_mode: params.scalability_mode.clone(),
                    hardware_expected: hardware_listed(*codec)
                        && params.backend != EncoderBackend::PreferSoftware,
                    encoder,
                    given_up,
                    audio: Some(self.share_audio_info(machine)),
                }
            }
            DetailsTarget::OwnCamera => match self.camera.published_encode() {
                Some((codec, encode)) => SenderContext {
                    codec: Some(codec),
                    max_bitrate: Some(encode.max_bitrate),
                    scalability_mode: match &encode.layers {
                        crate::voice::camera::CameraLayers::Svc(mode) => Some(mode.clone()),
                        _ => None,
                    },
                    hardware_expected: hardware_listed(codec),
                    ..SenderContext::default()
                },
                None => SenderContext::default(),
            },
            DetailsTarget::Remote { .. } => SenderContext::default(),
        }
    }

    /// What the own share's sound does, in counts and kinds.
    fn share_audio_info(&self, machine: &MachineVoice) -> ShareAudioInfo {
        let target = self.streams.own_share_audio();
        if !self.streams.golive_with_audio() || matches!(target, None | Some(AudioTarget::None)) {
            return ShareAudioInfo::Off;
        }
        let carries = match target {
            Some(AudioTarget::SharedApplication) => AudioCarries::Applications(1),
            Some(AudioTarget::ChosenApplications) => {
                match self.streams.share_audio_rule().map(|rule| &rule.mode) {
                    Some(AudioMode::Applications(apps)) => AudioCarries::Applications(apps.len()),
                    _ => AudioCarries::Applications(0),
                }
            }
            _ => AudioCarries::System,
        };
        if machine.settings.video.mute_stream_audio {
            ShareAudioInfo::Muted(carries)
        } else {
            ShareAudioInfo::On(carries)
        }
    }
}

/// What the client knows of a video it sends, beside the statistics.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SenderContext {
    /// The codec it was published with, when the statistics do not name one.
    pub codec: Option<VideoCodec>,
    /// Bits per second.
    pub max_bitrate: Option<u32>,
    /// The size the capture delivers.
    pub captured: Option<(u32, u32)>,
    /// The scalability mode it was published with (`L1T3`, `L3T3_KEY`).
    pub scalability_mode: Option<String>,
    /// A hardware encoder is listed for the codec and was not ruled out ("Prefer
    /// software"): a software encoder running means the hardware one did not start.
    pub hardware_expected: bool,
    /// The encoder the share's own statistics last named, and whether it is hardware.
    pub encoder: Option<(String, bool)>,
    /// Why the hardware encoder was given up, when it was.
    pub given_up: Option<String>,
    /// The sound of a screen share; `None` for a camera.
    pub audio: Option<ShareAudioInfo>,
}

/// What the sound of the own share does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareAudioInfo {
    /// The share has no sound.
    Off,
    /// The sound is published and muted ("Mute stream audio").
    Muted(AudioCarries),
    On(AudioCarries),
}

/// What the share's sound carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCarries {
    /// Everything the system plays, except this client.
    System,
    /// This many applications.
    Applications(usize),
}

/// One row of the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailRow {
    pub label: &'static str,
    pub value: String,
    /// Drawn in the warning colour.
    pub warning: bool,
    /// A sentence under the row (why it is a warning).
    pub note: Option<String>,
}

impl DetailRow {
    fn new(label: &'static str, value: impl Into<String>) -> Self {
        Self {
            label: t(label),
            value: value.into(),
            warning: false,
            note: None,
        }
    }
}

/// What the open panel shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailsModel {
    pub target: DetailsTarget,
    /// Each known value; none before the first reading.
    pub rows: Vec<DetailRow>,
}

impl DetailsModel {
    /// The rows as plain text, for the clipboard (bug reports): the title, then one line
    /// per row, a note indented under its row.
    #[must_use]
    pub fn copy_text(&self) -> String {
        let mut out = String::from(t(TITLE));
        out.push('\n');
        for row in &self.rows {
            let _ = writeln!(out, "{}: {}", row.label, row.value);
            if let Some(note) = &row.note {
                let _ = writeln!(out, "  {note}");
            }
        }
        out
    }
}

/// The open panel, from the store; `None` while none is open.
#[must_use]
pub fn stream_details(app: &App) -> Option<DetailsModel> {
    let machine = &app.machine.voice;
    let open = app.voice.details.open.as_ref()?;
    let rows = match &open.now {
        Some(TrackStats::Sent(now)) => {
            let before = match &open.before {
                Some(TrackStats::Sent(before)) => Some(before),
                _ => None,
            };
            sent_rows(
                before,
                now,
                &app.voice.sender_context(machine, &open.target),
            )
        }
        Some(TrackStats::Received(now)) => {
            let before = match &open.before {
                Some(TrackStats::Received(before)) => Some(before),
                _ => None,
            };
            received_rows(before, now)
        }
        None => Vec::new(),
    };
    Some(DetailsModel {
        target: open.target.clone(),
        rows,
    })
}

/// A codec as the panel names it.
#[must_use]
pub const fn codec_label(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::Av1 => "AV1",
        VideoCodec::H265 => "H.265",
        VideoCodec::H264 => "H.264",
        VideoCodec::Vp9 => "VP9",
        VideoCodec::Vp8 => "VP8",
    }
}

/// An encoder's or decoder's name and whether it is hardware: `NVENC, hardware`.
fn hardware_label(name: &str, hardware: bool) -> String {
    if hardware {
        tf!("{name}, hardware", name = name)
    } else {
        tf!("{name}, software", name = name)
    }
}

/// `2560 × 1440`.
#[must_use]
pub fn size_label(width: u32, height: u32) -> String {
    format!("{width} \u{d7} {height}")
}

/// Bits per second in the panel's unit: kbit/s under 1 Mbit/s (`850 kbit/s`), otherwise
/// Mbit/s with one decimal (`8.4 Mbit/s`).
#[must_use]
pub fn bitrate_label(bits_per_second: f64) -> String {
    let (number, unit) = bitrate_parts(bits_per_second);
    format!("{number} {unit}")
}

/// A bitrate and its cap: `8.4 of 20 Mbit/s`, the unit said once when both share it
/// (`850 kbit/s of 20 Mbit/s` otherwise). A whole cap in Mbit/s has no decimal.
#[must_use]
pub fn bitrate_of_label(bits_per_second: f64, cap: f64) -> String {
    let (number, unit) = bitrate_parts(bits_per_second);
    let (cap_number, cap_unit) = bitrate_parts(cap);
    let cap_number = cap_number
        .strip_suffix(".0")
        .map_or(cap_number.clone(), str::to_owned);
    if unit == cap_unit {
        tf!(
            "{number} of {cap}",
            number = number,
            cap = format!("{cap_number} {cap_unit}")
        )
    } else {
        tf!(
            "{number} of {cap}",
            number = format!("{number} {unit}"),
            cap = format!("{cap_number} {cap_unit}")
        )
    }
}

fn bitrate_parts(bits_per_second: f64) -> (String, &'static str) {
    let bits = bits_per_second.max(0.0);
    if bits < 1_000_000.0 {
        let kbits = (bits / 1000.0).round();
        // Rounding 999.6 kbit/s up reads 1.0 Mbit/s, not "1000 kbit/s".
        if kbits < 1000.0 {
            return (format!("{kbits:.0}"), "kbit/s");
        }
    }
    (format!("{:.1}", bits / 1_000_000.0), "Mbit/s")
}

/// A percentage with one decimal: `0.3 %`.
fn percent_label(fraction: f64) -> String {
    format!("{:.1} %", (fraction * 100.0).clamp(0.0, 100.0))
}

/// Seconds as whole milliseconds: `24 ms`.
fn millis_label(seconds: f64) -> String {
    format!("{:.0} ms", (seconds * 1000.0).max(0.0))
}

/// A frame rate: `60 fps`.
fn fps_label(fps: f64) -> String {
    format!("{:.0} fps", fps.max(0.0))
}

/// Seconds between two readings; `None` when they are not in order.
fn elapsed(before_us: i64, now_us: i64) -> Option<f64> {
    let micros = now_us.checked_sub(before_us)?;
    #[expect(
        clippy::cast_precision_loss,
        reason = "intervals between readings are small"
    )]
    (micros > 0).then(|| micros as f64 / 1_000_000.0)
}

/// `count` per second over `seconds`.
fn per_second(count: u64, seconds: f64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "counts between readings are small"
    )]
    let count = count as f64;
    count / seconds
}

/// The encodings that are sent; all of them when the statistics mark none as active.
fn sent_layers(stats: &SentStats) -> Vec<&SentLayer> {
    let active: Vec<&SentLayer> = stats.layers.iter().filter(|layer| layer.active).collect();
    if active.is_empty() {
        stats.layers.iter().collect()
    } else {
        active
    }
}

/// The rows of a video this client sends, from the reading `now` and the one `before` it.
#[must_use]
pub fn sent_rows(
    before: Option<&SentStats>,
    now: &SentStats,
    context: &SenderContext,
) -> Vec<DetailRow> {
    let mut rows = Vec::new();
    let layers = sent_layers(now);
    let top = layers
        .iter()
        .copied()
        .max_by_key(|layer| u64::from(layer.width) * u64::from(layer.height));
    let seconds = before.and_then(|before| elapsed(before.timestamp_us, now.timestamp_us));
    let layer_before = |layer: &SentLayer| {
        before.and_then(|before| {
            before
                .layers
                .iter()
                .find(|earlier| earlier.rid == layer.rid)
        })
    };

    if let Some(top) = top.filter(|top| top.width > 0 && top.height > 0) {
        let fps = if top.fps > 0.0 {
            Some(top.fps)
        } else {
            seconds.zip(layer_before(top)).map(|(seconds, earlier)| {
                per_second(
                    u64::from(top.frames_encoded.saturating_sub(earlier.frames_encoded)),
                    seconds,
                )
            })
        };
        let size = size_label(top.width, top.height);
        rows.push(DetailRow::new(
            RESOLUTION,
            match fps {
                Some(fps) => format!("{size}, {}", fps_label(fps)),
                None => size,
            },
        ));
        let captured = now.source.or(context.captured);
        if let Some((width, height)) =
            captured.filter(|captured| *captured != (top.width, top.height) && captured.0 > 0)
        {
            rows.push(DetailRow::new(CAPTURED, size_label(width, height)));
        }
    }

    if let Some(codec) = now.codec.or(context.codec) {
        rows.push(DetailRow::new(CODEC, codec_label(codec)));
    }

    let encoder = context.encoder.clone().or_else(|| {
        top.filter(|top| !top.encoder.is_empty())
            .map(|top| (top.encoder.clone(), top.hardware))
    });
    if let Some((name, hardware)) = encoder {
        let mut row = DetailRow::new(ENCODER, hardware_label(&name, hardware));
        if context.hardware_expected && !hardware {
            row.warning = true;
            row.note = Some(match &context.given_up {
                Some(reason) => tf!(
                    "The hardware encoder was given up: {reason}.",
                    reason = reason.trim().trim_end_matches('.')
                ),
                None => t(SOFTWARE_EXPECTED_HARDWARE).to_owned(),
            });
        }
        rows.push(row);
    }

    if let (Some(before), Some(seconds)) = (before, seconds) {
        let bytes: u64 = now
            .layers
            .iter()
            .map(|layer| {
                let earlier = before
                    .layers
                    .iter()
                    .find(|earlier| earlier.rid == layer.rid)
                    .map_or(layer.bytes_sent, |earlier| earlier.bytes_sent);
                layer.bytes_sent.saturating_sub(earlier)
            })
            .sum();
        let bits = per_second(bytes.saturating_mul(8), seconds);
        rows.push(DetailRow::new(
            BITRATE,
            match context.max_bitrate.filter(|cap| *cap > 0) {
                Some(cap) => bitrate_of_label(bits, f64::from(cap)),
                None => bitrate_label(bits),
            },
        ));
    }

    if let Some(top) = top {
        rows.push(DetailRow::new(
            QUALITY_LIMIT,
            match top.limitation {
                QualityLimit::None => t(msg!("None")),
                QualityLimit::Cpu => "CPU",
                QualityLimit::Bandwidth => t(msg!("Bandwidth")),
                QualityLimit::Other => t(msg!("Other")),
            },
        ));
    }

    if layers.len() > 1 {
        let mut sizes: Vec<&SentLayer> = layers.clone();
        sizes.sort_by_key(|layer| {
            std::cmp::Reverse(u64::from(layer.width) * u64::from(layer.height))
        });
        let sizes: Vec<String> = sizes
            .iter()
            .map(|layer| size_label(layer.width, layer.height))
            .collect();
        rows.push(DetailRow::new(
            LAYERS,
            tf!(
                "{count} simulcast: {sizes}",
                count = layers.len(),
                sizes = sizes.join(", ")
            ),
        ));
    } else {
        let mode = context
            .scalability_mode
            .clone()
            .or_else(|| top.map(|top| top.scalability_mode.clone()))
            .filter(|mode| !mode.is_empty() && mode != "L1T1");
        if let Some(mode) = mode {
            rows.push(DetailRow::new(LAYERS, mode));
        }
    }

    if let Some(audio) = context.audio {
        let bitrate = before
            .and_then(|before| before.audio.zip(now.audio))
            .and_then(|(earlier, later)| {
                elapsed(earlier.timestamp_us, later.timestamp_us).map(|seconds| {
                    per_second(
                        later
                            .bytes_sent
                            .saturating_sub(earlier.bytes_sent)
                            .saturating_mul(8),
                        seconds,
                    )
                })
            });
        let carries = |carries: AudioCarries| match carries {
            AudioCarries::System => t(msg!("whole system")).to_owned(),
            AudioCarries::Applications(count) => tf!(
                "{count, plural, one {# application} other {# applications}}",
                count = count
            ),
        };
        let value = match audio {
            ShareAudioInfo::Off => t(msg!("Off")).to_owned(),
            ShareAudioInfo::Muted(what) => tf!("Muted, {audio}", audio = carries(what)),
            ShareAudioInfo::On(what) => match bitrate {
                Some(bits) => tf!(
                    "On, {bitrate}, {audio}",
                    bitrate = bitrate_label(bits),
                    audio = carries(what)
                ),
                None => tf!("On, {audio}", audio = carries(what)),
            },
        };
        rows.push(DetailRow::new(AUDIO, value));
    }

    if let Some(round_trip) = now.round_trip {
        rows.push(DetailRow::new(ROUND_TRIP, millis_label(round_trip)));
    }
    if let Some(lost) = now.fraction_lost {
        rows.push(DetailRow::new(PACKETS_LOST, percent_label(lost)));
    }
    rows
}

/// The rows of a video this client receives, from the reading `now` and the one `before` it.
#[must_use]
pub fn received_rows(before: Option<&ReceivedStats>, now: &ReceivedStats) -> Vec<DetailRow> {
    let mut rows = Vec::new();
    let seconds = before.and_then(|before| elapsed(before.timestamp_us, now.timestamp_us));
    let delta = |field: fn(&ReceivedStats) -> u64| {
        before
            .zip(seconds)
            .map(|(before, seconds)| (field(now).saturating_sub(field(before)), seconds))
    };

    if now.width > 0 && now.height > 0 {
        let decoded = if now.fps > 0.0 {
            Some(now.fps)
        } else {
            delta(|stats| u64::from(stats.frames_decoded))
                .map(|(frames, seconds)| per_second(frames, seconds))
        };
        let received = delta(|stats| stats.frames_received)
            .map(|(frames, seconds)| per_second(frames, seconds));
        let size = size_label(now.width, now.height);
        let value = match (decoded, received) {
            (Some(decoded), Some(received)) if (received - decoded).abs() >= 1.0 => tf!(
                "{size}, {decoded} decoded of {received} received",
                size = size,
                decoded = fps_label(decoded),
                received = fps_label(received)
            ),
            (Some(fps), _) | (None, Some(fps)) => format!("{size}, {}", fps_label(fps)),
            (None, None) => size,
        };
        rows.push(DetailRow::new(RESOLUTION, value));
    }

    if let Some(codec) = now.codec {
        rows.push(DetailRow::new(CODEC, codec_label(codec)));
    }
    if !now.decoder.is_empty() {
        rows.push(DetailRow::new(
            DECODER,
            hardware_label(&now.decoder, now.hardware),
        ));
    }
    if let Some((bytes, seconds)) = delta(|stats| stats.bytes_received) {
        rows.push(DetailRow::new(
            BITRATE,
            bitrate_label(per_second(bytes.saturating_mul(8), seconds)),
        ));
    }
    if let Some(before) = before.filter(|_| seconds.is_some()) {
        let lost = u64::try_from(now.packets_lost.saturating_sub(before.packets_lost)).unwrap_or(0);
        let received = now.packets_received.saturating_sub(before.packets_received);
        let total = lost.saturating_add(received);
        if total > 0 {
            #[expect(clippy::cast_precision_loss, reason = "packet counts between readings")]
            let fraction = lost as f64 / total as f64;
            rows.push(DetailRow::new(PACKETS_LOST, percent_label(fraction)));
        }
    }
    if now.packets_received > 0 {
        rows.push(DetailRow::new(JITTER, millis_label(now.jitter)));
    }
    if now.frames_decoded > 0 || now.frames_dropped > 0 {
        rows.push(DetailRow::new(
            FRAMES_DROPPED,
            now.frames_dropped.to_string(),
        ));
        rows.push(DetailRow::new(FREEZES, now.freeze_count.to_string()));
    }
    if now.simulcast
        && let Some((width, height)) = now.published.filter(|size| size.0 > 0 && size.1 > 0)
        && now.width > 0
    {
        rows.push(DetailRow::new(
            LAYER_RECEIVED,
            tf!(
                "{received} of {published}",
                received = size_label(now.width, now.height),
                published = size_label(width, height)
            ),
        ));
    }
    rows
}

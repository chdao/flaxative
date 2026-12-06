//! The machine-wide speaker (read aloud spec §4.1, §7.2, §7.6, §9.2; Charles Q2 and his
//! 2026-12-04 decisions): one item plays at a time, `/tts` messages wait in a queue of at most
//! [`MAX_WAITING`], a narration waits in one slot, and the engine is chosen per item. Pure: it
//! takes requests from the accounts, the user's actions and the speech runtime's events, and
//! answers with [`SpeechCommand`]s the runtime carries out.
//!
//! While an item plays, the first chunk of the item that plays next (the first waiting `/tts`,
//! else the narration slot) is rendered ahead ([`SpeechCommand::Prerender`]), so queued
//! messages play back to back; that audio is dropped ([`SpeechCommand::DropPrerender`]) when
//! the item leaves the queue any other way.

use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

use fluxer_proto::{Snowflake, Timestamp};

use super::chunk::{NATURAL_CHUNK, SAMPLE_CAP, SYSTEM_CHUNK, chunks_for_message, generic};
use super::locale::resolve_voice;
use super::voices::NarratorVoice;
use crate::client::AccountKey;
use crate::settings::local::ReadAloudLocal;

/// The most `/tts` messages that wait; an 11th drops the oldest waiting.
pub const MAX_WAITING: usize = 10;
/// How long speech waits for the natural voice to be ready (`NATURAL_VOICE_LOAD_WAIT_MS`).
pub const MODEL_WAIT: Duration = Duration::from_secs(3);
/// How long after a failed load the natural voice is not tried again.
pub const RETRY_AFTER: Duration = Duration::from_secs(300);
/// How many spoken message ids are remembered against repeats.
pub const RECENT: usize = 10;

/// Why an item is spoken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// "Speak message" or "Play sample".
    Manual,
    /// A `/tts` message.
    Tts,
    /// Automatic narration; `current_channel_only` under "Current channel".
    Narration { current_channel_only: bool },
}

/// Where an item comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Message {
        account: AccountKey,
        channel: Snowflake,
        message: Snowflake,
    },
    Manual {
        account: AccountKey,
        message: Snowflake,
    },
    Sample {
        account: AccountKey,
    },
}

impl Source {
    fn account(self) -> AccountKey {
        match self {
            Self::Message { account, .. }
            | Self::Manual { account, .. }
            | Self::Sample { account } => account,
        }
    }

    fn message(self) -> Option<Snowflake> {
        match self {
            Self::Message { message, .. } | Self::Manual { message, .. } => Some(message),
            Self::Sample { .. } => None,
        }
    }
}

/// Something to say. Its `Debug` prints the kind and the text's length, never the text.
#[derive(Clone, PartialEq)]
pub struct Item {
    pub source: Source,
    pub kind: Kind,
    pub text: String,
    /// The speech locale of its account (spec §6.1, Q4).
    pub locale: String,
    /// Its account's snapped `tts_rate`.
    pub rate: f64,
}

impl fmt::Debug for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.kind {
            Kind::Manual => "manual",
            Kind::Tts => "tts",
            Kind::Narration { .. } => "narration",
        };
        write!(f, "Item({kind}, {} chars)", self.text.chars().count())
    }
}

/// What an account tells the machine-wide speaker (read aloud Decision 2).
#[derive(Clone, PartialEq)]
pub enum ReadAloudRequest {
    /// A message the account's rules say to hear.
    Heard(Item),
    /// Messages of the account were deleted.
    Deleted {
        account: AccountKey,
        messages: Vec<Snowflake>,
    },
    /// The account's selected channel changed.
    ChannelSelected {
        account: AccountKey,
        channel: Option<Snowflake>,
    },
    /// The account's synced speed changed (snapped): its waiting items take it.
    RateChanged { account: AccountKey, rate: f64 },
    /// The account logged out or was removed.
    LoggedOut(AccountKey),
}

impl fmt::Debug for ReadAloudRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Heard(item) => write!(f, "Heard({item:?})"),
            Self::Deleted { account, messages } => {
                write!(f, "Deleted({account}, {} messages)", messages.len())
            }
            Self::ChannelSelected { account, .. } => write!(f, "ChannelSelected({account})"),
            Self::RateChanged { account, .. } => write!(f, "RateChanged({account})"),
            Self::LoggedOut(account) => write!(f, "LoggedOut({account})"),
        }
    }
}

/// What the user does (machine scope).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadAloudAction {
    /// The message menu's "Speak message".
    SpeakMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// "Stop speaking": everything stops and the queue is cleared.
    StopSpeaking,
    /// Accessibility's "Play sample".
    PlaySample,
    /// "Silence sample".
    StopSample,
    /// The Accessibility page's Text-to-speech panel was left: the sample stops.
    LeftTtsPanel,
}

/// Why the natural voice failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NaturalFailure {
    /// The model or a voice could not be downloaded.
    Download,
    /// Less than 200 MB free on the volume.
    DiskSpace,
    /// ONNX Runtime or the session could not start.
    Runtime,
}

/// The natural voice's life cycle (spec §7.2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NaturalState {
    /// Switched off.
    Off,
    /// Not fetched or loaded (yet).
    Idle,
    Fetching {
        done: u64,
        total: u64,
    },
    Loading,
    Ready,
    Failed {
        at: Timestamp,
        why: NaturalFailure,
    },
}

/// Which voice speaks an item.
#[derive(Clone, PartialEq, Eq)]
pub enum SpeechEngine {
    Natural(NarratorVoice),
    System { locale: String },
}

impl fmt::Debug for SpeechEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Natural(voice) => write!(f, "Natural({})", voice.id()),
            Self::System { locale } => write!(f, "System({locale})"),
        }
    }
}

/// What the speech runtime does. Its `Debug` carries no text.
#[derive(Clone, PartialEq)]
pub enum SpeechCommand {
    /// Download (if needed) and load the natural voice with `voice`'s table.
    PrepareNatural { voice: NarratorVoice },
    /// Speak `chunks` in order as item `id`; a pre-rendered first chunk of `id` is used.
    Speak {
        id: u64,
        engine: SpeechEngine,
        rate: f64,
        chunks: Vec<String>,
    },
    /// Answer [`SpeechEvent::WaitElapsed`] for `id` after `after`.
    WaitForNatural { id: u64, after: Duration },
    /// Stop item `id` now (flush what plays, drop what is synthesised).
    Stop { id: u64 },
    /// Drop the natural voice's session (switched off).
    UnloadNatural,
    /// Render the first chunk of item `id`, which plays next, and keep it for its `Speak`.
    Prerender {
        id: u64,
        engine: SpeechEngine,
        rate: f64,
        chunk: String,
    },
    /// Drop what was pre-rendered for item `id`.
    DropPrerender { id: u64 },
}

impl fmt::Debug for SpeechCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PrepareNatural { voice } => write!(f, "PrepareNatural({})", voice.id()),
            Self::Speak {
                id, engine, chunks, ..
            } => write!(f, "Speak({id}, {engine:?}, {} chunks)", chunks.len()),
            Self::WaitForNatural { id, after } => write!(f, "WaitForNatural({id}, {after:?})"),
            Self::Stop { id } => write!(f, "Stop({id})"),
            Self::UnloadNatural => write!(f, "UnloadNatural"),
            Self::Prerender { id, engine, .. } => write!(f, "Prerender({id}, {engine:?})"),
            Self::DropPrerender { id } => write!(f, "DropPrerender({id})"),
        }
    }
}

/// What the speech runtime reports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpeechEvent {
    /// Download progress of the natural voice's files.
    Progress {
        done: u64,
        total: u64,
    },
    NaturalReady,
    NaturalFailed(NaturalFailure),
    WaitElapsed {
        id: u64,
    },
    /// Item `id` played to its end.
    Finished {
        id: u64,
    },
    /// Item `id` failed; `first_chunk` when nothing of it was played.
    Failed {
        id: u64,
        first_chunk: bool,
    },
}

/// What the speaker needs to know of the machine for a decision.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub settings: ReadAloudLocal,
    pub now: Timestamp,
}

#[derive(Clone, Debug, PartialEq)]
struct Queued {
    id: u64,
    item: Item,
}

#[derive(Clone, Debug, PartialEq)]
struct Playing {
    id: u64,
    item: Item,
    /// Spoken by the natural voice (a first-chunk failure falls back to the system voice).
    natural: bool,
    /// Waiting for the natural voice (`WaitForNatural` sent, nothing spoken yet).
    waiting: bool,
}

/// The machine-wide speaker.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadAloud {
    natural: NaturalState,
    playing: Option<Playing>,
    queue: VecDeque<Queued>,
    slot: Option<Queued>,
    recent: VecDeque<Snowflake>,
    prerendered: Option<u64>,
    next_id: u64,
}

impl Default for ReadAloud {
    fn default() -> Self {
        Self {
            natural: NaturalState::Idle,
            playing: None,
            queue: VecDeque::new(),
            slot: None,
            recent: VecDeque::new(),
            prerendered: None,
            next_id: 1,
        }
    }
}

impl ReadAloud {
    /// Whether anything plays or waits (the menu's "Stop speaking").
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.playing.is_some() || !self.queue.is_empty() || self.slot.is_some()
    }

    /// Whether the sample plays (Accessibility's "Silence sample").
    #[must_use]
    pub fn sample_playing(&self) -> bool {
        self.playing
            .as_ref()
            .is_some_and(|playing| matches!(playing.item.source, Source::Sample { .. }))
    }

    /// The natural voice's state, for the settings' status line.
    #[must_use]
    pub fn natural(&self) -> &NaturalState {
        &self.natural
    }

    /// How many `/tts` messages wait.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.queue.len()
    }

    fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    /// Whether the message `id` was spoken lately, plays or waits.
    fn known(&self, message: Snowflake) -> bool {
        self.recent.contains(&message)
            || self
                .playing
                .as_ref()
                .is_some_and(|p| p.item.source.message() == Some(message))
            || self
                .queue
                .iter()
                .any(|q| q.item.source.message() == Some(message))
            || self
                .slot
                .as_ref()
                .is_some_and(|q| q.item.source.message() == Some(message))
    }

    // --- Engine choice (spec §7.6) ---------------------------------------------------------

    /// The narrator when the natural voice should speak `item`: on, English, not failed
    /// within [`RETRY_AFTER`].
    fn wants_natural(&self, item: &Item, cx: &Context) -> Option<NarratorVoice> {
        if !cx.settings.natural_voice {
            return None;
        }
        let voice = resolve_voice(&item.locale, cx.settings.narrator_voice)?;
        if let NaturalState::Failed { at, .. } = self.natural
            && recent_failure(at, cx.now)
        {
            return None;
        }
        Some(voice)
    }

    fn speak(id: u64, item: &Item, engine: SpeechEngine) -> SpeechCommand {
        let limit = match engine {
            SpeechEngine::Natural(_) => NATURAL_CHUNK,
            SpeechEngine::System { .. } => SYSTEM_CHUNK,
        };
        let cap = matches!(item.source, Source::Sample { .. }).then_some(SAMPLE_CAP);
        SpeechCommand::Speak {
            id,
            engine,
            rate: item.rate,
            chunks: chunks_for_message(&generic(&item.text, cap), limit),
        }
    }

    fn system(item: &Item) -> SpeechEngine {
        SpeechEngine::System {
            locale: item.locale.clone(),
        }
    }

    /// Asks for the natural voice unless it is on its way or there.
    fn prepare(&mut self, voice: NarratorVoice, out: &mut Vec<SpeechCommand>) {
        if matches!(
            self.natural,
            NaturalState::Fetching { .. } | NaturalState::Loading | NaturalState::Ready
        ) {
            return;
        }
        self.natural = NaturalState::Fetching { done: 0, total: 0 };
        out.push(SpeechCommand::PrepareNatural { voice });
    }

    /// Starts `queued` playing.
    fn start(&mut self, queued: Queued, cx: &Context, out: &mut Vec<SpeechCommand>) {
        if self.prerendered == Some(queued.id) {
            // Its `Speak` takes the pre-rendered chunk.
            self.prerendered = None;
        }
        let Queued { id, item } = queued;
        match self.wants_natural(&item, cx) {
            Some(voice) if self.natural == NaturalState::Ready => {
                out.push(Self::speak(id, &item, SpeechEngine::Natural(voice)));
                self.playing = Some(Playing {
                    id,
                    item,
                    natural: true,
                    waiting: false,
                });
            }
            Some(voice) => {
                self.prepare(voice, out);
                out.push(SpeechCommand::WaitForNatural {
                    id,
                    after: MODEL_WAIT,
                });
                self.playing = Some(Playing {
                    id,
                    item,
                    natural: true,
                    waiting: true,
                });
            }
            None => {
                out.push(Self::speak(id, &item, Self::system(&item)));
                self.playing = Some(Playing {
                    id,
                    item,
                    natural: false,
                    waiting: false,
                });
            }
        }
    }

    /// The next item to play when the playing one ends: the first waiting `/tts`, else the
    /// narration slot.
    fn next(&self) -> Option<&Queued> {
        self.queue.front().or(self.slot.as_ref())
    }

    /// Plays the next item, if any.
    fn advance(&mut self, cx: &Context, out: &mut Vec<SpeechCommand>) {
        self.playing = None;
        let next = self.queue.pop_front().or_else(|| self.slot.take());
        if let Some(next) = next {
            self.start(next, cx, out);
        }
        self.refresh_prerender(cx, out);
    }

    /// Keeps exactly the next item's first chunk rendered while something plays (Charles's
    /// pre-render rule), dropping one that is no longer next.
    fn refresh_prerender(&mut self, cx: &Context, out: &mut Vec<SpeechCommand>) {
        let wanted = if self.playing.is_some() {
            self.next().cloned()
        } else {
            None
        };
        let wanted_id = wanted.as_ref().map(|q| q.id);
        if self.prerendered == wanted_id {
            return;
        }
        if let Some(old) = self.prerendered.take() {
            out.push(SpeechCommand::DropPrerender { id: old });
        }
        let Some(Queued { id, item }) = wanted else {
            return;
        };
        // Pre-render only with an engine that can speak now: the natural voice when ready, the
        // system voice when the natural one is not wanted.
        let engine = match self.wants_natural(&item, cx) {
            Some(voice) if self.natural == NaturalState::Ready => SpeechEngine::Natural(voice),
            Some(_) => return,
            None => Self::system(&item),
        };
        let SpeechCommand::Speak { chunks, rate, .. } = Self::speak(id, &item, engine.clone())
        else {
            return;
        };
        let Some(chunk) = chunks.into_iter().next() else {
            return;
        };
        self.prerendered = Some(id);
        out.push(SpeechCommand::Prerender {
            id,
            engine,
            rate,
            chunk,
        });
    }

    /// Stops what plays (without advancing).
    fn stop_playing(&mut self, out: &mut Vec<SpeechCommand>) {
        if let Some(playing) = self.playing.take() {
            out.push(SpeechCommand::Stop { id: playing.id });
        }
    }

    fn remember(&mut self, item: &Item) {
        if let Some(message) = item.source.message() {
            self.recent.push_back(message);
            while self.recent.len() > RECENT {
                self.recent.pop_front();
            }
        }
    }

    // --- Inputs ----------------------------------------------------------------------------

    /// A message heard by an account's rules, or a manual item (spec §4.1's table).
    pub fn enqueue(&mut self, item: Item, cx: &Context) -> Vec<SpeechCommand> {
        let mut out = Vec::new();
        if let Some(message) = item.source.message()
            && item.kind != Kind::Manual
            && self.known(message)
        {
            return out;
        }
        let id = self.take_id();
        let queued = Queued { id, item };
        let playing_kind = self.playing.as_ref().map(|p| p.item.kind);
        match (queued.item.kind, playing_kind) {
            (_, None) => self.start(queued, cx, &mut out),
            // Manual speech interrupts whatever plays; an interrupted `/tts` is dropped.
            (Kind::Manual, Some(_)) => {
                self.stop_playing(&mut out);
                self.start(queued, cx, &mut out);
            }
            // `/tts` cuts off a narration, waits behind anything else.
            (Kind::Tts, Some(Kind::Narration { .. })) => {
                self.stop_playing(&mut out);
                self.start(queued, cx, &mut out);
            }
            (Kind::Tts, Some(_)) => {
                self.queue.push_back(queued);
                while self.queue.len() > MAX_WAITING {
                    self.queue.pop_front();
                }
            }
            // A narration interrupts a narration, else waits in the slot (a newer replaces).
            (Kind::Narration { .. }, Some(Kind::Narration { .. })) => {
                self.stop_playing(&mut out);
                self.start(queued, cx, &mut out);
            }
            (Kind::Narration { .. }, Some(_)) => self.slot = Some(queued),
        }
        self.refresh_prerender(cx, &mut out);
        out
    }

    /// An account's request.
    pub fn apply_request(&mut self, request: ReadAloudRequest, cx: &Context) -> Vec<SpeechCommand> {
        let mut out = Vec::new();
        match request {
            ReadAloudRequest::Heard(item) => return self.enqueue(item, cx),
            ReadAloudRequest::Deleted { account, messages } => {
                let hit = |item: &Item| {
                    item.source.account() == account
                        && item.source.message().is_some_and(|m| messages.contains(&m))
                };
                self.queue.retain(|q| !hit(&q.item));
                if self.slot.as_ref().is_some_and(|q| hit(&q.item)) {
                    self.slot = None;
                }
                if self.playing.as_ref().is_some_and(|p| hit(&p.item)) {
                    self.stop_playing(&mut out);
                    self.advance(cx, &mut out);
                    return out;
                }
            }
            ReadAloudRequest::ChannelSelected { account, channel } => {
                let elsewhere = |item: &Item| {
                    matches!(
                        item.kind,
                        Kind::Narration {
                            current_channel_only: true
                        }
                    ) && matches!(item.source, Source::Message { account: a, channel: c, .. } if a == account && Some(c) != channel)
                };
                if self.slot.as_ref().is_some_and(|q| elsewhere(&q.item)) {
                    self.slot = None;
                }
                if self.playing.as_ref().is_some_and(|p| elsewhere(&p.item)) {
                    self.stop_playing(&mut out);
                    self.advance(cx, &mut out);
                    return out;
                }
            }
            ReadAloudRequest::RateChanged { account, rate } => {
                // Waiting items follow the new speed (Review M3); a first chunk rendered at the
                // old one is dropped and rendered again.
                for queued in self.queue.iter_mut().chain(self.slot.as_mut()) {
                    if queued.item.source.account() == account {
                        queued.item.rate = rate;
                    }
                }
                if let Some(held) = self.prerendered {
                    let theirs = self
                        .queue
                        .iter()
                        .chain(self.slot.as_ref())
                        .any(|q| q.id == held && q.item.source.account() == account);
                    if theirs {
                        self.prerendered = None;
                        out.push(SpeechCommand::DropPrerender { id: held });
                    }
                }
                if self
                    .playing
                    .as_ref()
                    .is_some_and(|p| p.item.source.account() == account)
                {
                    self.stop_playing(&mut out);
                    self.advance(cx, &mut out);
                    return out;
                }
            }
            ReadAloudRequest::LoggedOut(account) => {
                self.queue.retain(|q| q.item.source.account() != account);
                if self
                    .slot
                    .as_ref()
                    .is_some_and(|q| q.item.source.account() == account)
                {
                    self.slot = None;
                }
                if self
                    .playing
                    .as_ref()
                    .is_some_and(|p| p.item.source.account() == account)
                {
                    self.stop_playing(&mut out);
                    self.advance(cx, &mut out);
                    return out;
                }
            }
        }
        self.refresh_prerender(cx, &mut out);
        out
    }

    /// "Stop speaking": everything stops, the queue and the slot are cleared.
    pub fn stop_all(&mut self, cx: &Context) -> Vec<SpeechCommand> {
        let mut out = Vec::new();
        self.queue.clear();
        self.slot = None;
        self.stop_playing(&mut out);
        self.refresh_prerender(cx, &mut out);
        out
    }

    /// "Silence sample" and leaving the panel: the sample stops; the queue resumes.
    pub fn stop_sample(&mut self, cx: &Context) -> Vec<SpeechCommand> {
        let mut out = Vec::new();
        if self.sample_playing() {
            self.stop_playing(&mut out);
            self.advance(cx, &mut out);
        }
        out
    }

    /// Self-deafened: automatic speech stops and its queue and slot are cleared; manual
    /// speech continues.
    pub fn deafened(&mut self, cx: &Context) -> Vec<SpeechCommand> {
        let mut out = Vec::new();
        self.queue.clear();
        self.slot = None;
        if self
            .playing
            .as_ref()
            .is_some_and(|p| p.item.kind != Kind::Manual)
        {
            self.stop_playing(&mut out);
        }
        self.refresh_prerender(cx, &mut out);
        out
    }

    /// "Natural voice" or the narrator voice changed (`cx` holds the new settings): the
    /// current item stops and the queue continues; switching off unloads, switching on or
    /// choosing a voice prefetches (spec §7.2).
    pub fn settings_changed(
        &mut self,
        old: &ReadAloudLocal,
        cx: &Context,
        front_locale: &str,
    ) -> Vec<SpeechCommand> {
        let mut out = Vec::new();
        let new = cx.settings;
        if new.natural_voice == old.natural_voice && new.narrator_voice == old.narrator_voice {
            return out;
        }
        if !new.natural_voice {
            if self.natural != NaturalState::Off {
                out.push(SpeechCommand::UnloadNatural);
            }
            self.natural = NaturalState::Off;
        } else {
            if self.natural == NaturalState::Off {
                self.natural = NaturalState::Idle;
            }
            let voice = resolve_voice(front_locale, new.narrator_voice).or(new.narrator_voice);
            if let Some(voice) = voice {
                if new.narrator_voice != old.narrator_voice && self.natural == NaturalState::Ready {
                    // Another voice's table: the session stays, the table is fetched.
                    out.push(SpeechCommand::PrepareNatural { voice });
                } else {
                    self.prepare(voice, &mut out);
                }
            }
        }
        if self.playing.is_some() {
            self.stop_playing(&mut out);
            self.advance(cx, &mut out);
        } else {
            self.refresh_prerender(cx, &mut out);
        }
        out
    }

    /// The speech runtime's report.
    pub fn on_event(&mut self, event: SpeechEvent, cx: &Context) -> Vec<SpeechCommand> {
        let mut out = Vec::new();
        match event {
            SpeechEvent::Progress { done, total } => {
                if matches!(
                    self.natural,
                    NaturalState::Fetching { .. } | NaturalState::Idle
                ) {
                    self.natural = if total > 0 && done >= total {
                        NaturalState::Loading
                    } else {
                        NaturalState::Fetching { done, total }
                    };
                }
            }
            SpeechEvent::NaturalReady => {
                if self.natural != NaturalState::Off {
                    self.natural = NaturalState::Ready;
                }
                self.resolve_wait(true, cx, &mut out);
            }
            SpeechEvent::NaturalFailed(why) => {
                // While ready, only another voice's table failed: the loaded voice stays (that
                // voice's items fall back on their own, chunk by chunk).
                if !matches!(self.natural, NaturalState::Off | NaturalState::Ready) {
                    self.natural = NaturalState::Failed { at: cx.now, why };
                }
                self.resolve_wait(false, cx, &mut out);
            }
            SpeechEvent::WaitElapsed { id } => {
                if self
                    .playing
                    .as_ref()
                    .is_some_and(|p| p.id == id && p.waiting)
                {
                    self.resolve_wait(false, cx, &mut out);
                }
            }
            SpeechEvent::Finished { id } => {
                if let Some(playing) = self.playing.as_ref().filter(|p| p.id == id) {
                    let item = playing.item.clone();
                    self.remember(&item);
                    self.advance(cx, &mut out);
                    return out;
                }
            }
            SpeechEvent::Failed { id, first_chunk } => {
                if let Some(playing) = self.playing.clone().filter(|p| p.id == id) {
                    if playing.natural && first_chunk {
                        // The whole text again in the system voice (`VT:286-289`).
                        out.push(Self::speak(id, &playing.item, Self::system(&playing.item)));
                        self.playing = Some(Playing {
                            natural: false,
                            waiting: false,
                            ..playing
                        });
                    } else {
                        self.remember(&playing.item);
                        self.advance(cx, &mut out);
                        return out;
                    }
                }
            }
        }
        self.refresh_prerender(cx, &mut out);
        out
    }

    /// The playing item waits for the natural voice: speak it, naturally when `ready`, else in
    /// the system voice.
    fn resolve_wait(&mut self, ready: bool, cx: &Context, out: &mut Vec<SpeechCommand>) {
        let Some(playing) = self.playing.clone().filter(|p| p.waiting) else {
            return;
        };
        let voice = ready
            .then(|| self.wants_natural(&playing.item, cx))
            .flatten();
        let (engine, natural) = match voice {
            Some(voice) => (SpeechEngine::Natural(voice), true),
            None => (Self::system(&playing.item), false),
        };
        out.push(Self::speak(playing.id, &playing.item, engine));
        self.playing = Some(Playing {
            natural,
            waiting: false,
            ..playing
        });
    }
}

/// Whether a failure at `at` is within [`RETRY_AFTER`] of `now`.
fn recent_failure(at: Timestamp, now: Timestamp) -> bool {
    let elapsed = now.unix_millis().saturating_sub(at.unix_millis());
    u128::try_from(elapsed).unwrap_or(0) < RETRY_AFTER.as_millis()
}

/// The speaker's context on `machine`: the `[read_aloud]` table and the clock.
#[must_use]
pub fn context(machine: &crate::machine::Machine) -> Context {
    Context {
        settings: machine
            .settings
            .as_ref()
            .map(|settings| settings.read_aloud)
            .unwrap_or_default(),
        now: machine.clock.now(),
    }
}

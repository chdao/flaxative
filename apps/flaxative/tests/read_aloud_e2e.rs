//! Read aloud end to end (read aloud plan Task 14, spec §11.4): the whole client on the
//! in-process `DevServer` playing `fixtures/scenarios/dailyuse.toml` (the user and ada, and
//! the guild "Forked"), with the speech engine replaced by a fake that records what it is
//! asked to say. The devserver's voice backend plays on a paced null audio host, so nothing
//! reaches the speakers; nothing is downloaded (the fake has no natural voice to fetch, and
//! `cargo xtask ci` sets `FLUXER_TTS_FORBID=1` besides).
//!
//! Ada's `/tts` messages come from the devserver's chat script (`ChatStep::TtsMessage`); the
//! user's own go through the composer like typed text.

#![cfg(feature = "devserver")]

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative::speech_rt::{Backend, Pcm, SynthError};
use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::messages::MessageState;
use flaxative_core::read_aloud::machine::{NaturalFailure, ReadAloudAction};
use flaxative_core::read_aloud::voices::NarratorVoice;
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::queue::PrefsChange;
use flaxative_core::{App, Auth, CoreEvent, MuteDuration, MuteTarget, UserAction, notif_settings};
use flaxative_platform::Paths;
use flaxative_platform::update::CancelToken;
use fluxer_devserver::ChatStep;
use fluxer_proto::Snowflake;
use tokio::sync::mpsc;

const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The category "Lobby" of Forked, with #general and #announcements in it.
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
/// #old-news, under "Archive" (not muted).
const OLD_NEWS: Snowflake = Snowflake(1_554_245_923_565_993_996);
/// The DM with ada.
const ADA_DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const STEP: Duration = Duration::from_secs(30);

/// One synthesis call: the chunk, and the system voice's locale (`None`: the natural voice).
#[derive(Clone, Debug, PartialEq)]
struct Said {
    chunk: String,
    locale: Option<String>,
}

/// Records every chunk; each is `seconds` of quiet, or ten seconds for a chunk with "long".
struct Recorder {
    seconds: f32,
    said: Mutex<Vec<Said>>,
}

impl Recorder {
    fn pcm(&self, chunk: &str, locale: Option<&str>) -> Pcm {
        self.said.lock().unwrap().push(Said {
            chunk: chunk.to_owned(),
            locale: locale.map(str::to_owned),
        });
        let seconds = if chunk.contains("long") {
            10.0
        } else {
            self.seconds
        };
        Pcm {
            rate: 24_000,
            samples: vec![0; (24_000.0 * seconds) as usize],
        }
    }
}

impl Backend for Recorder {
    fn prepare(
        &self,
        _: NarratorVoice,
        _: &(dyn Fn(u64, u64) + Sync),
        _: &CancelToken,
    ) -> Result<(), NaturalFailure> {
        // The natural voice is never fetched here.
        Err(NaturalFailure::Runtime)
    }
    fn unload(&self) {}
    fn natural(
        &self,
        chunk: &str,
        _: NarratorVoice,
        _: f64,
        _: &AtomicBool,
    ) -> Result<Pcm, SynthError> {
        Ok(self.pcm(chunk, None))
    }
    fn system(&self, chunk: &str, locale: &str, _: f64, _: &AtomicBool) -> Result<Pcm, SynthError> {
        Ok(self.pcm(chunk, Some(locale)))
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    recorder: Arc<Recorder>,
    _home: tempfile::TempDir,
}

impl Rig {
    async fn start(scenario: &str) -> Self {
        let home = tempfile::tempdir().expect("a temporary home");
        let recorder = Arc::new(Recorder {
            seconds: 0.2,
            said: Mutex::new(Vec::new()),
        });
        // English, whatever the account's locale (`read_aloud_fr` is French): the language is
        // the process's, and narration speaks it since i18n Task 28. The voice still follows
        // the account's locale.
        let config = Config {
            devserver: Some(scenario.to_owned()),
            audio_null: true,
            language: Some(flaxative_i18n::SOURCE.to_owned()),
            ..Config::default()
        };
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home.path()))
            .with_devserver_settings()
            .with_speech_backend(Arc::clone(&recorder) as Arc<dyn Backend>)
            .start();
        let rig = Self {
            events,
            handle,
            recorder,
            _home: home,
        };
        rig.wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&FORKED)
        })
        .await;
        rig.act(UserAction::SelectChannel(GENERAL)).await;
        rig.wait_for("#general open", |app| {
            app.ui.selected_channel == Some(GENERAL)
        })
        .await;
        rig
    }

    async fn act(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    /// Ada sends `content` to `channel` as a `/tts` message.
    fn ada_tts(&self, channel: Snowflake, content: &str) {
        self.handle
            .chat_script()
            .expect("the devserver runs")
            .run(&ChatStep::TtsMessage {
                channel_id: channel,
                user_id: ADA,
                content: content.to_owned(),
            })
            .expect("ada's /tts");
    }

    /// The user types `text` into `channel`'s composer and sends it.
    async fn type_and_send(&self, channel: Snowflake, text: &str) {
        self.act(UserAction::SelectChannel(channel)).await;
        self.act(UserAction::ComposerEdited {
            channel_id: channel,
            text: text.to_owned(),
            cursor: text.len(),
        })
        .await;
        self.act(UserAction::SendDraft(channel)).await;
    }

    fn said(&self) -> Vec<Said> {
        self.recorder.said.lock().unwrap().clone()
    }

    /// Everything said so far, chunks joined with spaces.
    fn text(&self) -> String {
        self.said()
            .iter()
            .map(|said| said.chunk.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Waits until what was said contains `needle`.
    async fn heard(&self, needle: &str) {
        let deadline = tokio::time::Instant::now() + STEP;
        while !self.text().contains(needle) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting to hear {needle:?}; heard {:?}",
                self.said()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits until nothing plays or waits.
    async fn quiet(&self) {
        self.wait_for("speech to finish", |app| !app.machine.read_aloud.is_busy())
            .await;
    }

    /// The confirmed message of `channel` whose content is `content`.
    async fn message(&self, channel: Snowflake, content: &str) -> fluxer_proto::Message {
        let app = self
            .wait_for("the message, confirmed", |app| {
                find(app, channel, content).is_some()
            })
            .await;
        find(&app, channel, content).expect("found")
    }

    async fn mute(&self, target: MuteTarget, muted: impl Fn(&App) -> bool) {
        self.act(UserAction::Mute(target, MuteDuration::Forever))
            .await;
        self.wait_for("the mute", muted).await;
    }
}

fn find(app: &App, channel: Snowflake, content: &str) -> Option<fluxer_proto::Message> {
    app.messages
        .by_channel
        .get(&channel)?
        .items
        .values()
        .filter(|record| record.state == MessageState::Sent)
        .map(|record| &record.message)
        .find(|message| message.content == content)
        .cloned()
}

/// Ada's `/tts` in #general, which the user views, is spoken as "Ada L. said: …" in the account's
/// language (en-US in this scenario).
#[tokio::test(flavor = "multi_thread")]
async fn tts_in_viewed_channel_spoken() {
    let rig = Rig::start("dailyuse").await;
    rig.ada_tts(GENERAL, "the build is green");
    rig.heard("said: the build is green").await;
    let said = rig.said();
    assert_eq!(said.len(), 1, "{said:?}");
    // Ada's nickname in Forked.
    assert_eq!(said[0].chunk, "Ada L. said: the build is green");
    assert_eq!(said[0].locale.as_deref(), Some("en-US"));
    rig.handle.shutdown().await;
}

/// Q1: a `/tts` in a channel the user is not viewing is spoken too.
#[tokio::test(flavor = "multi_thread")]
async fn tts_in_other_channel_spoken() {
    let rig = Rig::start("dailyuse").await;
    rig.ada_tts(ANNOUNCEMENTS, "elsewhere news");
    rig.heard("said: elsewhere news").await;
    rig.handle.shutdown().await;
}

/// After the user mutes the other channel, then its category, then the server, a `/tts` there
/// is not spoken; one sent after it in an unmuted place is.
#[tokio::test(flavor = "multi_thread")]
async fn muted_channel_category_guild_not_spoken() {
    let rig = Rig::start("dailyuse").await;
    rig.mute(MuteTarget::Channel(ANNOUNCEMENTS), |app| {
        notif_settings::muted_until(app, MuteTarget::Channel(ANNOUNCEMENTS)).is_some()
    })
    .await;
    rig.ada_tts(ANNOUNCEMENTS, "muted channel");
    rig.ada_tts(GENERAL, "after the channel");
    rig.heard("after the channel").await;

    rig.act(UserAction::Unmute(MuteTarget::Channel(ANNOUNCEMENTS)))
        .await;
    rig.mute(MuteTarget::Category(LOBBY), |app| {
        notif_settings::muted_until(app, MuteTarget::Category(LOBBY)).is_some()
    })
    .await;
    rig.ada_tts(ANNOUNCEMENTS, "muted category");
    rig.ada_tts(OLD_NEWS, "after the category");
    rig.heard("after the category").await;

    rig.act(UserAction::Unmute(MuteTarget::Category(LOBBY)))
        .await;
    rig.mute(MuteTarget::Guild(FORKED), |app| {
        notif_settings::muted_until(app, MuteTarget::Guild(FORKED)).is_some()
    })
    .await;
    rig.ada_tts(ANNOUNCEMENTS, "muted server");
    rig.ada_tts(ADA_DM, "after the server");
    rig.heard("after the server").await;

    let text = rig.text();
    for muted in ["muted channel", "muted category", "muted server"] {
        assert!(!text.contains(muted), "{muted} was spoken: {text}");
    }
    rig.handle.shutdown().await;
}

/// Q2: two quick `/tts` messages are both spoken in full, in order (the second waits).
#[tokio::test(flavor = "multi_thread")]
async fn two_quick_tts_both_in_order() {
    let rig = Rig::start("dailyuse").await;
    let first = "first message, which is long enough to be split into more than one chunk \
                 because the first chunk of a message stops near seventy characters";
    rig.ada_tts(GENERAL, first);
    rig.ada_tts(GENERAL, "second message");
    rig.heard("second message").await;
    rig.quiet().await;
    let text = rig.text();
    let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let one = text.find("first message").expect("the first");
    let two = text.find("second message").expect("the second");
    assert!(one < two, "{text}");
    assert!(
        words(&text).contains(&words(first)),
        "the first in full: {text}"
    );
    rig.handle.shutdown().await;
}

/// Q4: with the account's `locale` `fr`, the user's own `/tts` goes to the system voice in
/// French.
#[tokio::test(flavor = "multi_thread")]
async fn french_account_uses_system_fr() {
    let rig = Rig::start("read_aloud_fr").await;
    rig.type_and_send(ADA_DM, "/tts bonjour à tous").await;
    rig.heard("bonjour à tous").await;
    let said = rig.said();
    assert_eq!(said[0].locale.as_deref(), Some("fr"), "{said:?}");
    rig.handle.shutdown().await;
}

/// The user's own `/tts` echo is spoken.
#[tokio::test(flavor = "multi_thread")]
async fn own_echo_spoken() {
    let rig = Rig::start("dailyuse").await;
    rig.type_and_send(ADA_DM, "/tts hello from me").await;
    let sent = rig.message(ADA_DM, "hello from me").await;
    assert!(sent.tts, "sent as a /tts message");
    assert_eq!(sent.author.id, ME);
    rig.heard("said: hello from me").await;
    rig.handle.shutdown().await;
}

/// Deleting the message being spoken stops it: its later chunks are never synthesised.
#[tokio::test(flavor = "multi_thread")]
async fn delete_stops() {
    let rig = Rig::start("dailyuse").await;
    let content = "a long message whose every chunk takes ten seconds to say, long enough \
                   to be deleted while it is still being read out, and then some more long \
                   words so that there are certainly three chunks or more of it to say long";
    rig.type_and_send(ADA_DM, &format!("/tts {content}")).await;
    let sent = rig.message(ADA_DM, content).await;
    rig.heard("long message").await;
    rig.wait_for("speaking", |app| app.machine.read_aloud.is_busy())
        .await;
    rig.act(UserAction::DeleteMessage {
        channel_id: ADA_DM,
        message_id: sent.id,
        confirmed: true,
    })
    .await;
    rig.quiet().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let said = rig.said();
    assert!(
        said.len() <= 2,
        "at most the playing chunk and the next: {said:?}"
    );
    assert!(
        !rig.text().contains("certainly three chunks"),
        "the rest was not said: {said:?}"
    );
    rig.handle.shutdown().await;
}

/// With "Enable /tts speech playback" off, `/tts x` goes out as literal text without `tts`,
/// and ada's `/tts` is no longer spoken.
#[tokio::test(flavor = "multi_thread")]
async fn switch_off_sends_literal_and_stops_hearing() {
    let rig = Rig::start("dailyuse").await;
    rig.act(UserAction::Settings(SettingsAction::WritePrefs(vec![
        PrefsChange::EnableTtsCommand(false),
    ])))
    .await;
    rig.wait_for("the switch off", |app| {
        !flaxative_core::selectors::settings_pages::accessibility(app).enable_tts_command
    })
    .await;

    rig.type_and_send(ADA_DM, "/tts x").await;
    let sent = rig.message(ADA_DM, "/tts x").await;
    assert!(!sent.tts, "sent as text");

    rig.ada_tts(GENERAL, "not heard");
    let heard = rig.message(GENERAL, "not heard").await;
    // What is asked after it is spoken, so it would have been by then.
    rig.act(UserAction::ReadAloud(ReadAloudAction::SpeakMessage {
        channel_id: GENERAL,
        message_id: heard.id,
    }))
    .await;
    rig.heard("not heard").await;
    rig.quiet().await;
    let said = rig.said();
    assert_eq!(said.len(), 1, "only Speak message: {said:?}");
    assert_eq!(said[0].chunk, "not heard", "without the 'said' frame");
    rig.handle.shutdown().await;
}

/// "Speak message" from the message menu speaks the cleaned text: no markdown, mentions by
/// nickname, no "said" frame.
#[tokio::test(flavor = "multi_thread")]
async fn speak_message_speaks_cleaned_text() {
    let rig = Rig::start("dailyuse").await;
    let content = format!("**Hello** <@{}>, see ~~this~~ `that`", ADA.0);
    rig.type_and_send(ADA_DM, &content).await;
    let sent = rig.message(ADA_DM, &content).await;
    rig.act(UserAction::ReadAloud(ReadAloudAction::SpeakMessage {
        channel_id: ADA_DM,
        message_id: sent.id,
    }))
    .await;
    rig.heard("Hello").await;
    rig.quiet().await;
    assert_eq!(rig.text(), "Hello Ada L., see this that");
    rig.handle.shutdown().await;
}

//! The audio engine as the runtime drives it: [`AudioCommand`]s become `flaxative_audio` calls,
//! [`EngineEvent`]s become [`AudioEvent`]s (levels at most 20 times a second each), the
//! processed microphone goes to the voice session, and downloaded sound files wait here for
//! the `PlayClip` that plays them; a file still arriving plays as it arrives.
//!
//! The line input of a device share (Capture card spec §5.2) is the engine's second capture
//! stream: opened, closed and monitored on a thread of its own, in the order the store asks
//! (opening waits for the device), its raw 48 kHz stereo frames go to
//! `VoiceHandle::push_screen_audio` and nowhere else: never the capture chain, never
//! `push_microphone`.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bytes::Bytes;
use flaxative_audio::clip;
use flaxative_audio::{
    AudioEngine, AudioHost, CaptureChain, CaptureProcessor, ChainConfig, Chime as EngineChime,
    DenoiseStatus as EngineDenoise, Denoiser, DeviceInfo, Devices, EngineEvent, FRAME_LEN, Frame,
    GateConfig, GateMode, LineInputEvent, NullControl, SourceId, StreamOutput, StreamOutputChange,
};
use flaxative_core::CoreEvent;
use flaxative_core::voice::{
    AudioCommand, AudioDevice, AudioDevices, AudioEvent, CaptureConfig, Chime, ClipTag, Denoise,
    DenoiseStatus, DeviceId, GateThreshold, PlaybackSource,
};
use flaxative_platform::sound_cache::{DownloadWriter, SoundCache, SoundDownload};
use flaxative_voice::VoiceHandle;
use flaxative_voice::apm::{Apm, ApmConfig};
use fluxer_api::ApiClient;

/// Where the runtime's events go: the store's queue.
pub(crate) type Sink = Arc<dyn Fn(CoreEvent) + Send + Sync>;

/// Shortest time between two level reports of one kind (local, remote): 20 Hz.
pub(crate) const LEVEL_INTERVAL: Duration = Duration::from_millis(50);

/// The audio engine and what feeds it.
pub(crate) struct AudioRuntime {
    engine: Arc<AudioEngine>,
    media: Media,
    sink: Sink,
    /// The audio processing the engine's capture processor runs, `None` for none: replaced
    /// only when it changes, so moving a slider keeps the gain control's state.
    processing: Mutex<Option<ApmConfig>>,
    /// The line input's thread (Capture card spec §5.2); ends when this is dropped.
    line: mpsc::Sender<LineMessage>,
    /// Ends by itself once the engine, which owns the sender, is gone.
    _events: Option<JoinHandle<()>>,
    _pacer: Option<NullPacer>,
}

/// What the line input's thread is asked, in the order the store asked it.
enum LineMessage {
    /// Open `device` (the system default for `None`) and send its frames to `voice`.
    Open {
        device: Option<String>,
        monitor: bool,
        voice: Arc<VoiceHandle>,
    },
    Close,
    Monitor(bool),
    /// Close the line input and end; answered once it is closed.
    Shutdown(mpsc::Sender<()>),
}

impl AudioRuntime {
    /// Starts the engine on `host`; with `pace`, the virtual host's clock is advanced in real
    /// time (`--devserver`, `--audio-null`).
    pub(crate) fn start(host: Arc<dyn AudioHost>, pace: Option<NullControl>, sink: Sink) -> Self {
        let (events_tx, events_rx) = mpsc::channel();
        let engine = Arc::new(AudioEngine::start(host, events_tx));
        // The chimes are decoded on first use, which took ~60 ms of the runtime's task for
        // the self-join chime, holding back the "Voice connected" it plays with. Decoded
        // here instead, in the background, long before the first join.
        let decoded = std::thread::Builder::new()
            .name("fluxer-chimes".to_owned())
            .spawn(|| {
                for chime in EngineChime::ALL {
                    if let Err(error) = chime.clip() {
                        tracing::warn!(%error, chime = chime.name(), "a chime does not decode");
                    }
                }
            });
        if let Err(error) = decoded {
            tracing::debug!(%error, "the chimes are decoded on first use");
        }
        let events = {
            let sink = Arc::clone(&sink);
            std::thread::Builder::new()
                .name("flaxative-audio-events".to_owned())
                .spawn(move || forward_events(&events_rx, &sink))
                .map_err(|error| tracing::error!(%error, "cannot start the audio event thread"))
                .ok()
        };
        let (line, line_messages) = mpsc::channel();
        {
            let engine = Arc::clone(&engine);
            let spawned = std::thread::Builder::new()
                .name("fluxer-line-input".to_owned())
                .spawn(move || run_line_input(&engine, &line_messages));
            if let Err(error) = spawned {
                tracing::error!(%error, "cannot start the line input thread");
            }
        }
        Self {
            media: Media {
                engine: Arc::clone(&engine),
                ready: Arc::default(),
                sounds: Arc::new(Mutex::new(SoundCache::in_memory())),
                downloads: Arc::default(),
                prefetches: Arc::new(tokio::sync::Semaphore::new(PREFETCHES_AT_ONCE)),
            },
            engine,
            line,
            sink,
            processing: Mutex::new(None),
            _events: events,
            _pacer: pace.map(NullPacer::start),
        }
    }

    /// Puts the audio processing `config` asks for in front of the engine's capture chain,
    /// unless it is already there.
    fn set_processing(&self, config: CaptureConfig) {
        let wanted = processing_config(config);
        let mut current = self
            .processing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *current != wanted {
            self.engine.set_capture_processor(capture_processor(wanted));
            *current = wanted;
        }
    }

    pub(crate) fn engine(&self) -> &Arc<AudioEngine> {
        &self.engine
    }

    /// The downloaded sound files.
    pub(crate) fn media(&self) -> &Media {
        &self.media
    }

    /// Carries out one command. `output_percent` is the output volume setting (0–200), the
    /// gain the bundled chimes play at. The processed microphone goes to `voice`.
    pub(crate) fn execute(
        &self,
        command: AudioCommand,
        output_percent: u8,
        voice: &Arc<VoiceHandle>,
    ) {
        match command {
            AudioCommand::RefreshDevices => {
                let event = match self.engine.devices() {
                    Ok(devices) => AudioEvent::Devices(devices_of(devices)),
                    Err(error) => AudioEvent::Error(error.to_string()),
                };
                (self.sink)(CoreEvent::Audio(event));
            }
            AudioCommand::SetInputDevice(id) => self.engine.set_input_device(device(&id)),
            AudioCommand::SetOutputDevice(id) => self.engine.set_output_device(device(&id)),
            AudioCommand::SetStreamOutputDevice(id) => {
                self.engine.set_stream_output(stream_output(id.as_ref()));
            }
            AudioCommand::StartCapture(config) => {
                self.set_processing(config);
                let frames = self.engine.start_capture(chain_config(config));
                let voice = Arc::clone(voice);
                // Ends when the engine drops the sender: `StopCapture`, the next
                // `StartCapture`, or the engine stopping.
                let spawned = std::thread::Builder::new()
                    .name("flaxative-capture".to_owned())
                    .spawn(move || {
                        for frame in frames {
                            voice.push_microphone(&frame.samples, frame.channels);
                        }
                    });
                if let Err(error) = spawned {
                    tracing::error!(%error, "cannot start the capture thread");
                }
            }
            AudioCommand::StopCapture => self.engine.stop_capture(),
            AudioCommand::SetCaptureConfig(config) => {
                self.set_processing(config);
                self.engine.set_chain_config(chain_config(config));
            }
            AudioCommand::SetGain { source, gain } => self.engine.set_gain(source_id(source), gain),
            AudioCommand::PlayClip { clip, gain, tag } => {
                let file = self.media.take(&clip.key);
                let engine = Arc::clone(&self.engine);
                // Reserved here, in order with the stops the store sends after it: a clip
                // stopped while it is still being decoded never starts (#1161).
                let ticket = engine.reserve_clip(tag.0);
                // Decoding takes a while (a long sound on a slow machine, seconds; a file
                // that is still arriving, as long as it takes): not on the runtime's task. A
                // clip that cannot be played reports its end from the engine, which the store
                // waits for.
                tokio::task::spawn_blocking(move || {
                    // A whole file the engine decodes itself goes to it as before; one still
                    // arriving, or in Ogg Opus, is decoded here as it comes.
                    let whole = file
                        .as_ref()
                        .and_then(|file| file.outcome()?.ok())
                        .filter(|bytes| !clip::is_ogg_opus(bytes));
                    let played = match file {
                        Some(file) if whole.is_none() && !engine.has_clip(&clip.key) => {
                            play_arriving(&engine, ticket, &clip.key, &file, gain);
                            Ok(())
                        }
                        _ => engine
                            .play_reserved(ticket, &clip.key, whole, gain)
                            .map(|_| ()),
                    };
                    if let Err(error) = played {
                        tracing::warn!(%error, "a sound could not be played");
                    }
                });
            }
            AudioCommand::PlayClipBytes {
                key,
                bytes,
                gain,
                tag,
                ..
            } => {
                // A local file (the trimmer's preview): its bytes are decoded under `key`,
                // a key no downloaded sound uses and none plays again, so it is forgotten
                // at once instead of pushing played sounds out of the cache (#119).
                let bytes = Bytes::copy_from_slice(bytes.as_slice());
                let engine = Arc::clone(&self.engine);
                let ticket = engine.reserve_clip(tag.0);
                tokio::task::spawn_blocking(move || {
                    if let Err(error) = engine.play_reserved(ticket, &key, Some(bytes), gain) {
                        tracing::warn!(%error, "a sound could not be played");
                    }
                    engine.forget_clip(&key);
                });
            }
            // The clip ends now and reports its end; a tag not playing is ignored.
            AudioCommand::StopClip(tag) => self.engine.stop_clip(tag.0),
            AudioCommand::PlayChime(chime) => self.play_chime(chime, output_percent, 1.0),
            // Scaled by the notification sounds' master volume (Desktop shell 14).
            AudioCommand::PlayChimeAt { chime, gain } => {
                self.play_chime(chime, output_percent, gain);
            }
            // A device share's sound (Capture card spec §5.2): the engine answers with
            // `EngineEvent::LineInput`, which reaches the store as `AudioEvent::LineInput*`.
            AudioCommand::OpenLineInput {
                device: id,
                monitor,
            } => {
                self.send_line(LineMessage::Open {
                    device: device(&id).map(str::to_owned),
                    monitor,
                    voice: Arc::clone(voice),
                });
            }
            AudioCommand::CloseLineInput => self.send_line(LineMessage::Close),
            AudioCommand::SetLineMonitor(on) => self.send_line(LineMessage::Monitor(on)),
            AudioCommand::StopChime(chime) => {
                self.engine.stop_chime(engine_chime(chime));
            }
            AudioCommand::StartMicTest => self.engine.start_mic_test(),
            AudioCommand::StopMicTest => self.engine.stop_mic_test(),
        }
    }

    fn send_line(&self, message: LineMessage) {
        if self.line.send(message).is_err() {
            tracing::warn!("the line input thread has stopped; a line input command was lost");
        }
    }

    /// Closes the line input, if open, and ends its thread; returns once it is closed. For
    /// the runtime's shutdown (Capture card spec §8.2). Idempotent.
    pub(crate) fn shutdown_line_input(&self) {
        let (done, closed) = mpsc::channel();
        if self.line.send(LineMessage::Shutdown(done)).is_ok() {
            // The thread answers once the input is closed; it is gone if it cannot.
            let _ = closed.recv();
        }
    }

    /// Plays a bundled sound at the output volume (`output_percent`, 0–200) times `scale`.
    fn play_chime(&self, chime: Chime, output_percent: u8, scale: f32) {
        let gain = f32::from(output_percent) / 100.0 * scale;
        let chime = engine_chime(chime);
        match self.engine.play_chime(chime, gain) {
            Ok(duration) => tracing::info!(
                since_join_ms = flaxative_voice::trace::ms(),
                chime = chime.name(),
                gain,
                duration_ms = duration.as_millis(),
                "voice: chime played"
            ),
            Err(error) => tracing::warn!(
                %error,
                chime = chime.name(),
                "voice: a chime could not be played"
            ),
        }
    }

    /// The room is left: what was playing from it stops, its participants leave the mix,
    /// files nobody took are dropped.
    pub(crate) fn room_left(&self) {
        self.engine.stop_clips();
        self.engine.remove_all_remote();
        self.media.clear();
    }
}

/// The line input's thread: carries out the store's line input commands in order. Opening
/// waits for the engine to open the device; the frames of an open input are drained by a
/// thread of their own into `push_screen_audio` until the input is closed, replaced or lost
/// (the engine ends the receiver). Never the microphone's path.
fn run_line_input(engine: &AudioEngine, messages: &mpsc::Receiver<LineMessage>) {
    while let Ok(message) = messages.recv() {
        match message {
            LineMessage::Open {
                device,
                monitor,
                voice,
            } => match engine.open_line_input(device.as_deref(), monitor) {
                Ok(frames) => {
                    let spawned = std::thread::Builder::new()
                        .name("fluxer-line-frames".to_owned())
                        .spawn(move || {
                            for frame in frames {
                                if frame.channels == 2 {
                                    voice.push_screen_audio(&frame.samples);
                                }
                            }
                        });
                    if let Err(error) = spawned {
                        tracing::error!(%error, "cannot start the line input's frame thread");
                        engine.close_line_input();
                    }
                }
                // Reported to the store by the engine's `LineInput(Failed)`.
                Err(error) => tracing::debug!(%error, "stream sound: the line input did not open"),
            },
            LineMessage::Close => engine.close_line_input(),
            LineMessage::Monitor(on) => engine.set_line_monitor(on),
            LineMessage::Shutdown(done) => {
                engine.close_line_input();
                // The engine closes on its worker: wait for it, so the device really is
                // released when the shutdown goes on (and when a test looks).
                engine.sync();
                let _ = done.send(());
                return;
            }
        }
    }
    engine.close_line_input();
}

/// Logs what the line input did: the device's name only, never a sample.
fn log_line_input(event: &LineInputEvent) {
    match event {
        LineInputEvent::Started { name } => {
            tracing::info!(device = %name, "stream sound: line input opened");
        }
        LineInputEvent::Lost => tracing::warn!("stream sound: the line input's device was lost"),
        LineInputEvent::Failed(error) => {
            tracing::warn!(%error, "stream sound: the line input could not be opened");
        }
    }
}

/// How many sound files `ApiRequest::PrefetchSounds` downloads at once: the prefetch is for
/// later, and the pictures and the sounds played now should not wait behind it.
const PREFETCHES_AT_ONCE: usize = 2;

/// Sound files made ready for `PlayClip`, by clip key, until the engine takes them; the
/// files downloaded before (`SoundCache`, on disk across runs), which a first play then does
/// not wait for; and the downloads under way, one per file, which a play joins and starts
/// playing while the rest arrives (the bytes go to the cache as they come, kept once whole).
#[derive(Clone)]
pub(crate) struct Media {
    engine: Arc<AudioEngine>,
    /// Whole (kept) or arriving.
    ready: Arc<Mutex<HashMap<String, Arc<SoundDownload>>>>,
    sounds: Arc<Mutex<SoundCache>>,
    /// The downloads under way: a play whose file is being prefetched joins its download
    /// instead of starting another.
    downloads: Arc<Mutex<HashMap<String, Arc<SoundDownload>>>>,
    prefetches: Arc<tokio::sync::Semaphore>,
}

impl Media {
    /// Keeps the downloaded files in `cache` from now on (memory only until called).
    pub(crate) fn keep_sounds_in(&self, cache: SoundCache) {
        *self.sounds.lock().unwrap_or_else(PoisonError::into_inner) = cache;
    }

    fn sounds(&self) -> SoundCache {
        self.sounds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Makes the clip of `key` ready for the `PlayClip` that follows: the engine still has
    /// it decoded, or its file is kept, or its download (one under way, or started now with
    /// `download`) has begun to arrive; the play then starts while the rest arrives. `Err`
    /// with why the download failed before any of the file arrived.
    pub(crate) async fn fetch_clip<F, Fut>(&self, key: &str, download: F) -> Result<(), String>
    where
        F: FnOnce(DownloadWriter) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        if self.engine.has_clip(key) {
            return Ok(());
        }
        let started = Instant::now();
        let (file, downloading) = self.file(key, download).await;
        let arrived = file.arrived(1).await?;
        tracing::debug!(
            downloading,
            arrived,
            took_ms = started.elapsed().as_millis(),
            "soundboard: a sound's file is {}",
            if downloading { "arriving" } else { "ready" }
        );
        self.lock().insert(key.to_owned(), file);
        Ok(())
    }

    /// Downloads the file of `key` into the cache unless it is kept, a few at a time. A
    /// failure is left for the play to try again.
    pub(crate) async fn prefetch<F, Fut>(&self, key: &str, download: F)
    where
        F: FnOnce(DownloadWriter) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let Ok(_permit) = self.prefetches.acquire().await else {
            return;
        };
        if self.engine.has_clip(key) {
            return;
        }
        let (file, _) = self.file(key, download).await;
        if let Err(error) = file.finished().await {
            tracing::debug!(%error, "soundboard: a sound could not be fetched ahead");
        }
    }

    /// The file of `key`: its download under way, the kept file, or a new download that
    /// `download` carries out on a task of its own (it goes on whoever stops waiting for
    /// it); and whether it is a download.
    async fn file<F, Fut>(&self, key: &str, download: F) -> (Arc<SoundDownload>, bool)
    where
        F: FnOnce(DownloadWriter) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        if let Some(running) = self.lock_downloads().get(key) {
            return (Arc::clone(running), true);
        }
        let cache = self.sounds();
        let kept = {
            let cache = cache.clone();
            let key = key.to_owned();
            tokio::task::spawn_blocking(move || cache.get(&key))
                .await
                .ok()
                .flatten()
        };
        if let Some(bytes) = kept {
            return (SoundDownload::whole(bytes), false);
        }
        let mut downloads = self.lock_downloads();
        if let Some(running) = downloads.get(key) {
            return (Arc::clone(running), true);
        }
        // A download that ended between the look above and now kept its file in memory.
        if let Some(bytes) = cache.get_in_memory(key) {
            return (SoundDownload::whole(bytes), false);
        }
        let (file, writer) = cache.download(key);
        downloads.insert(key.to_owned(), Arc::clone(&file));
        drop(downloads);
        let running = download(writer);
        let downloads = Arc::clone(&self.downloads);
        let (key, done) = (key.to_owned(), Arc::clone(&file));
        tokio::spawn(async move {
            running.await;
            let mut downloads = downloads.lock().unwrap_or_else(PoisonError::into_inner);
            if downloads
                .get(&key)
                .is_some_and(|running| Arc::ptr_eq(running, &done))
            {
                downloads.remove(&key);
            }
        });
        (file, true)
    }

    fn take(&self, key: &str) -> Option<Arc<SoundDownload>> {
        self.lock().remove(key)
    }

    fn clear(&self) {
        self.lock().clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<SoundDownload>>> {
        self.ready.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_downloads(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<SoundDownload>>> {
        self.downloads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Downloads the sound file at `url` into `writer`, a chunk at a time as it arrives (each
/// written to the cache's temporary file off the executor). A failure, or a body cut short,
/// fails the download: nothing is kept.
pub(crate) async fn download_sound(client: ApiClient, url: String, mut writer: DownloadWriter) {
    let mut body = match client.open_media(&url).await {
        Ok(body) => body,
        Err(error) => return writer.fail(error.to_string()),
    };
    loop {
        match body.chunk().await {
            Ok(Some(chunk)) => {
                let pushed = tokio::task::spawn_blocking(move || {
                    let pushed = writer.push(&chunk);
                    (writer, pushed)
                })
                .await;
                writer = match pushed {
                    Ok((writer, Ok(()))) => writer,
                    // Failed already (too large), or the runtime is stopping: the writer
                    // is gone either way.
                    Ok((_, Err(_))) | Err(_) => return,
                };
            }
            Ok(None) => {
                let _ = tokio::task::spawn_blocking(move || writer.finish()).await;
                return;
            }
            Err(error) => return writer.fail(error.to_string()),
        }
    }
}

/// A sound file as FFmpeg reads it (`flaxative_media_playback::decode_clip`): its length
/// unknown while it arrives, so that the demuxer reads it in order.
struct ArrivingSource(Arc<SoundDownload>);

impl flaxative_media_playback::ByteSource for ArrivingSource {
    fn len(&self) -> Option<u64> {
        self.0.whole_len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read_at(offset, buf)
    }
}

/// Plays the sound of `file` under `ticket`, decoding it while it arrives (or a kept Ogg
/// Opus file, which only FFmpeg decodes): it starts once [`flaxative_audio::STREAM_START`] of
/// it is decoded, and is kept decoded under `key` once the whole file was. The format is told
/// by the file's first bytes: Ogg Opus goes to FFmpeg, anything else to the engine's own
/// decoder. Blocking: on a thread of its own.
fn play_arriving(
    engine: &AudioEngine,
    ticket: flaxative_audio::ClipTicket,
    key: &str,
    file: &Arc<SoundDownload>,
    gain: f32,
) {
    let started = Instant::now();
    let mut head = vec![0u8; clip::SNIFF_BYTES];
    let mut sniffed = 0;
    while sniffed < head.len() {
        match file.read_at(sniffed as u64, &mut head[sniffed..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => sniffed += n,
        }
    }
    let opus = clip::is_ogg_opus(&head[..sniffed]);
    let mut stream = engine.stream_reserved(ticket, key, gain);
    let mut first_audio = None;
    let decoded = {
        let mut out = |samples: &[i16]| {
            first_audio.get_or_insert_with(|| started.elapsed());
            stream.push(samples);
        };
        if opus {
            flaxative_media_playback::decode_clip(
                Arc::new(ArrivingSource(Arc::clone(file))),
                clip::MAX_CLIP_DURATION,
                &mut out,
            )
            .map_err(|error| error.to_string())
        } else {
            clip::decode_stream(file.reader(), &mut out).map_err(|error| error.to_string())
        }
    };
    let arrived_whole = matches!(file.outcome(), Some(Ok(_)));
    tracing::debug!(
        opus,
        bytes = file.received(),
        first_audio_ms = first_audio.map(|took| took.as_millis()),
        decoded_ms = stream.decoded().as_millis(),
        took_ms = started.elapsed().as_millis(),
        "soundboard: a sound was decoded as its file arrived"
    );
    match decoded {
        Ok(()) if arrived_whole => stream.finish(),
        Ok(()) => stream.end(),
        Err(error) => {
            tracing::warn!(%error, "a sound could not be played to its end");
            stream.end();
        }
    }
}

/// Passes the engine's events on until the engine stops.
fn forward_events(events: &mpsc::Receiver<EngineEvent>, sink: &Sink) {
    let mut throttle = LevelThrottle::default();
    loop {
        match events.recv_timeout(LEVEL_INTERVAL / 2) {
            Ok(EngineEvent::DeviceOpened {
                input,
                name,
                sample_rate,
                channels,
                took,
            }) => {
                tracing::info!(
                    since_join_ms = flaxative_voice::trace::ms(),
                    device = %name,
                    sample_rate,
                    channels,
                    took_ms = took.as_millis(),
                    "voice: audio {} opened",
                    if input { "input" } else { "output" }
                );
            }
            Ok(EngineEvent::StreamOutput { change, name }) => log_stream_output(change, &name),
            Ok(event) => {
                if let EngineEvent::Denoise(status) = &event {
                    log_denoise(status);
                }
                if let EngineEvent::LineInput(line) = &event {
                    log_line_input(line);
                }
                if let Some(event) =
                    audio_event(event).and_then(|event| throttle.offer(event, Instant::now()))
                {
                    sink(CoreEvent::Audio(event));
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        for event in throttle.due(Instant::now()) {
            sink(CoreEvent::Audio(event));
        }
    }
}

/// Holds level reports back so that each kind reaches the store at most once per
/// [`LEVEL_INTERVAL`]; a report that has to wait is replaced by a newer one. Everything else
/// passes at once.
#[derive(Debug, Default)]
pub(crate) struct LevelThrottle {
    local: Slot,
    remote: Slot,
}

#[derive(Debug, Default)]
struct Slot {
    sent: Option<Instant>,
    pending: Option<AudioEvent>,
}

impl Slot {
    fn offer(&mut self, event: AudioEvent, now: Instant) -> Option<AudioEvent> {
        if self.is_due(now) {
            self.sent = Some(now);
            self.pending = None;
            Some(event)
        } else {
            self.pending = Some(event);
            None
        }
    }

    fn due(&mut self, now: Instant) -> Option<AudioEvent> {
        if self.pending.is_some() && self.is_due(now) {
            self.sent = Some(now);
            self.pending.take()
        } else {
            None
        }
    }

    fn is_due(&self, now: Instant) -> bool {
        self.sent
            .is_none_or(|sent| now.saturating_duration_since(sent) >= LEVEL_INTERVAL)
    }
}

impl LevelThrottle {
    /// The event to send now, if any.
    pub(crate) fn offer(&mut self, event: AudioEvent, now: Instant) -> Option<AudioEvent> {
        match event {
            AudioEvent::LocalLevel { .. } => self.local.offer(event, now),
            AudioEvent::RemoteLevels(_) => self.remote.offer(event, now),
            other => Some(other),
        }
    }

    /// Held-back reports whose time has come.
    pub(crate) fn due(&mut self, now: Instant) -> Vec<AudioEvent> {
        [self.local.due(now), self.remote.due(now)]
            .into_iter()
            .flatten()
            .collect()
    }
}

/// Advances a virtual host's clock in real time, so that its devices run as real ones would.
struct NullPacer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl NullPacer {
    /// Longest step: a stalled thread does not make the devices catch up by seconds.
    const MAX_STEP: Duration = Duration::from_millis(100);

    fn start(control: NullControl) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("fluxer-null-audio".to_owned())
                .spawn(move || {
                    let mut last = Instant::now();
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(5));
                        let now = Instant::now();
                        control.advance(now.duration_since(last).min(Self::MAX_STEP));
                        last = now;
                    }
                })
                .map_err(|error| tracing::error!(%error, "cannot start the virtual audio clock"))
                .ok()
        };
        Self { stop, thread }
    }
}

impl Drop for NullPacer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The engine's name for a device: `None` follows the system's default.
fn device(id: &DeviceId) -> Option<&str> {
    (!id.is_system_default()).then_some(id.0.as_str())
}

/// Where the engine plays every sound but the voices (#933, #1000: watched streams, chimes,
/// the soundboard, media): `None` with the voices.
fn stream_output(id: Option<&DeviceId>) -> StreamOutput {
    match id {
        None => StreamOutput::SameAsOutput,
        Some(id) => StreamOutput::Device(device(id).map(str::to_owned)),
    }
}

/// One line for the log when the sounds' own loudspeaker (every sound but the voices) opens,
/// closes or falls back to the output device (#933, #1000, beside the #931 audio
/// diagnostics): the device's name only.
pub(crate) fn log_stream_output(change: StreamOutputChange, name: &str) {
    let since_join_ms = flaxative_voice::trace::ms();
    match change {
        StreamOutputChange::Opened => tracing::info!(
            since_join_ms,
            device = %name,
            "voice: sounds and streams output opened"
        ),
        StreamOutputChange::Closed => tracing::info!(
            since_join_ms,
            device = %name,
            "voice: sounds and streams output closed"
        ),
        StreamOutputChange::Lost => tracing::warn!(
            since_join_ms,
            device = %name,
            "voice: sounds and streams output lost; sounds and streams play on the output device"
        ),
        StreamOutputChange::OpenFailed => tracing::warn!(
            since_join_ms,
            device = %name,
            "voice: sounds and streams output could not be opened; sounds and streams play on the output device"
        ),
    }
}

/// The microphone chain of a capture configuration. Automatic gain is not in `flaxative-audio`
/// (Voice spec §12 Q3): it is the [`capture_processor`] in front of the chain. Echo
/// cancellation is left out (#90).
pub(crate) fn chain_config(config: CaptureConfig) -> ChainConfig {
    ChainConfig {
        denoise: match config.denoise {
            Denoise::Rnnoise => Denoiser::Rnnoise,
            Denoise::DeepFilter => Denoiser::DeepFilter,
            Denoise::None => Denoiser::None,
        },
        gate: config.gate.map(|threshold| GateConfig {
            mode: match threshold {
                GateThreshold::Auto => GateMode::Auto,
                GateThreshold::Manual { threshold_rms } => GateMode::Manual { threshold_rms },
            },
            ..GateConfig::default()
        }),
        input_volume_percent: config.input_volume_percent,
        stereo: config.stereo,
    }
}

/// The WebRTC audio processing of a capture configuration: what the original asks
/// `getUserMedia` for (`autoGainControl`), which Chromium runs on the microphone before the
/// original's own graph, with its high-pass filter. `None` without automatic gain. Echo
/// cancellation needs the played signal as well and is not wired yet (#90); noise
/// suppression is the chain's RNNoise, as in the original (`browserNoiseSuppression` is off
/// with it).
pub(crate) fn processing_config(config: CaptureConfig) -> Option<ApmConfig> {
    config.auto_gain.then_some(ApmConfig {
        auto_gain: true,
        high_pass_filter: true,
        ..ApmConfig::default()
    })
}

/// A capture processor running WebRTC's audio processing module.
#[derive(Debug)]
struct Processing(Apm);

impl CaptureProcessor for Processing {
    fn process(&mut self, samples: &mut [i16], channels: u8) {
        // The module takes 10 ms in one or two channels; another frame passes unchanged.
        let _ = self.0.process_capture(samples, channels);
    }
}

/// The engine's capture processor for a processing configuration.
pub(crate) fn capture_processor(config: Option<ApmConfig>) -> Option<Box<dyn CaptureProcessor>> {
    config.map(|config| Box::new(Processing(Apm::new(config))) as Box<dyn CaptureProcessor>)
}

/// The mixer's source: a stream's sound is a source of its own, apart from the same
/// participant's microphone.
fn source_id(source: PlaybackSource) -> SourceId {
    match source {
        PlaybackSource::Participant(identity) => SourceId::Remote(identity),
        PlaybackSource::Clip(tag) => SourceId::Clip(tag.0),
        PlaybackSource::Stream(identity) => SourceId::Stream(identity),
        // Nothing plays attachments before Text chat 16 and 21 wire them; a clip of its own
        // in the meantime, keyed by the URL.
        PlaybackSource::Attachment(url) => SourceId::Clip(attachment_clip_tag(&url)),
    }
}

/// A clip tag for an attachment URL.
fn attachment_clip_tag(url: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    hasher.finish()
}

/// The engine's sound for a chime.
fn engine_chime(chime: Chime) -> EngineChime {
    match chime {
        Chime::UserJoin => EngineChime::UserJoin,
        Chime::UserLeave => EngineChime::UserLeave,
        Chime::UserMove => EngineChime::UserMove,
        Chime::Mute => EngineChime::Mute,
        Chime::Unmute => EngineChime::Unmute,
        Chime::Deafen => EngineChime::Deafen,
        Chime::Undeafen => EngineChime::Undeafen,
        Chime::VoiceDisconnect => EngineChime::VoiceDisconnect,
        Chime::ViewerJoin => EngineChime::ViewerJoin,
        Chime::ViewerLeave => EngineChime::ViewerLeave,
        Chime::IncomingCall => EngineChime::IncomingCall,
        Chime::ScreenShareStart => EngineChime::StreamStart,
        Chime::ScreenShareStop => EngineChime::StreamStop,
        Chime::CameraOn => EngineChime::CameraOn,
        Chime::CameraOff => EngineChime::CameraOff,
        // Others' streams play the original's own stream sounds (#1527).
        Chime::UserStreamStart => EngineChime::StreamStart,
        Chime::UserStreamStop => EngineChime::StreamStop,
    }
}

fn devices_of(devices: Devices) -> AudioDevices {
    let list = |infos: Vec<DeviceInfo>| {
        infos
            .into_iter()
            .map(|info| AudioDevice {
                id: DeviceId(info.id),
                name: info.name,
                is_default: info.is_default,
            })
            .collect()
    };
    AudioDevices {
        inputs: list(devices.inputs),
        outputs: list(devices.outputs),
    }
}

/// An engine event as the store knows it; `None` for the ones only the log takes.
pub(crate) fn audio_event(event: EngineEvent) -> Option<AudioEvent> {
    Some(match event {
        EngineEvent::Devices(devices) => AudioEvent::Devices(devices_of(devices)),
        EngineEvent::DeviceLost { input } => AudioEvent::DeviceLost { input },
        EngineEvent::LocalLevel {
            rms,
            gate_open,
            gate,
        } => AudioEvent::LocalLevel {
            rms,
            gate_open,
            gate: gate.map(|gate| flaxative_core::voice::GateLevel {
                level_rms: gate.level_rms,
                threshold_rms: gate.threshold_rms,
            }),
        },
        EngineEvent::RemoteLevels(levels) => AudioEvent::RemoteLevels(levels),
        EngineEvent::ClipFinished { tag } => AudioEvent::ClipFinished { tag: ClipTag(tag) },
        EngineEvent::Error(error) => AudioEvent::Error(error),
        EngineEvent::DeviceOpened { .. } | EngineEvent::StreamOutput { .. } => return None,
        EngineEvent::Denoise(status) => AudioEvent::Denoise(denoise_status(status)),
        EngineEvent::LineInput(LineInputEvent::Started { name }) => {
            AudioEvent::LineInputStarted { name }
        }
        EngineEvent::LineInput(LineInputEvent::Lost) => AudioEvent::LineInputLost,
        EngineEvent::LineInput(LineInputEvent::Failed(error)) => AudioEvent::LineInputFailed(error),
    })
}

/// The store's name for a backend the engine runs.
fn denoise_of(denoiser: Denoiser) -> Denoise {
    match denoiser {
        Denoiser::Rnnoise => Denoise::Rnnoise,
        Denoiser::DeepFilter => Denoise::DeepFilter,
        Denoiser::None => Denoise::None,
    }
}

/// The engine's noise suppression report as the store knows it.
fn denoise_status(status: EngineDenoise) -> DenoiseStatus {
    match status {
        EngineDenoise::Running(denoiser) => DenoiseStatus::Running(denoise_of(denoiser)),
        EngineDenoise::Starting {
            requested,
            standing_in,
        } => DenoiseStatus::Starting {
            requested: denoise_of(requested),
            standing_in: denoise_of(standing_in),
        },
        EngineDenoise::Failed {
            requested,
            standing_in,
            reason,
        } => DenoiseStatus::Failed {
            requested: denoise_of(requested),
            standing_in: denoise_of(standing_in),
            reason,
        },
    }
}

/// Logs what the microphone's noise suppression does (#868): the backend in use at INFO,
/// and at WARN why a requested one could not start or stopped, and what stands in.
pub(crate) fn log_denoise(status: &EngineDenoise) {
    match status {
        EngineDenoise::Running(denoiser) => {
            tracing::info!(
                backend = denoiser.label(),
                "voice: noise suppression: {} in use",
                denoiser.label()
            );
        }
        EngineDenoise::Starting {
            requested,
            standing_in,
        } => {
            tracing::info!(
                backend = standing_in.label(),
                requested = requested.label(),
                "voice: noise suppression: {} is loading, {} in use until it is ready",
                requested.label(),
                standing_in.label()
            );
        }
        EngineDenoise::Failed {
            requested,
            standing_in,
            reason,
        } => {
            tracing::warn!(
                backend = standing_in.label(),
                requested = requested.label(),
                %reason,
                "voice: noise suppression: {} could not start: {reason}; {} in use instead",
                requested.label(),
                standing_in.label()
            );
        }
    }
}

/// `--check-noise-suppression` (#868): DeepFilterNet through the capture chain as a call
/// runs it, on a test signal of white noise, with no sound device. `Ok` says how long it
/// took to start, how long its first frame and the frames on average took, how many were
/// late and how far it lowered the noise; `Err` says why it could not start or stopped.
///
/// One late frame does not fail it (#910): the chain sends it on unprocessed and
/// DeepFilterNet carries on, so the check fails only when the chain gives DeepFilterNet up
/// (sustained slowness, a thread that stops answering, a failure), and the noise is
/// measured on the frames DeepFilterNet processed.
///
/// # Errors
///
/// The report of a DeepFilterNet that did not start or did not run.
pub fn check_noise_suppression() -> Result<String, String> {
    const FRAMES: usize = 300;
    let started = Instant::now();
    let mut chain = CaptureChain::new(ChainConfig {
        denoise: Denoiser::DeepFilter,
        gate: None,
        input_volume_percent: 100.0,
        stereo: false,
    });
    let mut seed = 0x5eed_u64;
    let mut noise = move || -> Vec<i16> {
        (0..FRAME_LEN)
            .map(|_| {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                // Uniform in ±0.035 of full scale (RMS 0.02).
                ((seed >> 48) as i16) / 28
            })
            .collect()
    };
    // Wait for DeepFilterNet to load (RNNoise stands in meanwhile).
    let deadline = started + Duration::from_secs(60);
    loop {
        chain.process(&mut Frame::mono(noise()));
        match chain.take_denoise_status() {
            Some(EngineDenoise::Running(Denoiser::DeepFilter)) => break,
            Some(EngineDenoise::Failed { reason, .. }) => {
                return Err(format!(
                    "noise suppression: DeepFilterNet could not start: {reason}"
                ));
            }
            _ if Instant::now() > deadline => {
                return Err("noise suppression: DeepFilterNet did not start within 60 s".to_owned());
            }
            _ => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    let load = started.elapsed();
    let (mut before, mut after, mut measured) = (0.0_f64, 0.0_f64, 0_usize);
    let mut first = Duration::ZERO;
    let late_at_start = chain.denoise_late_frames();
    let ran = Instant::now();
    for index in 0..FRAMES {
        let input = Frame::mono(noise());
        let mut frame = input.clone();
        let late = chain.denoise_late_frames();
        let frame_started = Instant::now();
        chain.process(&mut frame);
        if index == 0 {
            first = frame_started.elapsed();
        }
        if let Some(EngineDenoise::Failed { reason, .. }) = chain.take_denoise_status() {
            return Err(format!(
                "noise suppression: DeepFilterNet stopped after {index} frames: {reason}"
            ));
        }
        // A late frame went out unprocessed: it says nothing about the filter.
        if index >= FRAMES / 3 && chain.denoise_late_frames() == late {
            before += f64::from(input.rms()).powi(2);
            after += f64::from(frame.rms()).powi(2);
            measured += 1;
        }
    }
    let per_frame = ran.elapsed() / FRAMES as u32;
    let late = chain.denoise_late_frames() - late_at_start;
    if measured == 0 {
        return Err(format!(
            "noise suppression: DeepFilterNet ran but none of the last {} frames came back in time",
            FRAMES - FRAMES / 3
        ));
    }
    let lowered_db = 10.0 * (before / after.max(1e-12)).log10();
    if lowered_db < 6.0 {
        return Err(format!(
            "noise suppression: DeepFilterNet ran but lowered white noise by only {lowered_db:.1} dB"
        ));
    }
    Ok(format!(
        "noise suppression: DeepFilterNet ok: started in {} ms, first frame {first:?}, {per_frame:?} per 10 ms frame, {late} of {FRAMES} frames late, white noise lowered by {lowered_db:.1} dB",
        load.as_millis()
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use flaxative_audio::{CaptureChain, FRAME_LEN, Frame};

    use super::*;

    fn local(rms: f32) -> AudioEvent {
        AudioEvent::LocalLevel {
            rms,
            gate_open: true,
            gate: None,
        }
    }

    #[test]
    fn levels_are_throttled_to_20_hz_and_coalesced() {
        let mut throttle = LevelThrottle::default();
        let start = Instant::now();
        assert_eq!(throttle.offer(local(0.1), start), Some(local(0.1)));
        let soon = start + Duration::from_millis(10);
        assert_eq!(throttle.offer(local(0.2), soon), None);
        assert_eq!(throttle.offer(local(0.3), soon), None, "held back");
        // Remote levels have their own pace.
        let remote = AudioEvent::RemoteLevels(vec![("a".to_owned(), 0.5)]);
        assert_eq!(throttle.offer(remote.clone(), soon), Some(remote));
        assert!(throttle.due(start + Duration::from_millis(40)).is_empty());
        assert_eq!(
            throttle.due(start + LEVEL_INTERVAL),
            vec![local(0.3)],
            "only the newest of the held-back reports"
        );
        assert!(throttle.due(start + Duration::from_millis(200)).is_empty());
    }

    #[test]
    fn other_events_are_never_held_back() {
        let mut throttle = LevelThrottle::default();
        let now = Instant::now();
        throttle.offer(local(0.1), now);
        let finished = AudioEvent::ClipFinished { tag: ClipTag(3) };
        assert_eq!(throttle.offer(finished.clone(), now), Some(finished));
        let lost = AudioEvent::DeviceLost { input: true };
        assert_eq!(throttle.offer(lost.clone(), now), Some(lost));
    }

    /// `seconds` of a speech-like signal at 48 kHz whose voiced parts have an RMS of
    /// `level_dbfs`: a glottal pulse train gliding around 120 Hz through the three formants
    /// of a vowel that changes every syllable, in 220 ms syllables with short pauses between
    /// them and a longer one after every fourth, over a faint noise floor (−75 dBFS).
    pub(crate) fn speech_like(seconds: f32, level_dbfs: f32) -> Vec<f32> {
        const RATE: f32 = 48_000.0;
        const VOWELS: [[f32; 3]; 5] = [
            [730.0, 1090.0, 2440.0],
            [270.0, 2290.0, 3010.0],
            [300.0, 870.0, 2240.0],
            [530.0, 1840.0, 2480.0],
            [570.0, 840.0, 2410.0],
        ];
        let len = (seconds * RATE) as usize;
        let mut noise_state: u64 = 0x2545_f491_4f6c_dd1d;
        let mut noise = move || {
            noise_state = noise_state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (noise_state >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        };
        let (mut phase, mut tilt) = (0.0_f32, 0.0_f32);
        let mut formants = [[0.0_f32; 2]; 3];
        let mut voiced = Vec::with_capacity(len);
        let mut envelope = Vec::with_capacity(len);
        for n in 0..len {
            let t = n as f32 / RATE;
            // Syllables of 300 ms, the fourth of each phrase followed by 400 ms more silence.
            let phrase = t % 1.6;
            let syllable = (phrase / 0.3) as usize;
            let within = phrase - syllable as f32 * 0.3;
            let gain = if syllable < 4 && within < 0.22 {
                (std::f32::consts::PI * within / 0.22).sin().powf(0.5)
            } else {
                0.0
            };
            let pitch =
                120.0 + 20.0 * (std::f32::consts::TAU * 0.7 * t).sin() + 8.0 * syllable as f32;
            phase += pitch / RATE;
            let pulse = if phase >= 1.0 {
                phase -= 1.0;
                1.0
            } else {
                0.0
            };
            // Spectral tilt of the glottal source, then the three formants in cascade.
            tilt = 0.97 * tilt + pulse;
            let vowel = VOWELS[((t / 1.6) as usize * 4 + syllable) % VOWELS.len()];
            let mut x = tilt + 0.05 * noise();
            for (state, (&freq, bandwidth)) in formants
                .iter_mut()
                .zip(vowel.iter().zip([80.0_f32, 100.0, 120.0]))
            {
                let r = (-std::f32::consts::PI * bandwidth / RATE).exp();
                let a1 = 2.0 * r * (std::f32::consts::TAU * freq / RATE).cos();
                let a2 = -r * r;
                let y = (1.0 - a1 - a2) * x + a1 * state[0] + a2 * state[1];
                state[1] = state[0];
                state[0] = y;
                x = y;
            }
            voiced.push(x);
            envelope.push(gain);
        }
        let speech: Vec<f32> = voiced.iter().zip(&envelope).map(|(x, g)| x * g).collect();
        let active: Vec<f32> = speech
            .iter()
            .zip(&envelope)
            .filter(|&(_, &g)| g > 0.0)
            .map(|(&x, _)| x)
            .collect();
        let rms = (active.iter().map(|x| x * x).sum::<f32>() / active.len() as f32).sqrt();
        let scale = 10f32.powf(level_dbfs / 20.0) / rms;
        let floor = 10f32.powf(-75.0 / 20.0) * 3f32.sqrt();
        speech.iter().map(|x| x * scale + floor * noise()).collect()
    }

    /// RMS in dBFS of the 10 ms frames of `output` whose `input` frame is speech (within
    /// 30 dB of the loudest), from `from` seconds on.
    fn speech_level(input: &[i16], output: &[i16], from: f32) -> f64 {
        let energy = |frame: &[i16]| {
            frame
                .iter()
                .map(|&s| (f64::from(s) / 32_768.0).powi(2))
                .sum::<f64>()
                / frame.len() as f64
        };
        let frames: Vec<f64> = input
            .as_chunks::<FRAME_LEN>()
            .0
            .iter()
            .map(|frame| energy(frame))
            .collect();
        let loudest = frames.iter().copied().fold(0.0, f64::max);
        let first = (f64::from(from) * 100.0) as usize;
        let (mut sum, mut count) = (0.0, 0.0);
        for (index, frame) in output
            .as_chunks::<FRAME_LEN>()
            .0
            .iter()
            .enumerate()
            .skip(first)
        {
            if frames[index] >= loudest * 1e-3 {
                sum += energy(frame);
                count += 1.0;
            }
        }
        10.0 * (sum / count).log10()
    }

    /// Issue #587: with the default settings a microphone at a typical level (speech at −30
    /// and −40 dBFS RMS) leaves the chain at the level Chromium's gain control gives the
    /// original's microphone track (about −18 to −23 dBFS), never at full scale. Without
    /// the processor in front of the chain it stayed where it came in.
    #[test]
    fn default_capture_levels_quiet_speech_like_the_original() {
        for input_dbfs in [-30.0, -40.0] {
            let input: Vec<i16> = speech_like(24.0, input_dbfs)
                .into_iter()
                .map(|x| (x * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16)
                .collect();
            let config = CaptureConfig::default();
            let mut chain = CaptureChain::new(chain_config(config));
            chain.set_processor(capture_processor(processing_config(config)));
            let mut output = Vec::with_capacity(input.len());
            for samples in input.as_chunks::<FRAME_LEN>().0 {
                let mut frame = Frame::mono(samples.to_vec());
                chain.process(&mut frame);
                output.extend(frame.samples);
            }
            let input_level = speech_level(&input, &input, 0.0);
            let settled = speech_level(&input, &output, 12.0);
            let peak = output.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            eprintln!(
                "capture: speech at {input_level:.1} dBFS -> {settled:.1} dBFS after 12 s, peak {:.1} dBFS",
                20.0 * (f64::from(peak) / 32_768.0).log10()
            );
            assert!(
                (-25.0..=-18.0).contains(&settled),
                "speech at {input_level:.1} dBFS left the chain at {settled:.1} dBFS"
            );
            assert!(peak < 32_767, "the output reached full scale");
        }
    }

    #[test]
    fn processing_follows_automatic_gain() {
        let on = processing_config(CaptureConfig::default()).expect("gain control by default");
        assert!(on.auto_gain && on.high_pass_filter);
        assert!(!on.echo_cancellation && !on.noise_suppression);
        let off = CaptureConfig {
            auto_gain: false,
            ..CaptureConfig::default()
        };
        assert_eq!(processing_config(off), None);
        assert!(capture_processor(None).is_none());
    }

    /// #868: the log says which noise suppression runs (INFO) and why a requested one
    /// could not start (WARN).
    #[test]
    fn noise_suppression_status_is_logged() {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::clone(&buffer);
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || LogLines(Arc::clone(&writer)))
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            log_denoise(&EngineDenoise::Running(Denoiser::DeepFilter));
            log_denoise(&EngineDenoise::Failed {
                requested: Denoiser::DeepFilter,
                standing_in: Denoiser::Rnnoise,
                reason: "its model could not be read (unexpected end of file)".to_owned(),
            });
        });
        let log = String::from_utf8(buffer.lock().expect("log").clone()).expect("utf-8");
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 2, "{log}");
        assert!(
            lines[0].contains(" INFO ")
                && lines[0].contains("voice: noise suppression: DeepFilterNet in use"),
            "{}",
            lines[0]
        );
        assert!(
            lines[1].contains(" WARN ")
                && lines[1].contains(
                    "voice: noise suppression: DeepFilterNet could not start: its model could \
                     not be read (unexpected end of file); RNNoise in use instead"
                ),
            "{}",
            lines[1]
        );
        // And the store hears of it, for the settings page.
        assert_eq!(
            audio_event(EngineEvent::Denoise(EngineDenoise::Failed {
                requested: Denoiser::DeepFilter,
                standing_in: Denoiser::Rnnoise,
                reason: "why".to_owned(),
            })),
            Some(AudioEvent::Denoise(DenoiseStatus::Failed {
                requested: Denoise::DeepFilter,
                standing_in: Denoise::Rnnoise,
                reason: "why".to_owned(),
            }))
        );
    }

    struct LogLines(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for LogLines {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("log").extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// #868: DeepFilterNet starts and lowers noise through the chain, as
    /// `--check-noise-suppression` runs it in the packaged binary.
    #[test]
    fn deep_filter_check_passes() {
        let report = check_noise_suppression().expect("DeepFilterNet runs");
        assert!(
            report.starts_with("noise suppression: DeepFilterNet ok"),
            "{report}"
        );
    }

    /// Charles, 2026-11-27: the mic test's threshold mark. From the settings to the meter:
    /// the capture configuration of a hand-set threshold through the engine's chain (on the
    /// null host), its level reports into the store's shape, the meter's model. A tone just
    /// below the threshold fills the meter short of the mark, muted, and is not played back;
    /// just above, past the mark in the brand colour.
    #[test]
    fn mic_test_meter_crosses_its_mark_where_the_gate_opens() {
        use flaxative_audio::NullHost;
        use flaxative_core::machine::MachineVoice;
        use flaxative_core::voice::{
            InputLevel, TransmitMode, VoiceProcessingMode, gate_threshold_rms,
        };
        use flaxative_ui::screens::settings::voice_video::mic_test;

        let mut machine = MachineVoice::default();
        machine.settings.processing_mode = VoiceProcessingMode::Custom;
        machine.settings.transmit_mode = TransmitMode::VoiceActivity;
        machine.settings.vad_auto_sensitivity = false;
        machine.settings.vad_threshold = 40;
        machine.mic_test = true;
        let threshold = gate_threshold_rms(40);
        let config = CaptureConfig {
            denoise: Denoise::None,
            gate: flaxative_core::voice::gate_threshold(&machine.settings),
            ..CaptureConfig::default()
        };
        assert_eq!(
            config.gate,
            Some(GateThreshold::Manual {
                threshold_rms: threshold
            })
        );

        let (host, control) = NullHost::new();
        let (tx, events) = mpsc::channel();
        let engine = AudioEngine::start(Arc::new(host), tx);
        engine.set_chain_config(chain_config(config));
        engine.start_mic_test();
        engine.sync();
        for (factor, open) in [(0.97, false), (1.03, true)] {
            // 800 Hz: two periods in each 2.5 ms block the gate measures.
            control.set_tone(Some((800.0, threshold * factor * 2f32.sqrt())));
            for _ in 0..30 {
                control.advance(Duration::from_millis(10));
                engine.sync();
            }
            let last = events
                .try_iter()
                .filter_map(audio_event)
                .filter_map(|event| match event {
                    AudioEvent::LocalLevel {
                        rms,
                        gate_open,
                        gate,
                    } => Some(InputLevel {
                        rms,
                        gate_open,
                        gate,
                    }),
                    _ => None,
                })
                .last()
                .expect("level reports");
            machine.input_level = Some(last);
            let meter = mic_test::model(&machine);
            let mark = meter.threshold.expect("a mark");
            assert_eq!(mark, mic_test::meter_position(threshold));
            assert_eq!(meter.gate_open, open, "{factor}: {last:?}");
            if open {
                assert!(meter.level > mark, "{factor}: {} vs {mark}", meter.level);
            } else {
                assert!(
                    meter.level < mark && meter.level > 0,
                    "{factor}: {} vs {mark}",
                    meter.level
                );
            }
            let played = control.take_output();
            let tail = &played[played.len() / 2..];
            assert_eq!(
                flaxative_audio::level::rms(tail) > threshold / 2.0,
                open,
                "{factor}: the loop plays only above the threshold"
            );
        }
    }

    #[test]
    fn capture_config_maps_onto_the_chain() {
        let config = CaptureConfig {
            denoise: Denoise::None,
            gate: Some(GateThreshold::Manual {
                threshold_rms: 0.01,
            }),
            input_volume_percent: 150.0,
            stereo: false,
            ..CaptureConfig::default()
        };
        let chain = chain_config(config);
        assert_eq!(chain.denoise, Denoiser::None);
        let deep = CaptureConfig {
            denoise: Denoise::DeepFilter,
            ..CaptureConfig::default()
        };
        assert_eq!(chain_config(deep).denoise, Denoiser::DeepFilter);
        assert_eq!(
            chain.gate.map(|gate| gate.mode),
            Some(GateMode::Manual {
                threshold_rms: 0.01
            })
        );
        assert!((chain.input_volume_percent - 150.0).abs() < f32::EPSILON);
        assert_eq!(
            chain_config(CaptureConfig::default()),
            ChainConfig::default()
        );
    }

    #[test]
    fn streams_are_mixed_apart_from_microphones_and_every_chime_has_a_sound() {
        assert_eq!(
            source_id(PlaybackSource::Stream("a".to_owned())),
            SourceId::Stream("a".to_owned())
        );
        assert_eq!(
            source_id(PlaybackSource::Participant("a".to_owned())),
            SourceId::Remote("a".to_owned())
        );
        assert_eq!(engine_chime(Chime::ScreenShareStart).name(), "stream-start");
        assert_eq!(engine_chime(Chime::ScreenShareStop).name(), "stream-stop");
        // The camera's sounds (Camera plan, Task 12).
        assert_eq!(engine_chime(Chime::CameraOn).name(), "camera-on");
        assert_eq!(engine_chime(Chime::CameraOff).name(), "camera-off");
        assert_eq!(engine_chime(Chime::UserStreamStart).name(), "stream-start");
        assert_eq!(engine_chime(Chime::UserStreamStop).name(), "stream-stop");
    }

    #[test]
    fn the_default_device_is_the_engines_none() {
        assert_eq!(device(&DeviceId::system_default()), None);
        assert_eq!(device(&DeviceId("alsa:hw0".to_owned())), Some("alsa:hw0"));
    }

    /// #933: "Same as output device" is the engine's one loudspeaker; a chosen device, the
    /// system default included, a second one.
    #[test]
    fn the_stream_output_device_maps_onto_the_engine() {
        assert_eq!(stream_output(None), StreamOutput::SameAsOutput);
        assert_eq!(
            stream_output(Some(&DeviceId::system_default())),
            StreamOutput::Device(None)
        );
        assert_eq!(
            stream_output(Some(&DeviceId("pipewire:hdmi".to_owned()))),
            StreamOutput::Device(Some("pipewire:hdmi".to_owned()))
        );
    }

    /// #933, #1000: one line each time the sounds' loudspeaker opens, closes or falls
    /// back, with the device's name and nothing else of it.
    #[test]
    fn the_stream_output_is_logged() {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::clone(&buffer);
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || LogLines(Arc::clone(&writer)))
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            log_stream_output(StreamOutputChange::Opened, "USB DAC");
            log_stream_output(StreamOutputChange::Lost, "USB DAC");
            log_stream_output(StreamOutputChange::OpenFailed, "pipewire:usb-dac");
            log_stream_output(StreamOutputChange::Closed, "USB DAC");
        });
        let log = String::from_utf8(buffer.lock().expect("log").clone()).expect("utf-8");
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 4, "{log}");
        assert!(
            lines[0].contains(" INFO ") && lines[0].contains("sounds and streams output opened")
        );
        assert!(lines[1].contains(" WARN ") && lines[1].contains("play on the output device"));
        assert!(lines[2].contains(" WARN ") && lines[2].contains("could not be opened"));
        assert!(
            lines[3].contains(" INFO ") && lines[3].contains("sounds and streams output closed")
        );
        assert!(lines.iter().all(|line| line.contains("device=")), "{log}");
        assert_eq!(
            audio_event(EngineEvent::StreamOutput {
                change: StreamOutputChange::Opened,
                name: "USB DAC".to_owned(),
            }),
            None,
            "for the log only"
        );
    }
}

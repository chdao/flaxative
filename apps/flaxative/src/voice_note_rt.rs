//! Voice messages (sub-project 15): carries out `Effect::VoiceNote` (voice messages spec
//! §7.1, §7.2, §8, §9.2).
//!
//! ```text
//! Open ─▶ AudioEngine::start_recording ─▶ tap thread: to mono ─▶ spool (0600, random id)
//!                                                    └─▶ the 60 ms amplitude ─▶ Meter
//! Close ─▶ stop the tap, finish (keep) or delete the spool ─▶ Stopped { total }
//! Outline ─▶ SpoolReader::peaks ─▶ Stopped { peaks }
//! Encode ─▶ the range streamed from the spool: encode_voice + waveform in one pass
//!          ─▶ voice-message-<ms>.m4a ─▶ Encoded
//! Preview ─▶ the range as a mono clip in the engine ─▶ PreviewEnded
//! Discard ─▶ stop and delete (also the file of an encode the store abandoned);
//! DeleteFile ─▶ delete, only inside the folder
//! The engine ends the tap (the microphone went) ─▶ Stopped { total } of what was kept
//! ```
//!
//! The tap runs the call's microphone settings: its noise suppression, volume and stereo,
//! and its automatic gain control (#1570); never the gate.
//!
//! One process-wide [`VoiceNotes`] (one recorder app-wide, spec §5.6): commands run in order
//! on a worker thread of their own, so an encode never holds up the account's other effects.
//! Everything lives in `<cache>/voice-messages/`. The folder is emptied at start-up by the
//! instance that holds the profile; when an account logs out, the store deletes the files of
//! its failed messages and discards its recording, and a `Discard` of a session whose encode
//! already finished deletes that encode's file (the store, logged out, never takes it). Logs
//! carry durations, sizes and error kinds only: never a path, a file name, a spool id or a
//! channel.

use std::collections::VecDeque;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use flaxative_audio::voice_note::meter::{
    ANALYSER_SAMPLE_INTERVAL_MS, MODAL_WINDOW, modal_amplitude,
};
use flaxative_audio::voice_note::spool::{SpoolReader, SpoolWriter};
use flaxative_audio::voice_note::{SAMPLE_RATE, WaveformBuilder, to_mono};
use flaxative_audio::{AudioEngine, Clip};
use flaxative_core::CoreEvent;
use flaxative_core::chat::voice_note::{NoteId, VoiceNoteCommand, VoiceNoteEvent};
use flaxative_core::chat::{FileRef, FileSource};
use flaxative_media_playback::encode::{VOICE_CONTENT_TYPE, encode_voice};

/// Where the store's answers go: the account's event queue.
pub(crate) type Report = Arc<dyn Fn(CoreEvent) + Send + Sync>;

/// The folder under the cache directory.
pub(crate) const FOLDER: &str = "voice-messages";

/// The engine's clip tag of the preview: far above the soundboard's and the store's tags.
const PREVIEW_TAG: u64 = u64::MAX - 0x766e;

/// Ids of the encoded files: the top two bits set, apart from the dialogs' (counting up
/// from 1) and the text files' (top bit only).
const FILE_IDS: u64 = 0b11 << 62;

/// The voice message runtime of the process.
#[derive(Clone)]
pub(crate) struct VoiceNotes {
    commands: mpsc::Sender<(VoiceNoteCommand, Report)>,
    dir: PathBuf,
}

impl fmt::Debug for VoiceNotes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VoiceNotes")
    }
}

impl VoiceNotes {
    /// The runtime, recording from `engine` into `cache_dir/voice-messages`.
    pub(crate) fn new(engine: Arc<AudioEngine>, cache_dir: &Path) -> Self {
        let dir = cache_dir.join(FOLDER);
        let (commands, queue) = mpsc::channel::<(VoiceNoteCommand, Report)>();
        let mut worker = Worker {
            engine,
            dir: dir.clone(),
            session: None,
            preview: Arc::new(AtomicU64::new(0)),
            files: 0,
            encoded: VecDeque::new(),
        };
        let spawned = std::thread::Builder::new()
            .name("flaxative-voice-notes".to_owned())
            .spawn(move || {
                for (command, report) in queue {
                    worker.execute(command, &report);
                }
                worker.end();
            });
        if let Err(error) = spawned {
            tracing::error!(kind = ?error.kind(), "voice messages: cannot start the worker");
        }
        Self { commands, dir }
    }

    /// Carries out `command` (in order with the ones before it); answers go to `report`.
    pub(crate) fn execute(&self, command: VoiceNoteCommand, report: Report) {
        if self.commands.send((command, report)).is_err() {
            tracing::warn!("voice messages: the worker is gone; command dropped");
        }
    }

    /// Deletes everything in the folder: what a crash left, or a failed message the previous
    /// run never sent (spec §8). At start-up, before any recording.
    pub(crate) fn sweep(&self) {
        sweep(&self.dir);
    }

    /// The folder, for tests.
    #[cfg(test)]
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }
}

/// Deletes the files in `dir` (not the folder).
fn sweep(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut removed = 0u32;
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_file())
            && fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    if removed > 0 {
        tracing::info!(removed, "voice messages: left-over files deleted");
    }
}

/// A recording in progress or kept.
struct Session {
    id: NoteId,
    spool: PathBuf,
    tap: Option<Tap>,
    /// Samples in the spool once the tap is stopped.
    total: Option<u64>,
}

/// The tap's draining thread.
struct Tap {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<io::Result<u64>>,
}

struct Worker {
    engine: Arc<AudioEngine>,
    dir: PathBuf,
    session: Option<Session>,
    /// The preview's generation: a newer preview or a stop makes an older end report
    /// nothing.
    preview: Arc<AtomicU64>,
    files: u64,
    /// The latest encoded files, by session: a `Discard` that comes after the encode (the
    /// store dropped the session meanwhile, at a logout say) deletes the file.
    encoded: VecDeque<(NoteId, PathBuf)>,
}

/// How many encoded files [`Worker::encoded`] remembers.
const ENCODED_KEPT: usize = 8;

impl Worker {
    fn execute(&mut self, command: VoiceNoteCommand, report: &Report) {
        match command {
            VoiceNoteCommand::Open { session, config } => self.open(session, config, report),
            VoiceNoteCommand::Close { session, keep } => self.close(session, keep, report),
            VoiceNoteCommand::Outline { session, bins } => self.outline(session, bins, report),
            VoiceNoteCommand::Encode { session, range } => self.encode(session, range, report),
            VoiceNoteCommand::Preview { session, range } => self.preview(session, range, report),
            VoiceNoteCommand::StopPreview { session } => {
                if self.is(session) {
                    self.stop_preview();
                }
            }
            VoiceNoteCommand::Discard { session } => {
                if self.is(session) {
                    self.discard();
                }
                self.abandon(session);
            }
            VoiceNoteCommand::DeleteFile(file) => self.delete_file(&file),
        }
    }

    fn is(&self, session: NoteId) -> bool {
        self.session
            .as_ref()
            .is_some_and(|current| current.id == session)
    }

    fn open(
        &mut self,
        session: NoteId,
        config: flaxative_core::voice::CaptureConfig,
        report: &Report,
    ) {
        // One recorder: whatever was there goes.
        self.discard();
        let spool = match self.create_spool() {
            Ok(spool) => spool,
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), "voice messages: cannot create the spool");
                report(CoreEvent::VoiceNote(VoiceNoteEvent::OpenFailed { session }));
                return;
            }
        };
        let (path, writer) = spool;
        // The call's processing on the recording too (#1570): the original records through
        // `getUserMedia({audio: true})`, whose browser processing has gain control on, and
        // the chain's noise suppression follows the call's setting.
        let frames = self.engine.start_recording(
            crate::audio_rt::chain_config(config),
            crate::audio_rt::capture_processor(crate::audio_rt::processing_config(config)),
        );
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = Arc::clone(&stop);
            let report = Arc::clone(report);
            let engine = Arc::clone(&self.engine);
            std::thread::Builder::new()
                .name("flaxative-voice-tap".to_owned())
                .spawn(move || drain(session, &frames, writer, &stop, &engine, &report))
        };
        match thread {
            Ok(thread) => {
                tracing::info!("voice messages: recording");
                self.session = Some(Session {
                    id: session,
                    spool: path,
                    tap: Some(Tap { stop, thread }),
                    total: None,
                });
            }
            Err(error) => {
                self.engine.stop_recording();
                let _ = fs::remove_file(&path);
                tracing::warn!(kind = ?error.kind(), "voice messages: cannot start the tap thread");
                report(CoreEvent::VoiceNote(VoiceNoteEvent::OpenFailed { session }));
            }
        }
    }

    /// A new spool: the folder (0700 on Unix), a random name, mode 0600.
    fn create_spool(&self) -> io::Result<(PathBuf, SpoolWriter)> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&self.dir)?;
        let mut id = [0u8; 12];
        getrandom::fill(&mut id).map_err(|_| io::Error::other("no randomness"))?;
        let name: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
        let path = self.dir.join(format!("{name}.pcm"));
        let writer = SpoolWriter::create(&path)?;
        Ok((path, writer))
    }

    /// Stops the tap of the session (if it runs) and returns the spool's sample count.
    fn stop_tap(&mut self) -> Option<u64> {
        let session = self.session.as_mut()?;
        if let Some(tap) = session.tap.take() {
            tap.stop.store(true, Ordering::SeqCst);
            self.engine.stop_recording();
            let total = match tap.thread.join() {
                Ok(Ok(total)) => total,
                Ok(Err(error)) => {
                    tracing::warn!(kind = ?error.kind(), "voice messages: the spool failed");
                    0
                }
                Err(_) => 0,
            };
            session.total = Some(total);
        }
        session.total
    }

    fn close(&mut self, session: NoteId, keep: bool, report: &Report) {
        if !self.is(session) {
            return;
        }
        let total = self.stop_tap().unwrap_or(0);
        tracing::info!(
            seconds = total / u64::from(SAMPLE_RATE),
            keep,
            "voice messages: stopped"
        );
        if !keep {
            self.discard();
        }
        report(CoreEvent::VoiceNote(VoiceNoteEvent::Stopped {
            session,
            total,
            peaks: Vec::new(),
        }));
    }

    fn outline(&mut self, session: NoteId, bins: usize, report: &Report) {
        if !self.is(session) {
            return;
        }
        self.stop_tap();
        let Some(spool) = self.session.as_ref().map(|current| current.spool.clone()) else {
            return;
        };
        let outlined = SpoolReader::open(&spool).and_then(|mut reader| {
            let peaks = reader.peaks(bins)?;
            Ok((reader.len(), peaks))
        });
        let (total, peaks) = outlined.unwrap_or_else(|error| {
            tracing::warn!(kind = ?error.kind(), "voice messages: cannot outline the recording");
            (0, Vec::new())
        });
        report(CoreEvent::VoiceNote(VoiceNoteEvent::Stopped {
            session,
            total,
            peaks,
        }));
    }

    fn encode(&mut self, session: NoteId, range: std::ops::Range<u64>, report: &Report) {
        if !self.is(session) {
            return;
        }
        self.stop_preview();
        self.stop_tap();
        let Some(current) = self.session.take() else {
            return;
        };
        let result = self.encode_spool(&current.spool, range);
        // The spool goes either way (spec §8); a failed encode is reported, not retried.
        let _ = fs::remove_file(&current.spool);
        match result {
            Ok((file, duration_s, waveform)) => {
                if let FileSource::Path(path) = &file.source {
                    if self.encoded.len() == ENCODED_KEPT {
                        self.encoded.pop_front();
                    }
                    self.encoded.push_back((session, path.clone()));
                }
                tracing::info!(
                    bytes = file.size,
                    seconds = duration_s,
                    "voice messages: encoded"
                );
                report(CoreEvent::VoiceNote(VoiceNoteEvent::Encoded {
                    session,
                    file,
                    duration_s,
                    waveform,
                }));
            }
            Err(kind) => {
                tracing::warn!(%kind, "voice messages: cannot encode");
                report(CoreEvent::VoiceNote(VoiceNoteEvent::EncodeFailed {
                    session,
                }));
            }
        }
    }

    /// The `.m4a` of `range` of the spool, its length in seconds and its base64 waveform.
    fn encode_spool(
        &mut self,
        spool: &Path,
        range: std::ops::Range<u64>,
    ) -> Result<(FileRef, f64, String), String> {
        let mut reader = SpoolReader::open(spool).map_err(|error| format!("{:?}", error.kind()))?;
        let end = range.end.min(reader.len());
        let start = range.start.min(end);
        if end == start {
            return Err("empty".to_owned());
        }
        let len = end - start;
        let duration_s = len as f64 / f64::from(SAMPLE_RATE);
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        let name = format!("voice-message-{millis}.m4a");
        let out = self.dir.join(&name);
        // One pass over the spool, a buffer at a time: the encoder's samples and the
        // waveform's (review finding 4: never the whole range in memory).
        let mut shape = WaveformBuilder::new(len, SAMPLE_RATE);
        let mut at = start;
        let encoded = encode_voice(
            &mut |buffer: &mut [i16]| {
                let n = (buffer.len() as u64).min(end - at);
                let mut filled = 0usize;
                reader.blocks(at..at + n, buffer.len().max(1), &mut |block| {
                    buffer[filled..filled + block.len()].copy_from_slice(block);
                    filled += block.len();
                    Ok(())
                })?;
                shape.push(&buffer[..filled]);
                at += filled as u64;
                Ok(filled)
            },
            &out,
        );
        let encoded = match encoded {
            Ok(encoded) => encoded,
            Err(error) => {
                let _ = fs::remove_file(&out);
                return Err(error.to_string());
            }
        };
        let waveform = base64::engine::general_purpose::STANDARD.encode(shape.finish());
        self.files += 1;
        Ok((
            FileRef {
                id: FILE_IDS | self.files,
                source: FileSource::Path(out),
                name,
                size: encoded.bytes,
                content_type: VOICE_CONTENT_TYPE.to_owned(),
            },
            duration_s,
            waveform,
        ))
    }

    fn preview(&mut self, session: NoteId, range: std::ops::Range<u64>, report: &Report) {
        if !self.is(session) {
            return;
        }
        self.stop_preview();
        let Some(spool) = self.session.as_ref().map(|current| current.spool.clone()) else {
            return;
        };
        let samples =
            match SpoolReader::open(&spool).and_then(|mut reader| reader.read_range(range)) {
                Ok(samples) => samples,
                Err(error) => {
                    tracing::warn!(kind = ?error.kind(), "voice messages: cannot read the preview");
                    report(CoreEvent::VoiceNote(VoiceNoteEvent::PreviewEnded {
                        session,
                    }));
                    return;
                }
            };
        // Mono, played on both channels: the spool's samples only once in memory.
        let clip = Clip::from_mono(samples);
        let length = self.engine.play_samples(clip, 1.0, PREVIEW_TAG);
        let generation = self.preview.load(Ordering::SeqCst);
        let preview = Arc::clone(&self.preview);
        let report = Arc::clone(report);
        // The end, by the clock: the engine's own end goes to the audio runtime.
        let _ = std::thread::Builder::new()
            .name("flaxative-voice-preview".to_owned())
            .spawn(move || {
                std::thread::sleep(length);
                if preview.load(Ordering::SeqCst) == generation {
                    report(CoreEvent::VoiceNote(VoiceNoteEvent::PreviewEnded {
                        session,
                    }));
                }
            });
    }

    fn stop_preview(&mut self) {
        self.preview.fetch_add(1, Ordering::SeqCst);
        self.engine.stop_clip(PREVIEW_TAG);
    }

    /// Stops and deletes the current session.
    fn discard(&mut self) {
        if self.session.is_none() {
            return;
        }
        self.stop_preview();
        self.stop_tap();
        if let Some(session) = self.session.take() {
            let _ = fs::remove_file(&session.spool);
            tracing::info!("voice messages: discarded");
        }
    }

    /// The store gave up `session` after its encode finished: that encode's file goes.
    fn abandon(&mut self, session: NoteId) {
        let Some(index) = self.encoded.iter().position(|(id, _)| *id == session) else {
            return;
        };
        if let Some((_, path)) = self.encoded.remove(index)
            && path.parent() == Some(self.dir.as_path())
        {
            match fs::remove_file(&path) {
                Ok(()) => tracing::info!("voice messages: abandoned file deleted"),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    tracing::warn!(kind = ?error.kind(), "voice messages: cannot delete a file");
                }
            }
        }
    }

    /// Deletes an encoded file: only a path whose folder is ours.
    fn delete_file(&mut self, file: &FileRef) {
        let FileSource::Path(path) = &file.source else {
            tracing::warn!("voice messages: refused to delete a file that is not on disk");
            return;
        };
        if path.parent() != Some(self.dir.as_path()) {
            tracing::warn!("voice messages: refused to delete a file outside the folder");
            return;
        }
        match fs::remove_file(path) {
            Ok(()) => tracing::info!(bytes = file.size, "voice messages: file deleted"),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), "voice messages: cannot delete a file")
            }
        }
    }

    /// The worker's queue closed (the process ends): the recording goes.
    fn end(&mut self) {
        self.discard();
    }
}

/// The tap thread: frames to mono, into the spool, and the meters to the store. Returns the
/// spool's sample count once stopped (or once the engine ends the tap).
fn drain(
    session: NoteId,
    frames: &mpsc::Receiver<flaxative_audio::Frame>,
    mut writer: SpoolWriter,
    stop: &AtomicBool,
    engine: &AudioEngine,
    report: &Report,
) -> io::Result<u64> {
    let amplitude_every = u64::from(SAMPLE_RATE) * ANALYSER_SAMPLE_INTERVAL_MS / 1000;
    let mut window: Vec<i16> = Vec::with_capacity(MODAL_WINDOW * 2);
    let mut next_amplitude = 0u64;
    let mut opened = false;
    let mut failed = false;
    let mut lost = false;
    while !stop.load(Ordering::SeqCst) {
        let frame = match frames.recv_timeout(Duration::from_millis(50)) {
            Ok(frame) => frame,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                // The engine ended the tap (not our stop): the microphone went.
                lost = !stop.load(Ordering::SeqCst);
                break;
            }
        };
        if failed {
            continue;
        }
        let mono = to_mono(&frame);
        if let Err(error) = writer.write(&mono) {
            // A full disk or a lost folder: the recording ends with nothing kept (spec
            // §5.7); the call goes on.
            tracing::warn!(kind = ?error.kind(), "voice messages: cannot write the spool");
            failed = true;
            engine.stop_recording();
            report(CoreEvent::VoiceNote(VoiceNoteEvent::Stopped {
                session,
                total: 0,
                peaks: Vec::new(),
            }));
            continue;
        }
        if !opened {
            opened = true;
            report(CoreEvent::VoiceNote(VoiceNoteEvent::Opened { session }));
        }
        window.extend_from_slice(&mono);
        if window.len() > MODAL_WINDOW {
            window.drain(..window.len() - MODAL_WINDOW);
        }
        let elapsed = writer.samples();
        if elapsed >= next_amplitude {
            next_amplitude = elapsed + amplitude_every;
            report(CoreEvent::VoiceNote(VoiceNoteEvent::Meter {
                session,
                elapsed,
                amplitude: modal_amplitude(&window),
            }));
        }
    }
    if !opened && !failed {
        // The engine gave up on the microphone before the first frame.
        report(CoreEvent::VoiceNote(VoiceNoteEvent::OpenFailed { session }));
    }
    if failed {
        return Ok(0);
    }
    let total = writer.finish()?;
    if lost && opened {
        // What was captured is kept (spec §5.7): the store sends it or shows its review.
        tracing::info!("voice messages: the microphone went");
        report(CoreEvent::VoiceNote(VoiceNoteEvent::Stopped {
            session,
            total,
            peaks: Vec::new(),
        }));
    }
    Ok(total)
}

/// A guard for tests: the runtime's folder under `cache_dir`.
#[cfg(test)]
pub(crate) fn folder(cache_dir: &Path) -> PathBuf {
    cache_dir.join(FOLDER)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc as std_mpsc;

    use flaxative_audio::NullHost;

    use super::*;

    fn runtime(cache: &Path) -> VoiceNotes {
        let (host, _control) = NullHost::new();
        let (events, _) = std_mpsc::channel();
        let engine = Arc::new(AudioEngine::start(Arc::new(host), events));
        VoiceNotes::new(engine, cache)
    }

    fn file_at(path: PathBuf) -> FileRef {
        FileRef {
            id: 1,
            source: FileSource::Path(path),
            name: "x.m4a".to_owned(),
            size: 4,
            content_type: VOICE_CONTENT_TYPE.to_owned(),
        }
    }

    fn settle(notes: &VoiceNotes) {
        // A command after the one under test, answered in order: the first is done.
        let (tx, rx) = std_mpsc::channel();
        let report: Report = Arc::new(move |event| {
            let _ = tx.send(event);
        });
        notes.execute(
            VoiceNoteCommand::Close {
                session: NoteId(u64::MAX),
                keep: false,
            },
            report,
        );
        let _ = rx.recv_timeout(Duration::from_millis(200));
    }

    /// Review Focus 2: only files of the folder are deleted.
    #[test]
    fn delete_file_refuses_outside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let notes = runtime(&cache);
        let outside = dir.path().join("keep.m4a");
        fs::write(&outside, b"data").unwrap();
        fs::create_dir_all(notes.dir()).unwrap();
        let inside = notes.dir().join("voice-message-1.m4a");
        fs::write(&inside, b"data").unwrap();
        let report: Report = Arc::new(|_| {});
        notes.execute(
            VoiceNoteCommand::DeleteFile(file_at(outside.clone())),
            Arc::clone(&report),
        );
        notes.execute(
            VoiceNoteCommand::DeleteFile(file_at(notes.dir().join("..").join("cache-sibling.m4a"))),
            Arc::clone(&report),
        );
        notes.execute(
            VoiceNoteCommand::DeleteFile(file_at(inside.clone())),
            report,
        );
        settle(&notes);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while inside.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(outside.exists(), "a file outside the folder stays");
        assert!(!inside.exists(), "a file of the folder goes");
    }

    #[test]
    fn sweep_empties_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        fs::create_dir_all(folder(&cache)).unwrap();
        fs::write(folder(&cache).join("a.pcm"), b"x").unwrap();
        fs::write(folder(&cache).join("voice-message-2.m4a"), b"x").unwrap();
        let notes = runtime(&cache);
        notes.sweep();
        assert_eq!(fs::read_dir(notes.dir()).unwrap().count(), 0);
    }

    /// RMS in dBFS of the samples from `from` seconds on.
    fn level_from(samples: &[i16], channels: usize, from: f32) -> f64 {
        let first = (from * SAMPLE_RATE as f32) as usize * channels;
        let tail = &samples[first.min(samples.len())..];
        let energy = tail
            .iter()
            .map(|&s| (f64::from(s) / 32_768.0).powi(2))
            .sum::<f64>()
            / tail.len().max(1) as f64;
        10.0 * energy.max(1e-18).log10()
    }

    /// Records `input` (48 kHz mono) as a voice message with `config` through the runtime
    /// on a `NullHost`, encodes all of it and decodes the `.m4a` again.
    fn record_and_encode(
        input: &[i16],
        config: flaxative_core::voice::CaptureConfig,
    ) -> flaxative_audio::Clip {
        let dir = tempfile::tempdir().unwrap();
        let (host, control) = NullHost::new();
        let (events, _) = std_mpsc::channel();
        let engine = Arc::new(AudioEngine::start(Arc::new(host), events));
        let notes = VoiceNotes::new(Arc::clone(&engine), dir.path());
        let (tx, rx) = std_mpsc::channel();
        let report: Report = Arc::new(move |event| {
            let _ = tx.send(event);
        });
        let session = NoteId(7);
        notes.execute(
            VoiceNoteCommand::Open { session, config },
            Arc::clone(&report),
        );
        settle(&notes);
        engine.sync();
        control.feed_input(input);
        for _ in 0..input.len() / FRAME {
            control.advance(Duration::from_millis(10));
            engine.sync();
        }
        // Wait until the tap has written (nearly) all of it before stopping it.
        let wanted = (input.len() - 10 * FRAME) as u64;
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(CoreEvent::VoiceNote(VoiceNoteEvent::Meter { elapsed, .. }))
                    if elapsed >= wanted =>
                {
                    break;
                }
                _ => assert!(std::time::Instant::now() < deadline, "the tap stalled"),
            }
        }
        notes.execute(
            VoiceNoteCommand::Close {
                session,
                keep: true,
            },
            Arc::clone(&report),
        );
        notes.execute(
            VoiceNoteCommand::Encode {
                session,
                range: 0..u64::MAX,
            },
            report,
        );
        let file = loop {
            match rx.recv_timeout(Duration::from_secs(30)) {
                Ok(CoreEvent::VoiceNote(VoiceNoteEvent::Encoded { file, .. })) => break file,
                Ok(CoreEvent::VoiceNote(VoiceNoteEvent::EncodeFailed { .. })) | Err(_) => {
                    panic!("no encoded voice message")
                }
                Ok(_) => {}
            }
        };
        let FileSource::Path(path) = file.source else {
            panic!("the encoded file is on disk");
        };
        let bytes = fs::read(&path).unwrap();
        flaxative_audio::clip::decode(&bytes, Some(VOICE_CONTENT_TYPE)).unwrap()
    }

    const FRAME: usize = SAMPLE_RATE as usize / 100;

    /// #1570: a quiet microphone (speech at −40 dBFS) gives a voice message at a speaking
    /// level with the call's automatic gain control on (the default, as the original's
    /// `getUserMedia({audio: true})`), and stays quiet with it off.
    #[test]
    fn gain_control_levels_a_quiet_recording() {
        let input: Vec<i16> = crate::audio_rt::tests::speech_like(16.0, -40.0)
            .into_iter()
            .map(|x| (x * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16)
            .collect();
        let input_level = level_from(&input, 1, 12.0);
        let level = |config| {
            let clip = record_and_encode(&input, config);
            let channels = if clip.is_mono() { 1 } else { 2 };
            level_from(clip.samples(), channels, 12.0)
        };
        let on = level(flaxative_core::voice::CaptureConfig::default());
        let off = level(flaxative_core::voice::CaptureConfig {
            auto_gain: false,
            ..flaxative_core::voice::CaptureConfig::default()
        });
        eprintln!("input {input_level:.1} dBFS: gain control on {on:.1}, off {off:.1}");
        assert!(
            on - input_level > 10.0,
            "with gain control: {input_level:.1} dBFS in, {on:.1} dBFS encoded"
        );
        assert!(
            (off - input_level).abs() < 4.0,
            "without gain control: {input_level:.1} dBFS in, {off:.1} dBFS encoded"
        );
    }

    #[test]
    fn debug_names_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let notes = runtime(&dir.path().join("secret-cache"));
        assert_eq!(format!("{notes:?}"), "VoiceNotes");
    }
}

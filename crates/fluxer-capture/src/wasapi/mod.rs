// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Ported from the Fluxer fork's `fluxer_desktop/native/win-process-loopback` (Fluxer is
// AGPL-3.0-or-later; `LICENSE` at the fork's root): the activation, format negotiation and
// packet loop of `src/lib.rs:1114-1219,1391-1471,1881-2083`, the build minimum of
// `src/windows_version.rs`, the target rules of `src/lib.rs:891-921` and the process-tree
// walk of `src/process_tree.rs`. The napi layer, the session mixer and the endpoint
// selection are not ported: the client needs one loopback stream, not a mixer.

//! Windows stream audio: WASAPI process loopback (Screen share spec §9).
//!
//! - [`AudioMode::System`]: everything the computer plays except the process tree rooted at
//!   `exclude_pid_tree` (the client itself), through
//!   `PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE`.
//! - [`AudioMode::Applications`]: only the process tree of the first [`AppMatch::Pid`] (the
//!   picked window's owner), through `PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE`.
//!   Names and binaries are a PipeWire notion; a rule without a pid is
//!   [`CaptureError::Unsupported`]. The client's own tree is never a target.
//!
//! WASAPI delivers float (or, as a fallback, 16-bit PCM) 48 kHz stereo in packets of any
//! length; [`FrameAssembler`] turns them into exactly 10 ms [`StreamAudioFrame`]s of `i16`.
//! The linux-only routing flags of [`AudioRule`] are ignored here.
//!
//! Process loopback needs Windows build [`PROCESS_LOOPBACK_MIN_BUILD`] or later
//! ([`supported`], [`unsupported_reason`]); below it, and on every other OS, `start` is
//! [`CaptureError::Unsupported`] and the "share audio" toggle is disabled with the reason.

mod loopback;

use std::sync::OnceLock;

use crate::audio::{
    AppMatch, AudioMode, AudioRule, AudioSink, CHANNELS, FRAME_SAMPLES, StreamAudioCapturer,
    StreamAudioFrame,
};
use crate::error::CaptureError;

/// The first Windows build with process loopback (Microsoft's documented minimum, the
/// fork's `windows_version.rs`).
pub const PROCESS_LOOPBACK_MIN_BUILD: u32 = 20_348;

#[cfg_attr(not(windows), allow(dead_code))] // Used by the Windows worker and the tests.
/// Interleaved `i16` samples in one 10 ms [`StreamAudioFrame`].
const FRAME_LEN: usize = FRAME_SAMPLES * CHANNELS as usize;

/// Whether this machine can capture stream audio through process loopback: Windows build
/// [`PROCESS_LOOPBACK_MIN_BUILD`] or later. Checked once per process.
pub fn supported() -> bool {
    unsupported_reason().is_none()
}

/// Why [`supported`] is false, for the debug info and the disabled toggle's tooltip; `None`
/// when it is true.
pub fn unsupported_reason() -> Option<String> {
    static REASON: OnceLock<Option<String>> = OnceLock::new();
    REASON
        .get_or_init(|| support_from_build(loopback::windows_build()))
        .clone()
}

/// The verdict of [`unsupported_reason`] for a detected Windows build (`None`: not Windows,
/// or the build could not be read).
fn support_from_build(build: Option<u32>) -> Option<String> {
    if !cfg!(windows) {
        return Some("stream audio through WASAPI process loopback exists only on Windows".into());
    }
    match build {
        None => Some("the Windows build could not be read".into()),
        Some(build) if build < PROCESS_LOOPBACK_MIN_BUILD => Some(format!(
            "Windows build {build} is older than build {PROCESS_LOOPBACK_MIN_BUILD}, \
             the first with process loopback audio"
        )),
        Some(_) => None,
    }
}

#[cfg_attr(not(windows), allow(dead_code))] // Used by the Windows worker and the tests.
/// Converts a float sample (nominally -1..=1) to `i16`: clamped, scaled by 32767, rounded.
/// NaN is silence.
pub(crate) fn f32_to_i16(sample: f32) -> i16 {
    if sample.is_nan() {
        return 0;
    }
    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
}

/// Collects interleaved stereo samples from WASAPI packets of any length and hands out
/// exactly 10 ms frames ([`FRAME_SAMPLES`] × [`CHANNELS`] samples). A partial frame waits
/// for the next packet. One allocation per frame (the frame's own `Vec`); none per packet.
#[cfg_attr(not(windows), allow(dead_code))] // Used by the Windows worker and the tests.
#[derive(Debug)]
pub(crate) struct FrameAssembler {
    pending: Vec<i16>,
}

impl Default for FrameAssembler {
    fn default() -> Self {
        FrameAssembler {
            pending: Vec::with_capacity(FRAME_LEN),
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))] // Used by the Windows worker and the tests.
impl FrameAssembler {
    /// Float samples, interleaved stereo.
    pub(crate) fn push_f32(&mut self, samples: &[f32], emit: &mut dyn FnMut(StreamAudioFrame)) {
        self.push_with(samples.len(), emit, |i| f32_to_i16(samples[i]));
    }

    /// 16-bit PCM samples, interleaved stereo.
    pub(crate) fn push_pcm16(&mut self, samples: &[i16], emit: &mut dyn FnMut(StreamAudioFrame)) {
        self.push_with(samples.len(), emit, |i| samples[i]);
    }

    /// `len` samples of silence (a packet flagged `AUDCLNT_BUFFERFLAGS_SILENT`).
    pub(crate) fn push_silence(&mut self, len: usize, emit: &mut dyn FnMut(StreamAudioFrame)) {
        self.push_with(len, emit, |_| 0);
    }

    /// Samples left over, waiting for the rest of their frame.
    #[cfg(test)]
    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    fn push_with(
        &mut self,
        len: usize,
        emit: &mut dyn FnMut(StreamAudioFrame),
        sample: impl Fn(usize) -> i16,
    ) {
        let mut i = 0;
        while i < len {
            let take = (FRAME_LEN - self.pending.len()).min(len - i);
            self.pending.extend((i..i + take).map(&sample));
            i += take;
            if self.pending.len() == FRAME_LEN {
                let samples = std::mem::replace(&mut self.pending, Vec::with_capacity(FRAME_LEN));
                emit(StreamAudioFrame {
                    samples,
                    channels: CHANNELS,
                });
            }
        }
    }
}

/// What one loopback stream captures: a process tree, included or excluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LoopbackTarget {
    pub(crate) pid: u32,
    /// `true`: only this tree (application mode); `false`: everything but it (system mode).
    pub(crate) include_tree: bool,
}

/// The loopback stream for `rule`, never capturing the tree rooted at `exclude_pid_tree`.
/// `processes` is a `(pid, parent pid)` snapshot, used to refuse an application inside the
/// client's own tree.
pub(crate) fn loopback_target(
    rule: &AudioRule,
    exclude_pid_tree: u32,
    processes: &[(u32, u32)],
) -> Result<LoopbackTarget, CaptureError> {
    match &rule.mode {
        AudioMode::System => Ok(LoopbackTarget {
            pid: exclude_pid_tree,
            include_tree: false,
        }),
        AudioMode::Applications(apps) => {
            let pid = apps
                .iter()
                .find_map(|app| match app {
                    AppMatch::Pid(pid) => Some(*pid),
                    AppMatch::Name(_) | AppMatch::Binary(_) | AppMatch::Props(_) => None,
                })
                .ok_or_else(|| {
                    CaptureError::Unsupported(
                        "Windows stream audio picks an application by its process id".into(),
                    )
                })?;
            if pid == 0 {
                return Err(CaptureError::Backend(
                    "process id 0 is not an application".into(),
                ));
            }
            if pid_in_tree(processes, pid, exclude_pid_tree) {
                return Err(CaptureError::Backend(
                    "stream audio never captures the client's own process tree".into(),
                ));
            }
            Ok(LoopbackTarget {
                pid,
                include_tree: true,
            })
        }
    }
}

/// Whether `pid` is `root` or one of its descendants in a `(pid, parent pid)` snapshot (the
/// fork's `pid_is_our_descendant`). A broken or cyclic parent chain ends the walk.
pub(crate) fn pid_in_tree(processes: &[(u32, u32)], pid: u32, root: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let mut current = pid;
    for _ in 0..64 {
        if current == root {
            return true;
        }
        match processes.iter().find(|(p, _)| *p == current) {
            Some(&(_, parent)) if parent != 0 && parent != current => current = parent,
            _ => return false,
        }
    }
    false
}

/// Stream audio through WASAPI process loopback (see the module docs). Construction never
/// fails; `start` says whether this machine can capture.
pub struct WasapiAudioCapturer {
    session: Option<Session>,
}

struct Session {
    rule: AudioRule,
    exclude_pid_tree: u32,
    worker: loopback::Worker,
}

impl WasapiAudioCapturer {
    pub fn new() -> Self {
        WasapiAudioCapturer { session: None }
    }

    fn open(
        rule: &AudioRule,
        exclude_pid_tree: u32,
        sink: AudioSink,
    ) -> Result<Session, CaptureError> {
        if let Some(reason) = unsupported_reason() {
            return Err(CaptureError::Unsupported(reason));
        }
        let processes = match &rule.mode {
            AudioMode::System => Vec::new(),
            AudioMode::Applications(_) => loopback::process_snapshot(),
        };
        let target = loopback_target(rule, exclude_pid_tree, &processes)?;
        let worker = loopback::Worker::start(target, sink)?;
        Ok(Session {
            rule: rule.clone(),
            exclude_pid_tree,
            worker,
        })
    }
}

impl Default for WasapiAudioCapturer {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamAudioCapturer for WasapiAudioCapturer {
    fn start(
        &mut self,
        rule: &AudioRule,
        exclude_pid_tree: u32,
        sink: AudioSink,
    ) -> Result<(), CaptureError> {
        if self.session.is_some() {
            return Err(CaptureError::AlreadyStarted);
        }
        self.session = Some(Self::open(rule, exclude_pid_tree, sink)?);
        Ok(())
    }

    /// A running session is reopened on the new target with the same sink (a loopback
    /// stream's target is fixed at activation). If that fails, the session has ended.
    fn set_rule(&mut self, rule: &AudioRule) -> Result<(), CaptureError> {
        let Some(session) = self.session.take() else {
            return Ok(());
        };
        if session.rule == *rule {
            self.session = Some(session);
            return Ok(());
        }
        let exclude_pid_tree = session.exclude_pid_tree;
        let Some(sink) = session.worker.stop() else {
            return Err(CaptureError::Backend(
                "the stream audio thread failed".into(),
            ));
        };
        self.session = Some(Self::open(rule, exclude_pid_tree, sink)?);
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(session) = self.session.take() {
            drop(session.worker.stop());
        }
    }
}

impl Drop for WasapiAudioCapturer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(
        f: impl FnOnce(&mut FrameAssembler, &mut dyn FnMut(StreamAudioFrame)),
    ) -> (Vec<StreamAudioFrame>, usize) {
        let mut assembler = FrameAssembler::default();
        let mut frames = Vec::new();
        f(&mut assembler, &mut |frame| frames.push(frame));
        (frames, assembler.pending())
    }

    #[test]
    fn pcm16_and_f32_convert_to_i16_frames() {
        assert_eq!(f32_to_i16(0.0), 0);
        assert_eq!(f32_to_i16(1.0), 32767);
        assert_eq!(f32_to_i16(-1.0), -32767);
        assert_eq!(f32_to_i16(0.5), 16384);
        assert_eq!(f32_to_i16(-0.25), -8192);
        assert_eq!(f32_to_i16(2.0), 32767, "clipped, not wrapped");
        assert_eq!(f32_to_i16(-7.5), -32767);
        assert_eq!(f32_to_i16(f32::NAN), 0);
        assert_eq!(f32_to_i16(f32::INFINITY), 32767);

        // One full frame of float: left 0.5, right -0.5.
        let float: Vec<f32> = (0..FRAME_LEN)
            .map(|i| if i % 2 == 0 { 0.5 } else { -0.5 })
            .collect();
        let (frames, pending) = collect(|a, emit| a.push_f32(&float, emit));
        assert_eq!(pending, 0);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].channels, 2);
        assert!(frames[0].samples.chunks(2).all(|lr| lr == [16384, -16384]));

        // 16-bit PCM passes through unchanged.
        let pcm: Vec<i16> = (0..FRAME_LEN)
            .map(|i| (i as i16).wrapping_mul(67))
            .collect();
        let (frames, pending) = collect(|a, emit| a.push_pcm16(&pcm, emit));
        assert_eq!(pending, 0);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].samples, pcm);

        // A silent packet is zeros.
        let (frames, _) = collect(|a, emit| a.push_silence(FRAME_LEN, emit));
        assert_eq!(frames.len(), 1);
        assert!(frames[0].samples.iter().all(|&s| s == 0));
    }

    #[test]
    fn frames_are_exactly_10ms() {
        // Packets of awkward lengths (WASAPI sizes them as it likes), counting up.
        let packet_frames = [441, 7, 1000, 480, 1, 2399, 313];
        let mut next: i32 = 0;
        let (frames, pending) = collect(|a, emit| {
            for (n, &len) in packet_frames.iter().enumerate() {
                let samples: Vec<i16> = (0..len * 2)
                    .map(|_| {
                        next += 1;
                        (next % 30_000) as i16
                    })
                    .collect();
                // Alternate formats; floats chosen to convert back exactly.
                if n % 2 == 0 {
                    a.push_pcm16(&samples, emit);
                } else {
                    let float: Vec<f32> = samples.iter().map(|&s| f32::from(s) / 32767.0).collect();
                    a.push_f32(&float, emit);
                }
            }
        });
        let total: usize = packet_frames.iter().sum::<usize>() * 2;
        assert_eq!(frames.len(), total / FRAME_LEN);
        assert_eq!(pending, total % FRAME_LEN, "the partial frame waits");
        for frame in &frames {
            assert_eq!(
                frame.samples.len(),
                FRAME_SAMPLES * 2,
                "10 ms at 48 kHz stereo"
            );
            assert_eq!(frame.channels, CHANNELS);
        }
        // Nothing lost, duplicated or reordered across packet boundaries.
        let joined: Vec<i16> = frames
            .iter()
            .flat_map(|f| f.samples.iter().copied())
            .collect();
        let expected: Vec<i16> = (1..=joined.len() as i32)
            .map(|n| (n % 30_000) as i16)
            .collect();
        assert_eq!(joined, expected);
    }

    #[test]
    fn system_mode_excludes_the_given_tree() {
        let target = loopback_target(&AudioRule::default(), 4242, &[]).unwrap();
        assert_eq!(
            target,
            LoopbackTarget {
                pid: 4242,
                include_tree: false
            }
        );
    }

    #[test]
    fn application_mode_includes_the_first_pid_tree_never_our_own() {
        // 100 is us; 101 our child, 102 its child; 200 a stranger.
        let processes = [(100, 1), (101, 100), (102, 101), (200, 1)];
        let rule = |apps: Vec<AppMatch>| AudioRule {
            mode: AudioMode::Applications(apps),
            ..AudioRule::default()
        };
        let target = loopback_target(
            &rule(vec![
                AppMatch::Name("game".into()),
                AppMatch::Pid(200),
                AppMatch::Pid(300),
            ]),
            100,
            &processes,
        )
        .unwrap();
        assert_eq!(
            target,
            LoopbackTarget {
                pid: 200,
                include_tree: true
            }
        );
        for own in [100, 101, 102] {
            assert!(matches!(
                loopback_target(&rule(vec![AppMatch::Pid(own)]), 100, &processes),
                Err(CaptureError::Backend(_))
            ));
        }
        assert!(matches!(
            loopback_target(
                &rule(vec![AppMatch::Binary("game.exe".into())]),
                100,
                &processes
            ),
            Err(CaptureError::Unsupported(_))
        ));
        assert!(matches!(
            loopback_target(&rule(vec![]), 100, &processes),
            Err(CaptureError::Unsupported(_))
        ));
        assert!(loopback_target(&rule(vec![AppMatch::Pid(0)]), 100, &processes).is_err());
    }

    #[test]
    fn pid_tree_walk_survives_cycles_and_gaps() {
        assert!(pid_in_tree(&[], 7, 7));
        assert!(!pid_in_tree(&[], 0, 0));
        assert!(
            !pid_in_tree(&[(5, 6), (6, 5)], 5, 9),
            "a cycle ends the walk"
        );
        assert!(
            !pid_in_tree(&[(5, 77)], 5, 9),
            "a missing parent ends the walk"
        );
    }

    #[test]
    fn support_follows_the_build() {
        if cfg!(windows) {
            assert!(support_from_build(None).is_some());
            assert!(support_from_build(Some(19_045)).unwrap().contains("19045"));
            assert_eq!(support_from_build(Some(PROCESS_LOOPBACK_MIN_BUILD)), None);
            assert_eq!(support_from_build(Some(26_100)), None);
        } else {
            assert!(support_from_build(Some(26_100)).is_some());
            assert!(!supported());
        }
    }
}

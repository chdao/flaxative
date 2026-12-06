//! Stream audio capture: what the person's computer plays, minus the client itself, as
//! 10 ms frames of 48 kHz stereo `i16` (spec §9).

use std::collections::BTreeMap;

use crate::error::CaptureError;

/// Sample rate of [`StreamAudioFrame`]s.
pub const SAMPLE_RATE: u32 = 48_000;
/// Samples per channel in one 10 ms [`StreamAudioFrame`].
pub const FRAME_SAMPLES: usize = 480;
/// Channels of a [`StreamAudioFrame`].
pub const CHANNELS: u16 = 2;

/// 10 ms of 48 kHz stereo audio, interleaved: [`FRAME_SAMPLES`] × [`CHANNELS`] samples. The
/// shape of `flaxative_audio::Frame` and `flaxative_voice::Frame10ms`, without depending on either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamAudioFrame {
    pub samples: Vec<i16>,
    /// Always [`CHANNELS`] (2).
    pub channels: u16,
}

/// Whose audio a stream carries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum AudioMode {
    /// Everything the computer plays except the client (the original's default).
    #[default]
    System,
    /// Only these applications.
    Applications(Vec<AppMatch>),
}

/// How an application is recognised for [`AudioMode::Applications`].
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum AppMatch {
    /// The process and its children (Windows process loopback; the picked window's owner).
    Pid(u32),
    /// The name the application gives the audio server (PipeWire `application.name`).
    Name(String),
    /// The executable's file name (PipeWire `application.process.binary`).
    Binary(String),
    /// A PipeWire property pattern (Linux): every key must be present with exactly this
    /// value. Keys starting `fluxer.display.` are display data and ignored; the key
    /// `fluxer.target.objects` matches a stream's `target.object` / `node.target` against
    /// newline-separated values (a stream playing to that sink). A pattern with nothing but
    /// display keys selects nothing. The Windows backend ignores it.
    Props(BTreeMap<String, String>),
}

impl std::fmt::Debug for AppMatch {
    /// The kind only, never the value: a quick share's rule holds the game's process ids
    /// and executable (Game activity spec §9.4, #1149).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pid(_) => f.write_str("Pid(..)"),
            Self::Name(_) => f.write_str("Name(..)"),
            Self::Binary(_) => f.write_str("Binary(..)"),
            Self::Props(props) => write!(f, "Props({} keys)", props.len()),
        }
    }
}

/// The 14 PipeWire properties an [`AudioTarget`] carries, in the original's order
/// (`fluxer_desktop/src/main/LinuxAudioCapture.ts:43-58`,
/// `LINUX_AUDIO_TARGET_INVENTORY_FIELDS`).
pub const AUDIO_TARGET_FIELDS: [&str; 14] = [
    "media.class",
    "media.name",
    "media.title",
    "node.name",
    "node.nick",
    "node.description",
    "node.virtual",
    "device.id",
    "application.name",
    "application.process.binary",
    "application.process.id",
    "pipewire.sec.pid",
    "client.id",
    "object.serial",
];

/// One routable PipeWire node (a playback or recording stream, a sink or a source) for the
/// "Audio sources" submenu, as [`StreamAudioCapturer::list_targets`] lists it: its
/// properties among [`AUDIO_TARGET_FIELDS`], only those it has.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct AudioTarget {
    pub props: BTreeMap<String, String>,
}

/// An application playing audio now, for the "Audio sources" submenu (spec §10), as the
/// backend lists it (Linux: `PipeWireAudioCapturer::list_applications`). Pick one with
/// [`AppMatch::Name`] (or `Pid` / `Binary`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AudioApp {
    /// The name it gives the audio server (PipeWire `application.name`).
    pub name: String,
    /// Its process, when the audio server knows it.
    pub pid: Option<u32>,
    /// Its executable's file name, when the audio server knows it.
    pub binary: Option<String>,
}

/// What stream audio captures. The flags are the Linux routing rule of the original
/// (`linux-audio-capture/src/routing.rs`, defaults from `VoiceSettings.ts`); the Windows
/// backend uses only `mode`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AudioRule {
    pub mode: AudioMode,
    /// Only streams playing to an output device (speakers), not to other sinks.
    pub only_speakers: bool,
    /// Only streams playing to the default output device.
    pub only_default_speakers: bool,
    /// Ignore hardware device nodes themselves (nodes with a `device.id`).
    pub ignore_devices: bool,
    /// Ignore recording streams (`Stream/Input/Audio`).
    pub ignore_input_media: bool,
    /// Ignore virtual nodes (`node.virtual = true`).
    pub ignore_virtual: bool,
    /// Never route nodes matching one of these property patterns (Linux "Exclude from
    /// system"; same pattern rules as [`AppMatch::Props`]). The Windows backend ignores it.
    pub exclude: Vec<BTreeMap<String, String>>,
}

impl Default for AudioRule {
    /// The original's defaults (`VoiceSettings.ts`: `linuxAudioCapture*`).
    fn default() -> Self {
        AudioRule {
            mode: AudioMode::System,
            only_speakers: true,
            only_default_speakers: true,
            ignore_devices: true,
            ignore_input_media: true,
            ignore_virtual: false,
            exclude: Vec::new(),
        }
    }
}

/// The sink stream audio is delivered to. Called on the backend's thread: it must not block.
pub type AudioSink = Box<dyn FnMut(StreamAudioFrame) + Send>;

/// What a backend calls when a running session ends by itself (#225.4): its capture sink was
/// removed, its capture stream failed or the audio server went away, so no frame comes any
/// more. Called at most once per session, from the backend's thread, never after
/// [`StreamAudioCapturer::stop`]; it must not block.
pub type AudioLost = std::sync::Arc<dyn Fn(CaptureError) + Send + Sync>;

/// Stream audio capture. One session at a time per capturer.
pub trait StreamAudioCapturer: Send {
    /// Starts capturing what `rule` selects, never the process tree rooted at
    /// `exclude_pid_tree` (the client itself), delivering 10 ms frames to `sink` until
    /// [`StreamAudioCapturer::stop`]. An error means nothing was started.
    fn start(
        &mut self,
        rule: &AudioRule,
        exclude_pid_tree: u32,
        sink: AudioSink,
    ) -> Result<(), CaptureError>;

    /// Changes what the running session captures (or what the next one will).
    fn set_rule(&mut self, rule: &AudioRule) -> Result<(), CaptureError>;

    /// Ends the session and drops its sink. Idempotent.
    fn stop(&mut self);

    /// The audio nodes a person can pick in "Audio sources" now, minus the client's own:
    /// PipeWire's routable nodes on Linux. Backends without such a listing (Windows,
    /// [`Unsupported`](crate::Unsupported)) answer [`CaptureError::Unsupported`].
    fn list_targets(&mut self) -> Result<Vec<AudioTarget>, CaptureError> {
        Err(CaptureError::Unsupported("no audio source listing".into()))
    }

    /// The applications playing audio now, minus the client's own, one entry per
    /// application (#225.1: reachable through the trait). Backends without such a listing
    /// answer [`CaptureError::Unsupported`].
    fn list_applications(&mut self) -> Result<Vec<AudioApp>, CaptureError> {
        Err(CaptureError::Unsupported(
            "no audio application listing".into(),
        ))
    }

    /// From now on `lost` is called when a running session ends by itself ([`AudioLost`]).
    /// Backends whose sessions cannot end by themselves keep the default, which drops it.
    fn on_lost(&mut self, lost: AudioLost) {
        let _ = lost;
    }
}

#[cfg(test)]
mod app_match_tests {
    use super::*;

    #[test]
    fn app_match_debug_names_no_process_and_no_executable() {
        // Game activity spec §9.4 (#1149): a quick share hands the game's process ids and
        // executable to the capture; its `Debug` prints neither.
        let mode = AudioMode::Applications(vec![
            AppMatch::Pid(31_337),
            AppMatch::Binary("examplequest.exe".to_owned()),
            AppMatch::Name("Example Quest".to_owned()),
            AppMatch::Props(BTreeMap::from([(
                "application.name".to_owned(),
                "Example Quest".to_owned(),
            )])),
        ]);
        let printed = format!("{mode:?}");
        for secret in ["31337", "examplequest", "Example Quest", "application.name"] {
            assert!(!printed.contains(secret), "{secret:?} in {printed}");
        }
        assert!(printed.contains("Pid"), "{printed}");
        assert!(printed.contains("Binary"), "{printed}");
        assert!(printed.contains("Props"), "{printed}");
    }
}

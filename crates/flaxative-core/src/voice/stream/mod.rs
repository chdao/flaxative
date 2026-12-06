//! Screen share (spec §6): this client's own share, the streams it watches, and what the
//! capture backend reports. Everything is decided here by reducers; the pixels and the
//! samples never reach the store. The ports are in [`port`](crate::voice::port):
//! [`CaptureCommand`](crate::voice::CaptureCommand) out, [`CaptureEvent`] in, and the
//! screen-share variants of [`VoiceCommand`](crate::voice::VoiceCommand) and
//! [`VoiceEvent`](crate::voice::VoiceEvent).
//!
//! This client's own share is in [`golive`], the choice of its codec in [`codec`]; how it is
//! captured and encoded, and the stream settings menu, in [`params`], with what the
//! instance allows in [`entitlement`];
//! watching in [`watch`]; the stream volumes in [`audio_prefs`]; the Linux "Audio sources"
//! menu and the stream audio rule of a screen share in [`audio_sources`]; the preview thumbnails
//! (uploaded as a sharer, fetched as a viewer) in [`previews`]; a capture device as the
//! source (the Devices list, its preview, its sound and the same-device rules) in
//! [`device`].

pub mod audio_prefs;
pub mod audio_sources;
pub mod codec;
pub mod device;
pub mod entitlement;
pub mod golive;
pub mod params;
pub mod previews;
pub mod state;
pub mod watch;

pub use audio_prefs::{
    STREAM_AUDIO_PREFS_PRUNE_INTERVAL, STREAM_AUDIO_PREFS_TTL, StreamAudioPref, StreamAudioPrefs,
    stream_gain,
};
pub use audio_sources::{AudioSourceFilter, AudioSourceItem, AudioSummary};
pub use codec::{
    CODEC_ADVERTISEMENT_GRACE, CODEC_CHANGE_SUPPRESSION, CodecNegotiation, Selection,
    SelectionReason, ViewerCaps, hardware_encodes, rank_codecs, select_codec,
};
pub use device::{
    AudioChoice, DeviceAudioSummary, DeviceItem, DeviceMode, DeviceNotice, DeviceShare, LineInput,
    audio_choice, audio_summary, devices, no_picture,
};
pub use entitlement::{
    DEFAULT_BITRATE_CEILING, MAX_BITRATE_CEILING, MIN_BITRATE_CEILING, QualityEntitlement,
    entitlement,
};
pub use golive::{
    CannotStream, GameWindow, GoLive, START_TIMEOUT, STOP_TIMEOUT, can_stream, game_window,
    is_application_share, own_capture_stalled,
};
pub use params::{
    BitrateBudget, FRAME_RATES, FREE_MAX_FRAME_RATE, Fit, LocalCodecs,
    MIN_MAINTAIN_FRAMERATE_BITRATE, ModeOption, QualityOption, QualityPick, ShareContext,
    StreamSettingsModel, capture_target, effective_frame_rate, effective_quality,
    effective_quality_in, encode_params, fit_to_preset, preset_size, resolution_label,
    screen_share_bitrate, share_context, stream_settings_model,
};
pub use params::{ShareProfile, share_profile};
pub use previews::{
    PREVIEW_BOOTSTRAP_ATTEMPTS, PREVIEW_BOOTSTRAP_INTERVAL, PREVIEW_IDLE_POLL,
    PREVIEW_REFRESH_INTERVAL, PREVIEW_UPLOAD_INTERVAL, PREVIEW_UPLOAD_JITTER, PreviewState,
    Previews, jitter, preview_state, upload_delay,
};
pub use state::{AudioTargets, Streams};
pub use watch::{
    BUFFERING_AFTER, REPUBLISH_GRACE, RemoteStream, RemoteStreamState, VIEWER_CHIME_COOLDOWN,
    VIEWER_CHIME_DEBOUNCE, VIEWER_CHIME_MAX_WAIT,
};

use crate::machine::MachineVoice;
use fluxer_proto::Snowflake;

use crate::channels::Channels;
use crate::effect::Effects;
use crate::event::CoreEvent;
use crate::guilds::Guilds;
use crate::voice::Voice;

impl Voice {
    /// Runs the screen-share reducers for one event. Called only while an account is logged
    /// in, after the connection machine and the live room took the event in. (Watching runs
    /// inside the connection machine, which has to know the keys before it sends op 4.)
    pub(crate) fn reduce_streams(
        &mut self,
        machine: &mut MachineVoice,
        event: &CoreEvent,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        self.reduce_golive(machine, event, me, guilds, channels, quality, effects);
        self.reduce_device_share(machine, event, effects);
        self.reduce_codec(machine, event, me, quality, effects);
    }

    /// Forgets the streams of the account, when it logs out, and stops its share. The
    /// stream volumes belong to the machine and stay, as does what this build encodes and the last share's id.
    pub(crate) fn clear_streams(&mut self, effects: &mut Effects<'_>) {
        self.drop_share(effects);
        let audio_prefs = std::mem::take(&mut self.streams.audio_prefs);
        let codecs = self.streams.codecs.take();
        // The pairs describe the machine's devices, not the account.
        let pairs = self.streams.device.pairs.take();
        self.streams = Streams {
            audio_prefs,
            codecs,
            device: DeviceShare {
                pairs,
                ..DeviceShare::default()
            },
            last_share: self.streams.last_share,
            ..Streams::default()
        };
    }
}

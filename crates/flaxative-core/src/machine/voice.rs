//! [`MachineVoice`]: the machine's half of voice (multi-instance spec §5.2, §8). The
//! devices, the voice settings, the transmit mode, the user's own mute and deafen, the
//! input level and the noise suppression's report belong to this computer, whichever account
//! is in a call. The account's half (the voice states, the connection, the live room, the
//! calls, the streams, the soundboard, the camera) stays in [`Voice`](crate::voice::Voice).

use crate::client::AccountKey;
use crate::voice::{
    AudioDevices, DenoiseStatus, InputLevel, LocalVoiceState, Transmit, VoiceSettings,
};

/// The machine-wide part of voice.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MachineVoice {
    /// The user's own mute and deafen switches, kept in the local settings.
    pub local: LocalVoiceState,
    /// The voice settings, kept in the local settings.
    pub settings: VoiceSettings,
    /// The input and output devices the audio engine last listed.
    pub devices: AudioDevices,
    /// The cameras the camera backend last listed (taken while an account is signed in, as
    /// before). A machine fact: every account's camera picker and the capture card's
    /// pairing read it, whichever account is shown or in the call (finding 4 of the branch
    /// review).
    pub camera_devices: Vec<crate::voice::camera::CameraDeviceInfo>,
    /// The custom camera backgrounds and the "Choose background" gallery (camera backgrounds
    /// spec §8.3): the store of background files is this computer's, as the original's
    /// device-wide store is.
    pub backgrounds: crate::voice::camera::backgrounds::Backgrounds,
    /// The push-to-talk key.
    pub transmit: Transmit,
    /// The settings' microphone test is running.
    pub mic_test: bool,
    /// The level of the processed microphone signal, while a call or a microphone test
    /// runs; `None` otherwise and before the first report.
    pub input_level: Option<InputLevel>,
    /// What the microphone's noise suppression last did, as the audio engine reported it:
    /// which backend runs, and why a requested one does not. `None` before the first capture.
    pub denoise_status: Option<DenoiseStatus>,
    /// The account whose call this is (spec §8): the one whose connection is in a room
    /// ([`MachineRequest::CallJoined`](crate::machine::MachineRequest::CallJoined)); `None`
    /// while no account's is. The [`Client`](crate::Client) keeps every other account out of
    /// voice while one is in a call or on its way into one (multi-instance plan, Task 25).
    pub owner: Option<AccountKey>,
    /// Deafening muted a microphone that was not muted, so undeafening unmutes it. The
    /// machine's, like the switches: deafening through one account and undeafening through
    /// another gives the microphone back (review of plan Task 6, PR #1343).
    pub unmute_on_undeafen: bool,
    /// A voice message's microphone tap is open (voice messages spec §6.1): the call is
    /// muted on top of the user's own switches, which it never writes. Never persisted.
    pub recording_hold: bool,
    /// Some account's voice message recorder is not idle: there is one recorder app-wide
    /// (spec §5.6). Never persisted.
    pub voice_note_busy: bool,
}

impl MachineVoice {
    /// The output volume in percent, 0–200, from the voice settings.
    pub(crate) fn output_volume_percent(&self) -> u8 {
        self.settings.output_volume
    }

    /// The position of the sensitivity slider, 0–100, from the voice settings.
    pub(crate) fn vad_threshold(&self) -> u8 {
        self.settings.vad_threshold
    }
}

#[cfg(test)]
mod tests {
    use fluxer_proto::GatewayEvent;
    use secrecy::{ExposeSecret, SecretString};

    use super::*;
    use crate::voice::{AudioDevice, AudioEvent, DeviceId, VoiceSettingChange};
    use crate::{ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};

    const WELL_KNOWN: &str = include_str!("../../../../fixtures/rest/well_known.json");
    const LOGIN_OK: &str = include_str!("../../../../fixtures/rest/login_ok.json");
    const READY: &str = include_str!("../../../../fixtures/gateway/ready.json");

    fn new_app() -> App {
        App::new(CoreConfig::new(
            url::Url::parse("https://fluxer.forked.io").expect("instance URL"),
        ))
    }

    fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
        app.apply(CoreEvent::User(action))
    }

    fn log_in(app: &mut App) {
        user(
            app,
            UserAction::SubmitLogin {
                login: "charlie@example.com".to_owned(),
                password: SecretString::from("correct horse"),
            },
        );
        app.apply(CoreEvent::Api(ApiResult::Discover(
            serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
        )));
        app.apply(CoreEvent::Api(ApiResult::Login(
            serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
        )));
        let frame: serde_json::Value = serde_json::from_str(READY).expect("READY fixture");
        let ready =
            GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("READY dispatch");
        app.apply(CoreEvent::Gateway(ready));
    }

    /// The gateway connections `effects` open: (URL, token, `e2ee_capable`).
    fn gateway_connects(effects: &[Effect]) -> Vec<(String, String, bool)> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::ConnectGateway {
                    url,
                    token,
                    e2ee_capable,
                } => Some((
                    url.to_string(),
                    token.expose_secret().to_owned(),
                    *e2ee_capable,
                )),
                _ => None,
            })
            .collect()
    }

    /// A voice setting lives in the machine now; the account's connection still reads it: the
    /// e2ee switch identifies again, as capable, on the same gateway.
    #[test]
    fn voice_settings_change_is_seen_by_the_connection() {
        let mut app = new_app();
        log_in(&mut app);
        let before = app.machine.voice.settings.clone();

        let effects = user(
            &mut app,
            UserAction::SetVoiceSetting(VoiceSettingChange::ExperimentalE2ee(true)),
        );

        assert!(app.machine.voice.settings.experimental_e2ee);
        assert!(!before.experimental_e2ee);
        let connects = gateway_connects(&effects);
        assert_eq!(connects.len(), 1, "{effects:?}");
        assert!(connects[0].2, "identified again as e2ee capable");
    }

    /// The devices, the settings and the switches belong to the machine: an account logging
    /// out leaves them as they were.
    #[test]
    fn account_logout_keeps_machine_voice() {
        let mut app = new_app();
        log_in(&mut app);
        let listed = AudioDevices {
            inputs: vec![AudioDevice {
                id: DeviceId("usb-mic".to_owned()),
                name: "USB microphone".to_owned(),
                is_default: true,
            }],
            outputs: vec![AudioDevice {
                id: DeviceId("speakers".to_owned()),
                name: "Speakers".to_owned(),
                is_default: true,
            }],
        };
        app.apply(CoreEvent::Audio(AudioEvent::Devices(listed.clone())));
        user(
            &mut app,
            UserAction::SetVoiceSetting(VoiceSettingChange::OutputVolume(80)),
        );
        user(&mut app, UserAction::ToggleSelfMute);
        let settings = app.machine.voice.settings.clone();
        let local = app.machine.voice.local;
        assert!(local.self_mute);
        assert_eq!(settings.output_volume, 80);

        user(&mut app, UserAction::Logout);

        assert!(app.session.user().is_none());
        assert_eq!(app.machine.voice.devices, listed);
        assert_eq!(app.machine.voice.settings, settings);
        assert_eq!(app.machine.voice.local, local);
        assert_eq!(app.machine.voice.owner, None);
    }
}

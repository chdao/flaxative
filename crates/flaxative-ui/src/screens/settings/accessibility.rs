//! Settings → Accessibility (Settings spec §3.2 rows 52–55, 58, 60, 62–67, §10): the
//! sections the original draws in this order (`T/AccessibilityTab.tsx:346-379`) that apply
//! here. "Screen reader" and "Text to speech" are not shown (spec §4.2: later, with
//! screen-reader support and Read aloud).
//!
//! ```text
//! Visual      Saturation (↺)                                  `VisualTab.tsx`
//!             [==========================o]  0% … 100%
//!             Always underline links                    [ ]
//!             Dim strikethrough text                    [x]
//!             Show member name styles                   [x]  (Flaxative)
//!             Show community tags                       [x]  (Flaxative, #1530)
//!             DM message previews  ( ) All messages / ( ) Unread DMs only / ( ) None
//! Keyboard    Show focus ring on chat text area         [x]  `KeyboardTab.tsx`
//!             Confirm before starting calls             [x]
//! Animation   (the reduced-motion note)                      `AnimationTab.tsx`
//!             Play animated emojis                      [x]
//!             Automatically play GIFs when Fluxer is focused [x]
//!             Play GIFs in the GIF picker               [x]
//!             Sticker animations ( ) Always / On interaction / Never
//! Motion      Sync reduced motion setting with system   [x]  `MotionTab.tsx`
//!             Reduce motion                             [ ]
//!             Stay fully interactive when unfocused     [ ]
//! ```
//!
//! The keyboard mode's two switches ("Escape key exits keyboard mode", "Show context menu
//! keybinds") wait for the keyboard mode (spec row 59); "Join P2P calls without asking" does
//! not apply (row 61). The saturation slider sends its value when it is let go, as the zoom
//! slider does; the theme is repainted from the store then. The animation switches write
//! the account's members and, under reduced motion, this machine's "keep" switches
//! (`flaxative_core::settings::accessibility::*_request`); the Motion switches are this
//! machine's (`[accessibility]`). What the system says about reduced motion is
//! `screens::main::media::system_reduced_motion`: without an answer the sync switch is
//! off and disabled with [`SYNC_UNAVAILABLE`].

use flaxative_core::read_aloud::locale::{english_accent, resolve_voice, speech_locale};
use flaxative_core::read_aloud::machine::{NaturalFailure, NaturalState, ReadAloudAction};
use flaxative_core::read_aloud::settings::{TTS_RATES, snap_rate};
use flaxative_core::read_aloud::voices::NarratorVoice;
use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::accessibility::{self as rules, MotionWrite, StickerAnimation};
use flaxative_core::settings::appearance::AppearanceAction;
use flaxative_core::settings::local::LocalChange;
use flaxative_core::settings::queue::PrefsChange;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::prefs::DmPreview;
use iced::widget::{Column, column, container, row, slider as iced_slider, text, toggler};
use iced::{Fill, Padding, Pixels};

use super::notifications::form_row;
use super::section;
use crate::Element;
use crate::screens::main::media;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::{DARK, Theme, palette};
use crate::widgets::form::{Choice, dropdown, radio_group};
use crate::widgets::slider;

// --- Strings (`fluxer_app/src/features/…`, recorded with their lines in the PR) -----------

/// `VISUAL_DESCRIPTOR` (`user/utils/UserMessageDescriptors.ts:134-135`).
pub const VISUAL: &str = msg!("Visual");
/// The Text-to-speech section (read aloud Task 15, `AccessibilityTab.tsx:290-330`,
/// `NaturalVoiceSettings.tsx`); the strings word for word.
pub const TEXT_TO_SPEECH: &str = msg!("Text-to-speech");
pub const SPEECH_PLAYBACK_SPEED: &str = msg!("Speech playback speed");
pub const SPEECH_PLAYBACK_SPEED_DESCRIPTION: &str = msg!("Choose a speed for spoken text.");
pub const NATURAL_VOICE: &str = msg!("Natural voice");
pub const NATURAL_VOICE_DESCRIPTION: &str = msg!(
    "Read messages aloud with a lifelike voice that runs on this device. The voice model (92 MB) downloads the first time it is needed."
);
pub const NARRATOR_VOICE: &str = msg!("Narrator voice");
pub const DOWNLOAD_FAILED: &str =
    msg!("The voice model couldn't be downloaded, so your system voice is used for now.");
pub const NO_DISK_SPACE: &str = msg!(
    "There isn't enough free disk space to download the voice model, so your system voice is used for now."
);
pub const NOT_IN_YOUR_LANGUAGE: &str =
    msg!("Natural voices aren't available in your language yet, so your system voice is used.");
pub const COULD_NOT_START: &str = msg!("The natural voice couldn't start on this device.");
pub const PLAY_SAMPLE: &str = msg!("Play sample");
pub const SILENCE_SAMPLE: &str = msg!("Silence sample");
pub const SAMPLE_DESCRIPTION: &str = msg!("Hear the sample line spoken at your chosen speed.");

/// "Downloading the voice model… {N}%".
#[must_use]
pub fn downloading(percent: u8) -> String {
    tf!(
        msg!("Downloading the voice model… {percent}%"),
        percent = percent
    )
}
/// `KEYBOARD_2_DESCRIPTOR` (`settings_utils/section_registry/SharedDescriptors.ts:809-810`).
pub const KEYBOARD: &str = msg!("Keyboard");
/// `ANIMATION_DESCRIPTOR` (`SharedDescriptors.ts:804-805`).
pub const ANIMATION: &str = msg!("Animation");
/// `MOTION_DESCRIPTOR` (`SharedDescriptors.ts:774-775`).
pub const MOTION: &str = msg!("Motion");

/// `VisualTab.tsx:99`.
pub const SATURATION: &str = msg!("Saturation");
/// `RESET_SLIDER_TO_DEFAULT_VALUE_DESCRIPTOR` (`ui/components/Slider.tsx:24-25`).
pub const RESET_SLIDER: &str = msg!("Reset slider to default value");
/// `ALWAYS_UNDERLINE_LINKS_DESCRIPTOR` (`UserMessageDescriptors.ts:347-348`).
pub const ALWAYS_UNDERLINE_LINKS: &str = msg!("Always underline links");
/// `DIM_STRIKETHROUGH_TEXT_DESCRIPTOR` (`SharedDescriptors.ts:84-85`).
pub const DIM_STRIKETHROUGH_TEXT: &str = msg!("Dim strikethrough text");
/// New string (member cosmetics spec §5.9, Q12; plan Task 33, Decision 9): Flaxative's own
/// switch for the banners behind member-list rows and members' name fonts, this machine's
/// `[accessibility] show_member_name_styles` (on by default). The original has no such row.
pub const SHOW_MEMBER_NAME_STYLES: &str = msg!("Show member name styles");
/// Its line under it (UI review finding 14).
pub const SHOW_MEMBER_NAME_STYLES_DESCRIPTION: &str =
    msg!("Banners behind names and custom name fonts in the member list.");
/// New string (community tags, #1530): Flaxative's switch for the tag chips after members'
/// names, this machine's `[accessibility] show_community_tags` (on by default).
pub const SHOW_COMMUNITY_TAGS: &str = msg!("Show community tags");
/// Its line under it.
pub const SHOW_COMMUNITY_TAGS_DESCRIPTION: &str =
    msg!("The small community tag after members' names, everywhere they are shown.");
/// `VisualTab.tsx:138`.
pub const DM_MESSAGE_PREVIEWS: &str = msg!("DM message previews");
/// The three choices (`VisualTab.tsx:27-47`; "None" is `SUMMARY_NONE_DESCRIPTOR`,
/// `UserMessageDescriptors.ts:342-343`).
pub const ALL_MESSAGES: &str = msg!("All messages");
pub const ALL_MESSAGES_DESCRIPTION: &str = msg!("Show message previews for all DM conversations");
pub const UNREAD_DMS_ONLY: &str = msg!("Unread DMs only");
pub const UNREAD_DMS_ONLY_DESCRIPTION: &str =
    msg!("Only show message previews for DMs with unread messages");
pub const NONE: &str = msg!("None");
pub const NONE_DESCRIPTION: &str = msg!("Don't show message previews in the DM list");

/// `SHOW_FOCUS_RING_ON_CHAT_TEXTAREA_DESCRIPTOR` (`UserMessageDescriptors.ts:307-308`).
pub const SHOW_FOCUS_RING: &str = msg!("Show focus ring on chat text area");
/// `CONFIRM_BEFORE_STARTING_CALLS_DESCRIPTOR` (`UserMessageDescriptors.ts:322-323`).
pub const CONFIRM_BEFORE_STARTING_CALLS: &str = msg!("Confirm before starting calls");

/// `AnimationTab.tsx:85-86`, above the switches while motion is reduced.
pub const REDUCED_MOTION_NOTE: &str = msg!(
    "Reduced motion is on, so content animations are paused by default. You can still turn any of these back on to keep them playing."
);
/// `AnimationTab.tsx:49`.
pub const PLAY_ANIMATED_EMOJIS: &str = msg!("Play animated emojis");
/// `AnimationTab.tsx:57` with `{productName}` (`RuntimeConfig.productName`).
pub const AUTOPLAY_GIFS: &str = msg!("Automatically play GIFs when Fluxer is focused");
/// `AnimationTab.tsx:69`, `:73` (the desktop description).
pub const PLAY_GIFS_IN_PICKER: &str = msg!("Play GIFs in the GIF picker");
pub const PLAY_GIFS_IN_PICKER_DESCRIPTION: &str =
    msg!("When off, GIFs in the picker show a still frame until you hover over them.");
/// `AnimationTab.tsx:210`.
pub const STICKER_ANIMATIONS: &str = msg!("Sticker animations");
/// The three choices (`AnimationTab.tsx:20-47`, the desktop descriptions).
pub const ALWAYS_ANIMATE: &str = msg!("Always animate");
pub const ALWAYS_ANIMATE_DESCRIPTION: &str = msg!("Stickers will always animate");
pub const ANIMATE_ON_INTERACTION: &str = msg!("Animate on interaction");
pub const ANIMATE_ON_INTERACTION_DESCRIPTION: &str =
    msg!("Stickers will animate when you hover or interact with them");
pub const NEVER_ANIMATE: &str = msg!("Never animate");
pub const NEVER_ANIMATE_DESCRIPTION: &str = msg!("Stickers will never animate");
/// The switches' descriptions under reduced motion (`AnimationTab.tsx:89-108`).
pub const PLAYING_DESPITE_REDUCED_MOTION: &str = msg!("Playing despite reduced motion.");
pub const EMOJI_PAUSED: &str =
    msg!("Paused by reduced motion. Turn on to keep animated emojis playing.");
pub const GIF_PAUSED: &str = msg!("Paused by reduced motion. Turn on to keep GIFs playing.");
pub const STICKERS_DESPITE_REDUCED_MOTION: &str = msg!("Always animating despite reduced motion.");
pub const STICKERS_REDUCED_MOTION_HINT: &str = msg!(
    "With reduced motion on, stickers only animate on interaction. Choose \"Always animate\" to override."
);

/// `SYNC_REDUCED_MOTION_SETTING_WITH_SYSTEM_DESCRIPTOR` (`UserMessageDescriptors.ts:327-328`)
/// and its description (`MotionTab.tsx:248`).
pub const SYNC_REDUCED_MOTION: &str = msg!("Sync reduced motion setting with system");
pub const SYNC_REDUCED_MOTION_DESCRIPTION: &str =
    msg!("Use this device's system reduced motion preference, or customize it below.");
/// New string (Settings spec §10.2): the sync switch's description where the desktop does
/// not report whether to reduce motion (macOS, a settings portal without the key, no portal;
/// the readers are `flaxative-platform`'s `appearance`, #1234).
pub const SYNC_UNAVAILABLE: &str =
    msg!("Your desktop does not report a reduced motion preference, so use the switch below.");
/// `MotionTab.tsx:252` and its descriptions (`:256`, `:260`, `:264`).
pub const REDUCE_MOTION: &str = msg!("Reduce motion");
pub const REDUCE_MOTION_SYSTEM: &str =
    msg!("Disable animations and transitions. Currently controlled by your system setting.");
pub const REDUCE_MOTION_MANUAL: &str =
    msg!("Disable animations and transitions throughout the app.");
pub const CONTENT_ANIMATIONS_HINT: &str =
    msg!("Animated emojis, GIFs and stickers stay under your control in the Animation tab.");
/// `STAY_FULLY_INTERACTIVE_WHEN_UNFOCUSED_DESCRIPTOR` and its description
/// (`UserMessageDescriptors.ts:332-338`).
pub const STAY_INTERACTIVE: &str = msg!("Stay fully interactive when unfocused");
pub const STAY_INTERACTIVE_DESCRIPTION: &str = msg!(
    "Keep animations, GIF playback, hover effects, and tooltips running while the window is unfocused."
);

/// The saturation slider's markers (`VisualTab.tsx:116`), in percent.
pub const SATURATION_MARKERS: [u8; 11] = [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100];

/// `.sliderLabel { font-size: 0.875rem; font-weight: 500 }` and the form's line.
const LABEL_SIZE: f32 = 14.0;
const LINE: f32 = 20.0;
/// `.slider { --slider-control-height: 1.625rem }`.
const CONTROL_HEIGHT: f32 = 26.0;
/// `.sliderTitleRow { gap: 0.5rem }`.
const TITLE_GAP: f32 = 8.0;

// --- Model --------------------------------------------------------------------------------

/// "Visual".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisualModel {
    /// "Saturation", in percent (the synced factor × 100, rounded).
    pub saturation: u8,
    pub underline_links: bool,
    pub dim_strikethrough: bool,
    /// "Show member name styles": this machine's switch (member cosmetics plan Task 33).
    pub show_member_name_styles: bool,
    /// "Show community tags": this machine's switch (#1530); `None` (no switch) where the
    /// server has no community tags ([`App::guild_tags_shown`]).
    pub show_community_tags: Option<bool>,
    pub dm_preview: DmPreview,
}

/// "Keyboard": the two switches that act on something here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyboardModel {
    pub focus_ring: bool,
    pub confirm_calls: bool,
}

/// "Animation", as `resolveMotionPreferencesModel` gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the original's switches, one field each"
)]
pub struct AnimationModel {
    /// Reduced motion is on: the note, and the switches' descriptions.
    pub reduced_motion: bool,
    /// `effectiveAnimateEmoji`.
    pub animate_emoji: bool,
    pub emoji_description: Option<&'static str>,
    /// `effectiveGifAutoPlay`.
    pub gif_auto_play: bool,
    pub gif_description: Option<&'static str>,
    /// "Play GIFs in the GIF picker".
    pub gif_picker: bool,
    /// `effectiveAnimateStickers`.
    pub stickers: StickerAnimation,
    pub sticker_description: Option<&'static str>,
}

/// "Motion".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the original's switches, one field each"
)]
pub struct MotionModel {
    /// "Sync reduced motion setting with system" as shown: off while the system does not
    /// answer.
    pub sync: bool,
    /// The system answers: without it the sync switch is disabled with [`SYNC_UNAVAILABLE`].
    pub sync_available: bool,
    /// "Reduce motion" as shown: the system's while syncing, else the manual switch.
    pub reduce_motion: bool,
    /// Motion is reduced now (the extra hint of the description).
    pub active: bool,
    pub stay_interactive: bool,
}

/// The natural voice's status line under its switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TtsStatus {
    Downloading(u8),
    DownloadFailed,
    NoDiskSpace,
    CouldNotStart,
    NotInYourLanguage,
}

impl TtsStatus {
    /// The line, word for word.
    #[must_use]
    pub fn text(self) -> String {
        match self {
            Self::Downloading(percent) => downloading(percent),
            Self::DownloadFailed => t(DOWNLOAD_FAILED).to_owned(),
            Self::NoDiskSpace => t(NO_DISK_SPACE).to_owned(),
            Self::CouldNotStart => t(COULD_NOT_START).to_owned(),
            Self::NotInYourLanguage => t(NOT_IN_YOUR_LANGUAGE).to_owned(),
        }
    }
}

/// The Text-to-speech section's model (read aloud spec §10.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TtsModel {
    /// The index of the shown speed in `TTS_RATES` (the synced rate, snapped).
    pub rate: usize,
    pub natural_voice: bool,
    /// The narrator combobox's choice, when it shows (natural voice on, English locale).
    pub narrator: Option<NarratorVoice>,
    pub status: Option<TtsStatus>,
    pub sample_playing: bool,
}

/// One built section of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessibilityPanel {
    Tts(TtsModel),
    Visual(VisualModel),
    Keyboard(KeyboardModel),
    Animation(AnimationModel),
    Motion(MotionModel),
}

/// Whether `section` of the Accessibility tab is not shown: "Screen reader" (spec §4.2).
/// "Text-to-speech" is built since read aloud Task 15.
#[must_use]
pub fn folded(tab: flaxative_core::SettingsTab, section: &str) -> bool {
    tab == flaxative_core::SettingsTab::Accessibility && section == "screen-reader"
}

/// The Text-to-speech section's model: the speed, the natural voice, the narrator when the
/// shown account speaks English, the status line, the sample's button.
#[must_use]
pub fn tts_model(app: &App) -> TtsModel {
    let values = settings_pages::accessibility(app);
    let rate = TTS_RATES
        .iter()
        .position(|preset| (preset - snap_rate(values.tts_rate)).abs() < f64::EPSILON)
        .unwrap_or(2);
    let local = app
        .machine
        .settings
        .as_ref()
        .map(|settings| settings.read_aloud)
        .unwrap_or_default();
    let locale = speech_locale(&app.session);
    let english = english_accent(&locale).is_some();
    let narrator = (local.natural_voice && english)
        .then(|| resolve_voice(&locale, local.narrator_voice))
        .flatten();
    let status = if !local.natural_voice {
        None
    } else if !english {
        Some(TtsStatus::NotInYourLanguage)
    } else {
        match app.machine.read_aloud.natural() {
            NaturalState::Fetching { done, total } if *total > 0 => {
                // At most 100, so it fits.
                let percent = (done.saturating_mul(100) / total).min(100) as u8;
                Some(TtsStatus::Downloading(percent))
            }
            NaturalState::Fetching { .. } => Some(TtsStatus::Downloading(0)),
            NaturalState::Failed { why, .. } => Some(match why {
                NaturalFailure::Download => TtsStatus::DownloadFailed,
                NaturalFailure::DiskSpace => TtsStatus::NoDiskSpace,
                NaturalFailure::Runtime => TtsStatus::CouldNotStart,
            }),
            NaturalState::Off
            | NaturalState::Idle
            | NaturalState::Loading
            | NaturalState::Ready => None,
        }
    };
    TtsModel {
        rate,
        natural_voice: local.natural_voice,
        narrator,
        status,
        sample_playing: app.machine.read_aloud.sample_playing(),
    }
}

/// The saturation factor as the slider shows it, in percent.
fn percent(factor: f64) -> u8 {
    let factor = if factor.is_finite() {
        factor.clamp(0.0, 1.0)
    } else {
        1.0
    };
    // Clamped to 0–100 first.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0–100"
    )]
    let percent = (factor * 100.0).round() as u8;
    percent
}

/// The Animation section's model (`AnimationTabContent`).
#[must_use]
pub fn animation_model(app: &App) -> AnimationModel {
    let motion = media::motion(app);
    let values = settings_pages::accessibility(app);
    let reduced = motion.reduced_motion;
    let paused = |overrides: bool, paused: &'static str| {
        if overrides {
            Some(PLAYING_DESPITE_REDUCED_MOTION)
        } else if reduced {
            Some(paused)
        } else {
            None
        }
    };
    AnimationModel {
        reduced_motion: reduced,
        animate_emoji: motion.animate_emoji,
        emoji_description: paused(motion.emoji_overrides_reduced_motion, EMOJI_PAUSED),
        gif_auto_play: motion.gif_auto_play,
        gif_description: paused(motion.gif_overrides_reduced_motion, GIF_PAUSED),
        gif_picker: values.animate_gif_picker,
        stickers: motion.animate_stickers,
        sticker_description: if motion.sticker_overrides_reduced_motion {
            Some(STICKERS_DESPITE_REDUCED_MOTION)
        } else if reduced {
            Some(STICKERS_REDUCED_MOTION_HINT)
        } else {
            None
        },
    }
}

/// The Motion section's model (`MotionTabContent`).
#[must_use]
pub fn motion_model(app: &App) -> MotionModel {
    let reduced = settings_pages::reduced_motion(app, media::system_reduced_motion());
    let local = settings_pages::accessibility_local(app);
    MotionModel {
        sync: reduced.syncing,
        sync_available: reduced.sync_available,
        reduce_motion: if reduced.syncing {
            reduced.active
        } else {
            local.reduced_motion
        },
        active: reduced.active,
        stay_interactive: settings_pages::accessibility(app).stay_interactive_when_unfocused,
    }
}

/// The panel of the Accessibility section `id`, when it is built.
#[must_use]
pub fn model(app: &App, id: &str) -> Option<AccessibilityPanel> {
    let values = settings_pages::accessibility(app);
    Some(match id {
        "tts" => AccessibilityPanel::Tts(tts_model(app)),
        "visual" => AccessibilityPanel::Visual(VisualModel {
            // The window's saturation: the appearance account's (#1391).
            saturation: percent(settings_pages::appearance(app).saturation_factor),
            underline_links: values.always_underline_links,
            dim_strikethrough: values.dim_strikethrough_text,
            show_member_name_styles: settings_pages::accessibility_local(app)
                .show_member_name_styles,
            show_community_tags: app
                .guild_tags_shown()
                .then(|| settings_pages::accessibility_local(app).show_community_tags),
            dm_preview: values.dm_message_preview_mode,
        }),
        "keyboard" => AccessibilityPanel::Keyboard(KeyboardModel {
            focus_ring: values.show_textarea_focus_ring,
            confirm_calls: values.confirm_before_starting_calls,
        }),
        "animation" => AccessibilityPanel::Animation(animation_model(app)),
        "motion" => AccessibilityPanel::Motion(motion_model(app)),
        _ => return None,
    })
}

// --- Messages -----------------------------------------------------------------------------

/// What the user did on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// The saturation slider is being dragged to this value, in percent.
    Saturation(u8),
    /// The saturation slider was let go.
    SaturationReleased,
    /// The saturation slider's reset.
    SaturationReset,
    UnderlineLinks(bool),
    DimStrikethrough(bool),
    /// "Show member name styles" (member cosmetics plan Task 33).
    ShowMemberNameStyles(bool),
    /// "Show community tags" (#1530).
    ShowCommunityTags(bool),
    DmPreview(DmPreview),
    FocusRing(bool),
    ConfirmCalls(bool),
    AnimateEmoji(bool),
    GifAutoPlay(bool),
    GifPicker(bool),
    Stickers(StickerAnimation),
    SyncReducedMotion(bool),
    ReduceMotion(bool),
    StayInteractive(bool),
    /// "Speech playback speed": the index of a preset in `TTS_RATES`.
    TtsRate(usize),
    /// "Natural voice".
    NaturalVoice(bool),
    /// "Narrator voice".
    Narrator(NarratorVoice),
    /// "Play sample".
    PlaySample,
    /// "Silence sample".
    StopSample,
}

/// What the page keeps itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The saturation slider's value while it is dragged, in percent.
    pub saturation_drag: Option<u8>,
}

/// Takes in what `message` changes of the page's own state; called before [`update`].
pub fn apply_local(state: &mut State, message: Message) {
    match message {
        Message::Saturation(value) => state.saturation_drag = Some(value.min(100)),
        Message::SaturationReset => state.saturation_drag = None,
        _ => {}
    }
}

/// The store's actions for `message`, in order; empty when it changes nothing.
#[must_use]
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let settings = |action| vec![UserAction::Settings(action)];
    let prefs = |change| settings(SettingsAction::WritePrefs(vec![change]));
    let local = |change| settings(SettingsAction::Local(change));
    // What changes how the window draws is the appearance account's (#1391; multi-instance
    // plan decision 11): the pick goes to it, whichever account is in front.
    let saturation = |factor| {
        settings(SettingsAction::Appearance(AppearanceAction::SetSaturation(
            factor,
        )))
    };
    let inputs = || settings_pages::motion_inputs(app, media::system_reduced_motion());
    match message {
        Message::Saturation(_) => Vec::new(),
        Message::SaturationReleased => {
            let Some(value) = state.saturation_drag.take() else {
                return Vec::new();
            };
            if value == percent(settings_pages::appearance(app).saturation_factor) {
                return Vec::new();
            }
            saturation(f64::from(value) / 100.0)
        }
        Message::SaturationReset => saturation(1.0),
        Message::UnderlineLinks(on) => prefs(PrefsChange::AlwaysUnderlineLinks(on)),
        Message::DimStrikethrough(on) => prefs(PrefsChange::DimStrikethroughText(on)),
        // This machine's, written at once (member cosmetics plan Task 23).
        Message::ShowMemberNameStyles(on) => vec![UserAction::SetShowMemberNameStyles(on)],
        Message::ShowCommunityTags(on) => vec![UserAction::SetShowCommunityTags(on)],
        Message::DmPreview(mode) => prefs(PrefsChange::DmMessagePreviewMode(mode.into())),
        Message::FocusRing(on) => prefs(PrefsChange::ShowTextareaFocusRing(on)),
        Message::ConfirmCalls(on) => prefs(PrefsChange::ConfirmBeforeStartingCalls(on)),
        Message::AnimateEmoji(on) => motion_write(&rules::animate_emoji_request(inputs(), on)),
        Message::GifAutoPlay(on) => motion_write(&rules::gif_auto_play_request(inputs(), on)),
        Message::GifPicker(on) => prefs(PrefsChange::AnimateGifPicker(on)),
        Message::Stickers(value) => motion_write(&rules::animate_stickers_request(inputs(), value)),
        Message::SyncReducedMotion(on) => {
            if media::system_reduced_motion().is_none() {
                // Disabled: the system does not answer.
                return Vec::new();
            }
            local(LocalChange::SyncReducedMotion(on))
        }
        Message::ReduceMotion(on) => {
            let reduced = settings_pages::reduced_motion(app, media::system_reduced_motion());
            if reduced.syncing {
                // Disabled while the system's setting decides.
                return Vec::new();
            }
            local(LocalChange::ReducedMotion(on))
        }
        Message::StayInteractive(on) => prefs(PrefsChange::StayInteractiveWhenUnfocused(on)),
        // Read aloud (Task 15): written only when it changes.
        Message::TtsRate(index) => match TTS_RATES.get(index) {
            Some(rate) if index != tts_model(app).rate => prefs(PrefsChange::TtsRate(*rate)),
            _ => Vec::new(),
        },
        Message::NaturalVoice(on) => local(LocalChange::NaturalVoice(on)),
        Message::Narrator(voice) => local(LocalChange::NarratorVoice(Some(voice))),
        Message::PlaySample => vec![UserAction::ReadAloud(ReadAloudAction::PlaySample)],
        Message::StopSample => vec![UserAction::ReadAloud(ReadAloudAction::StopSample)],
    }
}

/// What an animation switch writes: the account's members (one `Write`, when any) and this
/// machine's "keep" switches (one `Local` each).
fn motion_write(write: &MotionWrite) -> Vec<UserAction> {
    let patch = write.patch();
    let mut actions = Vec::new();
    if patch.animate_emoji.is_some()
        || patch.gif_auto_play.is_some()
        || patch.animate_stickers.is_some()
    {
        actions.push(UserAction::Settings(SettingsAction::Write(Box::new(patch))));
    }
    let keeps = [
        write.keep_emoji.map(LocalChange::KeepAnimatedEmoji),
        write.keep_gif.map(LocalChange::KeepGifAutoPlay),
        write.keep_stickers.map(LocalChange::KeepStickerAnimation),
    ];
    actions.extend(
        keeps
            .into_iter()
            .flatten()
            .map(|change| UserAction::Settings(SettingsAction::Local(change))),
    );
    actions
}

// --- View ---------------------------------------------------------------------------------

/// Draws `panel`.
pub fn view<'a>(panel: &AccessibilityPanel, state: &State) -> Element<'a, Message> {
    match panel {
        AccessibilityPanel::Tts(tts) => tts_view(tts),
        AccessibilityPanel::Visual(visual) => visual_view(visual, state),
        AccessibilityPanel::Keyboard(keyboard) => section(
            t(KEYBOARD),
            None,
            Some(
                column![
                    switch(
                        t(SHOW_FOCUS_RING),
                        None,
                        keyboard.focus_ring,
                        Some(Message::FocusRing)
                    ),
                    switch(
                        t(CONFIRM_BEFORE_STARTING_CALLS),
                        None,
                        keyboard.confirm_calls,
                        Some(Message::ConfirmCalls)
                    ),
                ]
                .into(),
            ),
        ),
        AccessibilityPanel::Animation(animation) => animation_view(animation),
        AccessibilityPanel::Motion(motion) => motion_view(motion),
    }
}

/// "Text-to-speech" (`AccessibilityTab.tsx:290-330`): the speed, the natural voice with its
/// narrator and status line, the sample.
fn tts_view<'a>(tts: &TtsModel) -> Element<'a, Message> {
    let rates: Vec<Choice<usize>> = TTS_RATES
        .iter()
        .enumerate()
        .map(|(index, rate)| Choice::new(index, format!("x{rate:.1}")))
        .collect();
    let mut content = Column::new()
        .spacing(DARK.spacing.s4)
        .width(Fill)
        .push(form_row(
            t(SPEECH_PLAYBACK_SPEED),
            Some(t(SPEECH_PLAYBACK_SPEED_DESCRIPTION)),
            dropdown(&rates, &tts.rate, TTS_RATE_WIDTH, Message::TtsRate),
        ))
        .push(switch(
            t(NATURAL_VOICE),
            Some(t(NATURAL_VOICE_DESCRIPTION)),
            tts.natural_voice,
            Some(Message::NaturalVoice),
        ));
    if let Some(chosen) = tts.narrator {
        let voices: Vec<Choice<NarratorVoice>> = NarratorVoice::ALL
            .into_iter()
            .map(|voice| Choice::new(voice, voice.label()))
            .collect();
        content = content.push(form_row(
            t(NARRATOR_VOICE),
            None,
            dropdown(&voices, &chosen, NARRATOR_WIDTH, Message::Narrator),
        ));
    }
    if let Some(status) = tts.status {
        content = content.push(note(&status.text()));
    }
    let (label, message) = if tts.sample_playing {
        (SILENCE_SAMPLE, Message::StopSample)
    } else {
        (PLAY_SAMPLE, Message::PlaySample)
    };
    let label = t(label);
    let sample = iced::widget::button(text(label.to_owned()).size(LABEL_SIZE))
        .on_press(message)
        .style(palette::button::secondary);
    content = content.push(form_row(label, Some(t(SAMPLE_DESCRIPTION)), sample.into()));
    section(t(TEXT_TO_SPEECH), None, Some(content.into()))
}

/// The speed combobox's width.
const TTS_RATE_WIDTH: f32 = 120.0;
/// The narrator combobox's width.
const NARRATOR_WIDTH: f32 = 280.0;

/// A form `Switch`: label, description, the switch; inert when `on_toggle` is `None`.
fn switch<'a>(
    label: &str,
    description: Option<&str>,
    on: bool,
    on_toggle: Option<fn(bool) -> Message>,
) -> Element<'a, Message> {
    let control = toggler(on)
        .size(20)
        .on_toggle_maybe(on_toggle)
        .style(palette::toggler::form);
    form_row(label, description, control.into())
}

/// A label in the form's medium weight (`.sliderLabel`, `.radioLabel`).
fn label<'a>(content: &str) -> iced::widget::Text<'a, Theme> {
    text(content.to_owned())
        .size(LABEL_SIZE)
        .line_height(Pixels(LINE))
        .font(FONT_SANS_MEDIUM)
}

/// A paragraph in `--text-primary-muted` (`.radioDescription`, `.reducedMotionNote`).
fn note<'a>(content: &str) -> Element<'a, Message> {
    text(content.to_owned())
        .size(LABEL_SIZE)
        .line_height(Pixels(LINE))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        })
        .into()
}

/// "Visual": the saturation slider, the three switches, "DM message previews".
fn visual_view<'a>(visual: &VisualModel, state: &State) -> Element<'a, Message> {
    let shown = state.saturation_drag.unwrap_or(visual.saturation);
    let mut title = row![label(t(SATURATION))]
        .spacing(TITLE_GAP)
        .height(slider::RESET_SLOT)
        .align_y(iced::Center);
    if visual.saturation != 100 || shown != 100 {
        title = title.push(slider::reset_button(
            Message::SaturationReset,
            t(RESET_SLIDER),
        ));
    }
    let track = iced_slider(0..=100u8, shown, Message::Saturation)
        .on_release(Message::SaturationReleased)
        .step(1u8)
        .width(Fill)
        .height(CONTROL_HEIGHT);
    let marks = slider::marks(
        SATURATION_MARKERS
            .iter()
            .map(|marker| (u32::from(*marker), format!("{marker}%")))
            .collect(),
        0,
        100,
        100,
        true,
    );
    let previews = column![
        label(t(DM_MESSAGE_PREVIEWS)),
        radio_group(
            &[
                (
                    DmPreview::All,
                    t(ALL_MESSAGES),
                    Some(t(ALL_MESSAGES_DESCRIPTION))
                ),
                (
                    DmPreview::UnreadOnly,
                    t(UNREAD_DMS_ONLY),
                    Some(t(UNREAD_DMS_ONLY_DESCRIPTION))
                ),
                (DmPreview::Never, t(NONE), Some(t(NONE_DESCRIPTION))),
            ],
            Some(visual.dm_preview),
            Message::DmPreview,
        ),
    ]
    .spacing(DARK.spacing.s3);
    let content = Column::new()
        // `.sliderSection { margin-bottom: 0.5rem }` before the switches.
        .push(
            container(column![title, column![track, marks].width(Fill)].spacing(TITLE_GAP))
                .padding(Padding {
                    bottom: DARK.spacing.s2,
                    ..Padding::ZERO
                }),
        )
        .push(switch(
            t(ALWAYS_UNDERLINE_LINKS),
            None,
            visual.underline_links,
            Some(Message::UnderlineLinks),
        ))
        .push(switch(
            t(DIM_STRIKETHROUGH_TEXT),
            None,
            visual.dim_strikethrough,
            Some(Message::DimStrikethrough),
        ))
        .push(switch(
            t(SHOW_MEMBER_NAME_STYLES),
            Some(t(SHOW_MEMBER_NAME_STYLES_DESCRIPTION)),
            visual.show_member_name_styles,
            Some(Message::ShowMemberNameStyles),
        ));
    // Only where the server has community tags (#1530).
    let content = match visual.show_community_tags {
        Some(on) => content.push(switch(
            t(SHOW_COMMUNITY_TAGS),
            Some(t(SHOW_COMMUNITY_TAGS_DESCRIPTION)),
            on,
            Some(Message::ShowCommunityTags),
        )),
        None => content,
    };
    let content = content
        .push(container(previews).padding(Padding {
            top: DARK.spacing.s4,
            ..Padding::ZERO
        }))
        .width(Fill);
    section(t(VISUAL), None, Some(content.into()))
}

/// "Animation" (`AnimationTabContent`, desktop).
fn animation_view<'a>(animation: &AnimationModel) -> Element<'a, Message> {
    let mut content = Column::new().width(Fill);
    if animation.reduced_motion {
        content = content.push(container(note(t(REDUCED_MOTION_NOTE))).padding(Padding {
            bottom: DARK.spacing.s2,
            ..Padding::ZERO
        }));
    }
    let mut stickers = column![label(t(STICKER_ANIMATIONS))].spacing(DARK.spacing.s1);
    if let Some(description) = animation.sticker_description {
        stickers = stickers.push(note(t(description)));
    }
    let stickers = column![
        stickers,
        radio_group(
            &[
                (
                    StickerAnimation::Always,
                    t(ALWAYS_ANIMATE),
                    Some(t(ALWAYS_ANIMATE_DESCRIPTION))
                ),
                (
                    StickerAnimation::OnInteraction,
                    t(ANIMATE_ON_INTERACTION),
                    Some(t(ANIMATE_ON_INTERACTION_DESCRIPTION))
                ),
                (
                    StickerAnimation::Never,
                    t(NEVER_ANIMATE),
                    Some(t(NEVER_ANIMATE_DESCRIPTION))
                ),
            ],
            Some(animation.stickers),
            Message::Stickers,
        ),
    ]
    .spacing(DARK.spacing.s3);
    content = content
        .push(switch(
            t(PLAY_ANIMATED_EMOJIS),
            animation.emoji_description.map(t),
            animation.animate_emoji,
            Some(Message::AnimateEmoji),
        ))
        .push(switch(
            t(AUTOPLAY_GIFS),
            animation.gif_description.map(t),
            animation.gif_auto_play,
            Some(Message::GifAutoPlay),
        ))
        .push(switch(
            t(PLAY_GIFS_IN_PICKER),
            Some(t(PLAY_GIFS_IN_PICKER_DESCRIPTION)),
            animation.gif_picker,
            Some(Message::GifPicker),
        ))
        .push(container(stickers).padding(Padding {
            top: DARK.spacing.s4,
            ..Padding::ZERO
        }));
    section(t(ANIMATION), None, Some(content.into()))
}

/// "Motion" (`MotionTabContent`).
fn motion_view<'a>(motion: &MotionModel) -> Element<'a, Message> {
    let sync = if motion.sync_available {
        switch(
            t(SYNC_REDUCED_MOTION),
            Some(t(SYNC_REDUCED_MOTION_DESCRIPTION)),
            motion.sync,
            Some(Message::SyncReducedMotion),
        )
    } else {
        switch(
            t(SYNC_REDUCED_MOTION),
            Some(t(SYNC_UNAVAILABLE)),
            false,
            None,
        )
    };
    let base = t(if motion.sync {
        REDUCE_MOTION_SYSTEM
    } else {
        REDUCE_MOTION_MANUAL
    });
    let description = if motion.active {
        format!("{base} {}", t(CONTENT_ANIMATIONS_HINT))
    } else {
        base.to_owned()
    };
    let reduce = switch(
        t(REDUCE_MOTION),
        Some(&description),
        motion.reduce_motion,
        (!motion.sync).then_some(Message::ReduceMotion as fn(bool) -> Message),
    );
    let content = column![
        sync,
        reduce,
        switch(
            t(STAY_INTERACTIVE),
            Some(t(STAY_INTERACTIVE_DESCRIPTION)),
            motion.stay_interactive,
            Some(Message::StayInteractive),
        ),
    ]
    .width(Fill);
    section(t(MOTION), None, Some(content.into()))
}

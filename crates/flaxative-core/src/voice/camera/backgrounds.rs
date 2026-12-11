//! Camera backgrounds (camera backgrounds spec §5.3, §5.5, §8.3; plan Task 6): the gallery's
//! state and rules, the ports to the effect and to the store of background files, and what
//! the user is told.
//!
//! - **The choice** is two voice settings, the machine's ([`VideoSettings::background`] and
//!   [`VideoSettings::background_blur_strength`]); a stored id that the gallery does not hold
//!   reads as "No background" ([`effective_background`]) and stays stored.
//! - **The effect** is told [`CameraFxCommand::Configure`] while the camera's capture is open:
//!   before every [`CameraCommand::Start`](super::CameraCommand::Start), and on every change
//!   of the two settings or of the gallery that changes what it must do. Nothing is
//!   configured while the capture is closed (the own camera's machine, [`super::own`]).
//! - **The gallery** ([`Backgrounds`], on the machine's voice state): its entries, newest
//!   first; adding under the limit imports, at the limit of one asks to replace, above it
//!   says the maximum; removing the chosen background chooses "No background". The limit is
//!   `max_custom_backgrounds` of the account that acts, fallback 1 ([`max_backgrounds`]);
//!   backgrounds stored above a lowered limit stay usable, only adding is refused.
//! - **The effect cannot run** ([`FxState::Unavailable`]): the camera is fully blurred by the
//!   runtime (spec §5.5); the preview says so under the Background row ([`preview_line`]), and
//!   a camera that is live with the preview closed gets the same text as a toast, once per
//!   camera session ([`CameraNotice::BackgroundUnavailable`](super::CameraNotice)).
//!
//! No I/O, no clock and no randomness: ids and times come from the runtime's events. A
//! background's id is printed by `Debug` as a short hash ([`device_hash`]), never in clear
//! (spec §12).

use std::collections::BTreeSet;
use std::fmt;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::GatewayEvent;
use fluxer_proto::limits::MAX_CUSTOM_BACKGROUNDS;

use crate::App;
use crate::chat::port::FileRef;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::machine::MachineVoice;
use crate::session::Session;
use crate::voice::Voice;
use crate::voice::camera::ports::device_hash;
use crate::voice::settings::{CameraBackground, VideoSettings};

/// The limit when the instance says nothing (`BackgroundImageGalleryModal.tsx:460`,
/// `fallback: 1`).
pub const DEFAULT_MAX_BACKGROUNDS: u32 = 1;

/// The largest background file, in bytes: 10 MiB (spec §3.5, §7).
pub const MAX_BACKGROUND_BYTES: u64 = 10 * 1024 * 1024;

/// `BackgroundImageGalleryModal.tsx:89`.
pub const UNSUPPORTED: &str = msg!("Unsupported file format.");
/// `BackgroundImageGalleryModal.tsx:93`, with the original's `{backgroundMediaMaxSizeLabel}`
/// for 10 MiB.
pub const TOO_LARGE: &str =
    msg!("Background image is too large. Choose a file smaller than 10 MB.");
/// `BackgroundImageGalleryModal.tsx:98`.
pub const REPLACED: &str = msg!("Background image replaced successfully.");
/// `BackgroundImageGalleryModal.tsx:102`.
pub const UPLOADED: &str = msg!("Background image uploaded successfully.");
/// `BackgroundImageGalleryModal.tsx:106`.
pub const ADD_FAILED: &str = msg!("Failed to upload background image. Try again.");
/// `BackgroundImageGalleryModal.tsx:115`: the title of the confirm at the limit of one.
pub const REPLACE_TITLE: &str = msg!("Replace background?");
/// `BackgroundImageGalleryModal.tsx:586-587`: the confirm's text.
pub const REPLACE_BODY: &str = msg!(
    "You can only have one custom background on the free tier. \
                                Picking a new one will replace your existing background."
);
/// The confirm's button (`BackgroundImageGalleryModal.tsx`, the replace confirm).
pub const REPLACE_BUTTON: &str = msg!("Replace");
/// `BackgroundImageGalleryModal.tsx:119`.
pub const REMOVED: &str = msg!("Background image removed.");
/// `BackgroundImageGalleryModal.tsx:124`.
pub const REMOVE_FAILED: &str = msg!("Failed to remove background image. Try again.");
/// **Ours** (spec §5.5; the original falls back to the raw camera silently): under the
/// preview's Background row, or a toast while the camera is live with the preview closed.
pub const UNAVAILABLE: &str = msg!(
    "Background effects aren't available right now. Your camera is \
                               fully blurred until you choose \"No background\"."
);

/// "You've reached the maximum of {max} backgrounds. Remove one to add a new background."
/// (`BackgroundImageGalleryModal.tsx:110`).
#[must_use]
pub fn maximum_reached(max: u32) -> String {
    tf!(
        "You've reached the maximum of {max} backgrounds. Remove one to add a new background.",
        max = max
    )
}

/// A custom background's id: 16 hex digits the runtime made (spec §7). `Debug` prints a
/// short hash, never the id (spec §12).
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BackgroundId(pub String);

impl fmt::Debug for BackgroundId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&device_hash(&self.0))
    }
}

/// What a custom background is (the original's `mediaKind`, spec §3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaKind {
    /// A still picture: JPEG, PNG, or a GIF or WebP of one frame.
    Static,
    /// An animated GIF or WebP.
    Animated,
    /// An MP4 or WebM video.
    Video,
}

/// One custom background of the gallery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackgroundEntry {
    pub id: BackgroundId,
    /// When it was added, in milliseconds since the Unix epoch, by the runtime's clock.
    pub created_at_ms: u64,
    pub kind: MediaKind,
}

/// What the effect does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FxMode {
    /// Nothing: the frames take the camera's path untouched.
    None,
    /// The background blurred.
    Blur,
    /// A custom background behind the person.
    Custom,
}

/// What the effect is told to do ([`CameraFxCommand::Configure`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FxConfig {
    pub mode: FxMode,
    /// "Blur strength", 0–100.
    pub strength: u8,
    /// The custom background, for [`FxMode::Custom`].
    pub image: Option<BackgroundId>,
}

impl FxConfig {
    /// The configuration for a choice: an id the gallery does not hold is "No background"
    /// once the gallery's list is known (`listed`). Before that it is passed on as chosen:
    /// a file that is not there ends in the runtime's full blur (spec §5.5), never in the
    /// raw camera.
    #[must_use]
    pub fn of(settings: &VideoSettings, backgrounds: &Backgrounds) -> Self {
        let chosen = if backgrounds.listed {
            effective_background(settings, &backgrounds.entries)
        } else {
            settings.background.clone()
        };
        let (mode, image) = match chosen {
            CameraBackground::None => (FxMode::None, None),
            CameraBackground::Blur => (FxMode::Blur, None),
            CameraBackground::Image(id) => (FxMode::Custom, Some(id)),
        };
        Self {
            mode,
            strength: settings.background_blur_strength,
            image,
        }
    }
}

/// Whether the effect runs, as the runtime reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FxState {
    /// No effect is configured, or the camera is closed.
    #[default]
    Off,
    /// The effect runs.
    Ready,
    /// The effect cannot run: the runtime sends the whole frame blurred (spec §5.5).
    Unavailable,
}

/// Why a background file was not added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImportFailure {
    /// Not one of the six types, by its bytes, or it does not decode (spec §7).
    Unsupported,
    /// Over [`MAX_BACKGROUND_BYTES`].
    TooLarge,
    /// Anything else (the file could not be read or written).
    Failed,
}

impl ImportFailure {
    /// What the gallery says.
    #[must_use]
    pub fn message(self) -> &'static str {
        t(match self {
            Self::Unsupported => UNSUPPORTED,
            Self::TooLarge => TOO_LARGE,
            Self::Failed => ADD_FAILED,
        })
    }
}

/// An instruction for the camera effect and the background store, in
/// [`Effect::CameraFx`](crate::Effect::CameraFx). Answered with [`CameraFxEvent`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraFxCommand {
    /// What the effect does from the next frame on. Applied at once, not queued (spec §8.2).
    Configure(FxConfig),
    /// List the stored backgrounds: [`CameraFxEvent::Listed`].
    List,
    /// Check the file and copy it into the store: [`CameraFxEvent::Imported`] or
    /// [`CameraFxEvent::ImportFailed`].
    Import { file: FileRef },
    /// As [`Self::Import`], and remove `old` once the new one is stored (the limit of one):
    /// [`CameraFxEvent::Imported`] with `replaced`.
    Replace { old: BackgroundId, file: FileRef },
    /// Remove the background: [`CameraFxEvent::Deleted`] or [`CameraFxEvent::DeleteFailed`].
    Delete(BackgroundId),
}

/// What the camera effect and the background store report, as
/// [`CoreEvent::CameraFx`](crate::CoreEvent::CameraFx).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraFxEvent {
    /// The stored backgrounds, in any order.
    Listed(Vec<BackgroundEntry>),
    /// A background was added; with `replaced` the one named in
    /// [`CameraFxCommand::Replace`] is gone.
    Imported {
        entry: BackgroundEntry,
        replaced: bool,
    },
    ImportFailed(ImportFailure),
    Deleted(BackgroundId),
    DeleteFailed,
    /// The effect's state changed.
    State(FxState),
}

/// What the user does in the preview's Background row and the "Choose background" gallery,
/// in [`UserAction::CameraBackground`](crate::UserAction::CameraBackground).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackgroundAction {
    /// "Change background": the gallery opens and its list is refreshed.
    OpenGallery,
    CloseGallery,
    /// A tile was picked: it is stored and the gallery closes.
    Select(CameraBackground),
    /// "Upload", a dropped file or a picked GIF.
    Add(FileRef),
    /// "Replace" in the confirm at the limit of one.
    ConfirmReplace,
    /// The confirm was dismissed.
    CancelReplace,
    /// "Remove background".
    Remove(BackgroundId),
    /// The message or the toast was dismissed.
    DismissNotice,
}

/// What the gallery shows over its tiles, until dismissed or replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GalleryNotice {
    /// An error message (a failed add or remove, the maximum).
    Error(String),
    /// A toast (uploaded, replaced, removed); it outlives the gallery.
    Toast(&'static str),
    /// "Replace background?" ([`REPLACE_TITLE`], [`REPLACE_BODY`], [`REPLACE_BUTTON`]).
    ConfirmReplace,
}

/// The gallery's state, the machine's (on [`MachineVoice::backgrounds`]): the store of
/// background files is the machine's, as the original's device-wide store is (spec §7).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Backgrounds {
    /// The stored backgrounds, newest first.
    pub entries: Vec<BackgroundEntry>,
    /// The "Choose background" gallery is open.
    pub gallery_open: bool,
    pub notice: Option<GalleryNotice>,
    /// Whether the effect runs, as the runtime last said; [`FxState::Off`] while the
    /// camera's capture is closed.
    pub fx: FxState,
    /// The store answered a [`CameraFxCommand::List`] at least once.
    pub(crate) listed: bool,
    /// The file that waits for "Replace".
    pending: Option<FileRef>,
    /// The background a [`CameraFxCommand::Replace`] removes once it is answered.
    replacing: Option<BackgroundId>,
}

impl Backgrounds {
    /// Takes in a new list, newest first (`BackgroundImageGalleryModal.tsx:494-495`); equal
    /// times by id, so the order never depends on the runtime's.
    fn set_entries(&mut self, mut entries: Vec<BackgroundEntry>) {
        entries.sort_by(|a, b| {
            b.created_at_ms
                .cmp(&a.created_at_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        entries.dedup_by(|a, b| a.id == b.id);
        self.entries = entries;
    }

    fn remove(&mut self, id: &BackgroundId) {
        self.entries.retain(|entry| entry.id != *id);
    }
}

/// The background to use: the stored choice, or "No background" for an id the gallery
/// does not hold (`VoiceSettings.ts:1143-1148`).
#[must_use]
pub fn effective_background(
    settings: &VideoSettings,
    entries: &[BackgroundEntry],
) -> CameraBackground {
    match &settings.background {
        CameraBackground::Image(id) if !entries.iter().any(|entry| entry.id == *id) => {
            CameraBackground::None
        }
        chosen => chosen.clone(),
    }
}

/// How many custom backgrounds the account may keep: `max_custom_backgrounds` resolved for
/// its traits, fallback 1 (Decision 7, spec D8).
#[must_use]
pub fn max_backgrounds(app: &App) -> u32 {
    limit(&app.session)
}

fn limit(session: &Session) -> u32 {
    let Some(config) = session.limits.as_deref() else {
        return DEFAULT_MAX_BACKGROUNDS;
    };
    fluxer_proto::limits::resolve(
        config,
        MAX_CUSTOM_BACKGROUNDS,
        &session.traits(),
        &BTreeSet::new(),
    )
    .filter(|value| value.is_finite() && *value >= 0.0)
    .map_or(DEFAULT_MAX_BACKGROUNDS, |value| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "finite, non-negative and clamped to the u32 range"
        )]
        let value = value.floor().min(f64::from(u32::MAX)) as u32;
        value
    })
}

/// The line under the preview's Background row: [`UNAVAILABLE`] while the effect cannot run.
#[must_use]
pub fn preview_line(app: &App) -> Option<&'static str> {
    (app.machine.voice.backgrounds.fx == FxState::Unavailable).then_some(t(UNAVAILABLE))
}

impl Voice {
    /// The gallery's reducer, before the own camera's (which configures the effect from the
    /// choice this one may have changed). The list is asked for at login (the account's
    /// `READY`) and when the gallery opens.
    pub(crate) fn reduce_camera_backgrounds(
        &mut self,
        machine: &mut MachineVoice,
        event: &CoreEvent,
        session: &Session,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::Gateway(GatewayEvent::Ready(_)) => {
                effects.push(Effect::CameraFx(CameraFxCommand::List));
            }
            CoreEvent::User(UserAction::CameraBackground(action)) => {
                on_action(machine, action, limit(session), effects);
            }
            CoreEvent::CameraFx(event) => self.on_fx_event(machine, event),
            _ => {}
        }
    }

    fn on_fx_event(&mut self, machine: &mut MachineVoice, event: &CameraFxEvent) {
        let backgrounds = &mut machine.backgrounds;
        match event {
            CameraFxEvent::Listed(entries) => {
                backgrounds.set_entries(entries.clone());
                backgrounds.listed = true;
            }
            CameraFxEvent::Imported { entry, replaced } => {
                let replacing = backgrounds.replacing.take();
                if *replaced && let Some(old) = &replacing {
                    backgrounds.remove(old);
                }
                let mut entries = std::mem::take(&mut backgrounds.entries);
                entries.retain(|known| known.id != entry.id);
                entries.push(entry.clone());
                backgrounds.set_entries(entries);
                backgrounds.gallery_open = false;
                backgrounds.notice = Some(GalleryNotice::Toast(if *replaced {
                    t(REPLACED)
                } else {
                    t(UPLOADED)
                }));
                tracing::info!(id = ?entry.id, kind = ?entry.kind, replaced, "camera background added");
                machine.settings.video.background = CameraBackground::Image(entry.id.clone());
            }
            CameraFxEvent::ImportFailed(failure) => {
                backgrounds.replacing = None;
                tracing::info!(?failure, "camera background not added");
                backgrounds.notice = Some(GalleryNotice::Error(failure.message().to_owned()));
            }
            CameraFxEvent::Deleted(id) => {
                backgrounds.remove(id);
                backgrounds.notice = Some(GalleryNotice::Toast(t(REMOVED)));
                if machine.settings.video.background == CameraBackground::Image(id.clone()) {
                    machine.settings.video.background = CameraBackground::None;
                }
            }
            CameraFxEvent::DeleteFailed => {
                backgrounds.notice = Some(GalleryNotice::Error(t(REMOVE_FAILED).to_owned()));
            }
            CameraFxEvent::State(state) => {
                if !self.camera.capture_open() {
                    // A late report of a camera that closed.
                    backgrounds.fx = FxState::Off;
                    return;
                }
                backgrounds.fx = *state;
                if *state == FxState::Unavailable {
                    self.camera_fx_unavailable();
                }
            }
        }
    }
}

/// A user action in the Background row or the gallery.
fn on_action(
    machine: &mut MachineVoice,
    action: &BackgroundAction,
    max: u32,
    effects: &mut Effects<'_>,
) {
    let backgrounds = &mut machine.backgrounds;
    match action {
        BackgroundAction::OpenGallery => {
            backgrounds.gallery_open = true;
            backgrounds.notice = None;
            backgrounds.pending = None;
            effects.push(Effect::CameraFx(CameraFxCommand::List));
        }
        BackgroundAction::CloseGallery => {
            backgrounds.gallery_open = false;
            backgrounds.pending = None;
            if !matches!(backgrounds.notice, Some(GalleryNotice::Toast(_))) {
                backgrounds.notice = None;
            }
        }
        BackgroundAction::Select(choice) => {
            machine.settings.video.background = choice.clone();
            backgrounds.gallery_open = false;
            backgrounds.notice = None;
        }
        BackgroundAction::Add(file) => {
            let count = backgrounds.entries.len();
            let under = u32::try_from(count).is_ok_and(|count| count < max);
            if under {
                backgrounds.notice = None;
                effects.push(Effect::CameraFx(CameraFxCommand::Import {
                    file: file.clone(),
                }));
            } else if max == 1 && count >= 1 {
                // `shouldShowReplace` (`BackgroundImageGalleryModal.tsx:463, 579`).
                backgrounds.pending = Some(file.clone());
                backgrounds.notice = Some(GalleryNotice::ConfirmReplace);
            } else {
                backgrounds.notice = Some(GalleryNotice::Error(maximum_reached(max)));
            }
        }
        BackgroundAction::ConfirmReplace => {
            if backgrounds.notice == Some(GalleryNotice::ConfirmReplace) {
                backgrounds.notice = None;
            }
            let Some(file) = backgrounds.pending.take() else {
                return;
            };
            // The one the gallery shows at the limit of one: the newest
            // (`BackgroundImageGalleryModal.tsx:800-808`).
            match backgrounds.entries.first() {
                Some(old) => {
                    backgrounds.replacing = Some(old.id.clone());
                    effects.push(Effect::CameraFx(CameraFxCommand::Replace {
                        old: old.id.clone(),
                        file,
                    }));
                }
                None => effects.push(Effect::CameraFx(CameraFxCommand::Import { file })),
            }
        }
        BackgroundAction::CancelReplace => {
            backgrounds.pending = None;
            if backgrounds.notice == Some(GalleryNotice::ConfirmReplace) {
                backgrounds.notice = None;
            }
        }
        BackgroundAction::Remove(id) => {
            effects.push(Effect::CameraFx(CameraFxCommand::Delete(id.clone())));
        }
        BackgroundAction::DismissNotice => {
            if backgrounds.notice == Some(GalleryNotice::ConfirmReplace) {
                backgrounds.pending = None;
            }
            backgrounds.notice = None;
        }
    }
}

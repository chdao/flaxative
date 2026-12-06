//! Entrance sounds (Voice spec §5.2 "Entrance sounds"): a short sound a user chose to be
//! announced with when they join a voice channel.
//!
//! Like a soundboard sound, an entrance sound is not mixed into anybody's voice. The one
//! who joins asks the server to announce them (`POST /voice/channels/{id}/entrance-sound`
//! with the sound selected for the guild); everyone else in the channel receives
//! `ENTRANCE_SOUND_PLAY`, downloads the file and plays it locally, after the join sound.
//!
//! The user's library ([`EntranceLibrary`]) holds up to eight sounds and which one plays in
//! which scope ([`EntranceSoundScope`]): uploading, renaming, deleting, selecting and
//! previewing them are reduced here. Each listener chooses how loud other people's entrance
//! sounds play, or mutes them ([`EntranceListenerPrefs`], kept in the local settings).
//!
//! A port of the fork's `playEntranceSound` (`VoiceEngineV2AppMediaExecutionAdapter.tsx`),
//! `EntranceSoundLibrary.ts`, `EntranceSoundScopes.ts`, `EntranceSoundListenerPrefs.ts`, the
//! handler `events/EntranceSoundPlay.ts`, `EntranceSoundPlaybackEngine.ts`, the wait of
//! `VoiceSelfJoinChime.ts`, and the decisions of `useEntranceSound.ts` and
//! `EntranceSoundSection.tsx`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use fluxer_proto::gateway::VoiceState;
use fluxer_proto::limits::{self, FEATURE_VOICE_ENTRANCE_SOUNDS};
use fluxer_proto::models::soundboard::{
    ENTRANCE_SOUND_MAX_BYTES, ENTRANCE_SOUND_MAX_PER_USER, ENTRANCE_SOUND_NAME_MAX_CHARS,
};
use fluxer_proto::{
    EntranceSound, EntranceSoundLibrary, EntranceSoundPlay, EntranceSoundScope, Snowflake,
};

use crate::app::App;
use crate::effect::{ApiRequest, Effect, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, UserAction};
use crate::ids::TimerId;
use crate::machine::MachineVoice;
use crate::selectors::sidebar::guild_order;
use crate::session::Session;
use crate::voice::Voice;
use crate::voice::connection::VoiceConnection;
use crate::voice::port::{AudioCommand, Chime};
use crate::voice::soundboard::{
    ClipKind, PendingClip, Request, SoundBytes, clamp_gain, clip_duration, percent, sniff_audio,
};
use crate::voice::volumes::{DEFAULT_VOLUME_PERCENT, MAX_VOLUME_PERCENT};

/// The name a sound is uploaded under when the user gave none (`deriveLibraryName`).
pub const DEFAULT_ENTRANCE_SOUND_NAME: &str = "Entrance sound";

/// How long an entrance sound waits for the join sound of its user; without one by then it
/// is not played (the original's `SELF_JOIN_CHIME_START_DEADLINE_MS`).
pub const ENTRANCE_CHIME_DEADLINE: Duration = Duration::from_millis(1500);

/// How many entrance sounds can wait for a join at once (the original's
/// `VOICE_JOIN_CHIME_SEQUENCE_MAX_ENTRIES`).
const MAX_WAITING: usize = 64;

/// The entrance-sound part of the voice state.
#[derive(Clone, Debug, Default)]
pub(crate) struct Entrance {
    /// The channel this client announced itself in, or is about to: set when the room is
    /// joined, so that a room that comes back or is replaced is not another entrance.
    announced: Option<Snowflake>,
    /// The user's entrance sounds were asked for and the answer decides what is posted.
    library_wanted: bool,
    /// Other people's entrance sounds that arrived before their voice state, each with the
    /// timer that gives up on it.
    waiting: Vec<(EntranceSoundPlay, TimerId)>,
}

impl Entrance {
    /// This client left the channel the waiting sounds were for.
    pub(crate) fn leave_channel(&mut self) {
        self.waiting.clear();
    }

    pub(crate) fn on_timer(&mut self, id: TimerId) {
        self.waiting.retain(|(_, timer)| *timer != id);
    }

    /// Whether an entrance sound with a file to play waits for `user_id` to join
    /// `channel_id`: their join then plays it instead of the join sound (#781).
    pub(crate) fn waits_for(&self, user_id: Snowflake, channel_id: Snowflake) -> bool {
        self.waiting.iter().any(|(play, _)| {
            play.user_id == user_id && play.channel_id == channel_id && !play.url.is_empty()
        })
    }

    pub(crate) fn library_failed(&mut self) {
        tracing::debug!("could not load the entrance sounds; joining without one");
        self.library_wanted = false;
    }
}

/// Whether the user's library was asked for and how that went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibraryStatus {
    #[default]
    NotLoaded,
    Loading,
    Loaded,
    /// The last load failed; [`UserAction::LoadEntranceSounds`] asks again.
    Failed,
}

/// The library change waiting for the server's answer. One at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntranceOp {
    Uploading,
    /// The selection of this scope id.
    Selecting(String),
    Renaming(Snowflake),
    Deleting(Snowflake),
}

/// Why the last library change did not happen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntranceError {
    /// The instance does not enable custom entrance sounds (`feature_voice_entrance_sounds`).
    NotEnabled,
    /// The library holds [`ENTRANCE_SOUND_MAX_PER_USER`] sounds already
    /// (`ENTRANCE_SOUND_QUOTA_REACHED`).
    LibraryFull,
    /// Over [`ENTRANCE_SOUND_MAX_BYTES`] (`ENTRANCE_SOUND_SIZE_EXCEEDS_LIMIT`).
    TooLarge,
    /// Not MP3, OGG, M4A or WAV (`ENTRANCE_SOUND_INVALID_FORMAT`).
    InvalidFormat,
    /// Longer than the server takes (`ENTRANCE_SOUND_DURATION_EXCEEDS_LIMIT`); only the
    /// server can tell.
    TooLong,
    /// A name of more than [`ENTRANCE_SOUND_NAME_MAX_CHARS`] characters, or an empty one
    /// for a rename.
    Name,
    /// Any other failure, with its message.
    Server(String),
}

/// The user's entrance sounds (the original's `EntranceSoundLibrary`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntranceLibrary {
    pub status: LibraryStatus,
    /// Newest first, as `EntranceSoundLibrary.list`.
    pub sounds: Vec<EntranceSound>,
    /// Scope id ([`EntranceSoundScope::id`]) → the sound it plays.
    pub selections: BTreeMap<String, Snowflake>,
    pub pending: Option<EntranceOp>,
    pub error: Option<EntranceError>,
}

impl EntranceLibrary {
    /// One sound of the library.
    #[must_use]
    pub fn sound(&self, id: Snowflake) -> Option<&EntranceSound> {
        self.sounds.iter().find(|sound| sound.id == id)
    }

    /// The scope's own selection, if it is a sound of the library (`getSelection` and
    /// `getById`).
    #[must_use]
    pub fn selection(&self, scope: &EntranceSoundScope) -> Option<Snowflake> {
        let id = *self.selections.get(&scope.id())?;
        self.sound(id).map(|sound| sound.id)
    }

    /// The sound that plays in `scope` and the scope whose selection it is: the scope's
    /// own, else the first of its [fallbacks](EntranceSoundScope::fallbacks) that has a
    /// sound of the library (`resolveForScope`).
    #[must_use]
    pub fn resolve(
        &self,
        scope: &EntranceSoundScope,
    ) -> Option<(&EntranceSound, EntranceSoundScope)> {
        scope.fallbacks().into_iter().find_map(|fallback| {
            let sound = self.sound(self.selection(&fallback)?)?;
            Some((sound, fallback))
        })
    }

    /// Takes the server's answer to `GET /users/@me/entrance-sounds`.
    fn replace(&mut self, library: &EntranceSoundLibrary) {
        self.sounds.clone_from(&library.sounds);
        self.sort();
        self.selections = library
            .selections
            .iter()
            .map(|selection| (selection.scope_id.clone(), selection.sound_id))
            .collect();
        self.status = LibraryStatus::Loaded;
    }

    fn upsert(&mut self, sound: &EntranceSound) {
        self.sounds.retain(|known| known.id != sound.id);
        self.sounds.push(sound.clone());
        self.sort();
    }

    fn remove(&mut self, id: Snowflake) {
        self.sounds.retain(|sound| sound.id != id);
        self.selections.retain(|_, selected| *selected != id);
    }

    /// Newest first; the id breaks ties so that the order is stable.
    fn sort(&mut self) {
        self.sounds.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        self.sounds.dedup_by_key(|sound| sound.id);
    }

    /// Starts a change: none while another one waits, and the last error is cleared.
    fn begin(&mut self) -> bool {
        if self.pending.is_some() {
            tracing::debug!("one entrance-sound change at a time");
            return false;
        }
        self.error = None;
        true
    }

    fn fail(&mut self, error: EntranceError) {
        self.pending = None;
        self.error = Some(error);
    }
}

/// How loud each other user's entrance sound plays for this listener, and whose not at all
/// (the original's `EntranceSoundListenerPrefs`). Kept in the local settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntranceListenerPrefs {
    /// Percent, 0 to [`MAX_VOLUME_PERCENT`]; a user without an entry is at 100 %.
    pub volumes: BTreeMap<Snowflake, u8>,
    pub mutes: BTreeSet<Snowflake>,
}

impl EntranceListenerPrefs {
    /// The user's entrance volume in percent: 100 unless set, never above 200.
    #[must_use]
    pub fn volume(&self, user_id: Snowflake) -> u8 {
        self.volumes
            .get(&user_id)
            .copied()
            .unwrap_or(DEFAULT_VOLUME_PERCENT)
            .min(MAX_VOLUME_PERCENT)
    }

    #[must_use]
    pub fn is_muted(&self, user_id: Snowflake) -> bool {
        self.mutes.contains(&user_id)
    }

    /// The prefs as a settings file may hold them, made valid: volumes within 0–200 %.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        for volume in self.volumes.values_mut() {
            *volume = (*volume).min(MAX_VOLUME_PERCENT);
        }
        self
    }

    fn set_volume(&mut self, user_id: Snowflake, percent: u8) {
        let percent = percent.min(MAX_VOLUME_PERCENT);
        if percent == DEFAULT_VOLUME_PERCENT {
            self.volumes.remove(&user_id);
        } else {
            self.volumes.insert(user_id, percent);
        }
    }

    fn set_muted(&mut self, user_id: Snowflake, muted: bool) {
        if muted {
            self.mutes.insert(user_id);
        } else {
            self.mutes.remove(&user_id);
        }
    }
}

/// The gain another user's entrance sound plays at: their entrance volume × the output
/// volume, both in percent, never above [`MAX_SOUND_GAIN`](super::MAX_SOUND_GAIN)
/// (`EntranceSoundPlaybackEngine.play`).
#[must_use]
pub fn entrance_gain(listener_percent: u8, output_percent: u8) -> f32 {
    clamp_gain(percent(listener_percent) * percent(output_percent))
}

/// Whether the instance lets users upload their own entrance sounds: the user limit
/// `feature_voice_entrance_sounds` is above 0 (the original's
/// `isLimitToggleEnabled(LimitResolver.resolve({key, fallback: 0}))`). Without limits from
/// the instance, no.
#[must_use]
pub fn entrance_sounds_enabled(session: &Session) -> bool {
    session.limits.as_deref().is_some_and(|config| {
        limits::resolve(
            config,
            FEATURE_VOICE_ENTRANCE_SOUNDS,
            &session.traits(),
            &BTreeSet::new(),
        )
        .is_some_and(|value| value.is_finite() && value > 0.0)
    })
}

/// The name a sound is uploaded or renamed to: trimmed, at most
/// [`ENTRANCE_SOUND_NAME_MAX_CHARS`] characters; an empty one is `None`.
fn trimmed_name(name: &str) -> Result<Option<String>, EntranceError> {
    let name = name.trim();
    if name.chars().count() > ENTRANCE_SOUND_NAME_MAX_CHARS {
        return Err(EntranceError::Name);
    }
    Ok((!name.is_empty()).then(|| name.to_owned()))
}

/// The error a failed library change shows: the server's validation code when it is one of
/// the entrance-sound codes, else its message.
fn entrance_error(error: &CoreError) -> EntranceError {
    if let CoreError::Http {
        code: Some(code), ..
    } = error
    {
        match code.as_str() {
            "ENTRANCE_SOUND_QUOTA_REACHED" => return EntranceError::LibraryFull,
            "ENTRANCE_SOUND_SIZE_EXCEEDS_LIMIT" => return EntranceError::TooLarge,
            "ENTRANCE_SOUND_DURATION_EXCEEDS_LIMIT" => return EntranceError::TooLong,
            "ENTRANCE_SOUND_INVALID_FORMAT" => return EntranceError::InvalidFormat,
            _ => {}
        }
    }
    EntranceError::Server(error.to_string())
}

impl Voice {
    /// Starts this client's own entrance once the room of a channel is joined: the user's
    /// entrance sounds are asked for, and [`Self::on_entrance_library`] posts the selected
    /// one. They are asked for on every join, so a selection made in another client counts.
    pub(crate) fn announce_entrance(&mut self, effects: &mut Effects<'_>) {
        match &self.connection {
            VoiceConnection::Connected { target, .. } => {
                if self.entrance.announced != Some(target.channel_id) {
                    self.entrance.announced = Some(target.channel_id);
                    self.entrance.library_wanted = true;
                    let library = &mut self.entrance_library;
                    if matches!(
                        library.status,
                        LibraryStatus::NotLoaded | LibraryStatus::Failed
                    ) {
                        library.status = LibraryStatus::Loading;
                    }
                    let id = effects.api(ApiRequest::FetchEntranceSounds);
                    self.soundboard
                        .requests
                        .insert(id, Request::EntranceLibrary);
                }
            }
            // On the way, or in a room that is being restored or replaced: still the same
            // entrance.
            connection if connection.is_live() || self.has_room() => {}
            _ => {
                self.entrance.announced = None;
                self.entrance.library_wanted = false;
            }
        }
    }

    /// The user's entrance sounds arrived: they fill the library and, after this client's
    /// own join, the one selected for where it is gets posted to the channel, which makes
    /// the server announce it to everyone else there.
    pub(crate) fn on_entrance_library(
        &mut self,
        library: &EntranceSoundLibrary,
        effects: &mut Effects<'_>,
    ) {
        self.soundboard.requests.retain(|_, request| {
            !matches!(request, Request::EntranceLibrary | Request::EntranceLoad)
        });
        self.entrance_library.replace(library);
        if !std::mem::take(&mut self.entrance.library_wanted) {
            return;
        }
        let VoiceConnection::Connected { target, .. } = &self.connection else {
            return;
        };
        if self.entrance.announced != Some(target.channel_id) {
            return;
        }
        let scope = EntranceSoundScope::for_voice(target.guild_id);
        if let Some((sound, _)) = self.entrance_library.resolve(&scope) {
            effects.api(ApiRequest::PostEntranceSound {
                channel_id: target.channel_id,
                sound_id: sound.id,
            });
        }
    }

    /// Someone who joined this client's channel asked for their entrance sound. It plays
    /// in place of their join sound: at once if their voice state is already here (the
    /// join sound it made stops), otherwise when it arrives within
    /// [`ENTRANCE_CHIME_DEADLINE`] (and that join makes no join sound). The original plays
    /// both, the entrance sound over the join sound; Flaxative deliberately does not (#781).
    pub(crate) fn on_entrance_play(
        &mut self,
        machine: &MachineVoice,
        play: &EntranceSoundPlay,
        effects: &mut Effects<'_>,
    ) {
        if !self.connection.is_live() || self.live_channel() != Some(play.channel_id) {
            tracing::debug!("ignoring an entrance sound of a channel this client is not in");
            return;
        }
        if self.effective_deaf(machine) || self.entrance_listeners.is_muted(play.user_id) {
            return;
        }
        let here = self
            .states
            .in_channel(play.channel_id)
            .any(|state| state.user_id == play.user_id);
        if here {
            // A divergence from the original, which lets the two overlap (#781): the join
            // sound this user's connection just made stops, the entrance sound replaces it.
            if !play.url.is_empty() && self.joined_recently(play.user_id, play.channel_id) {
                effects.push(Effect::Audio(AudioCommand::StopChime(Chime::UserJoin)));
            }
            self.play_entrance(machine, play, effects);
            return;
        }
        let waiting = &mut self.entrance.waiting;
        waiting.retain(|(known, _)| known.user_id != play.user_id);
        if waiting.len() >= MAX_WAITING {
            waiting.remove(0);
        }
        waiting.push((play.clone(), effects.schedule(ENTRANCE_CHIME_DEADLINE)));
    }

    /// A voice state arrived: if it puts a user into this client's channel whose entrance
    /// sound is waiting, the sound plays now, in place of the join sound (which the live
    /// room left out for it, `live.rs`).
    pub(crate) fn on_entrance_join(
        &mut self,
        machine: &MachineVoice,
        state: &VoiceState,
        effects: &mut Effects<'_>,
    ) {
        let Some(channel_id) = state.channel_id else {
            return;
        };
        if !self.connection.is_live() || self.live_channel() != Some(channel_id) {
            return;
        }
        let Some(index) =
            self.entrance.waiting.iter().position(|(play, _)| {
                play.user_id == state.user_id && play.channel_id == channel_id
            })
        else {
            return;
        };
        let (play, _) = self.entrance.waiting.remove(index);
        self.play_entrance(machine, &play, effects);
    }

    fn play_entrance(
        &mut self,
        machine: &MachineVoice,
        play: &EntranceSoundPlay,
        effects: &mut Effects<'_>,
    ) {
        if play.url.is_empty() {
            return;
        }
        let clip = PendingClip {
            user_id: play.user_id,
            kind: ClipKind::Entrance,
            content_type: Some(play.content_type.clone()).filter(|kind| !kind.is_empty()),
            duration: clip_duration(play.duration_ms),
        };
        self.request_clip(
            machine,
            format!("entrance:{}", play.hash),
            &play.url,
            clip,
            effects,
        );
    }
}

impl Voice {
    /// The entrance-sound library and listener actions. `enabled`: the instance lets users
    /// upload their own ([`entrance_sounds_enabled`]).
    pub(crate) fn on_entrance_action(
        &mut self,
        machine: &MachineVoice,
        action: &UserAction,
        enabled: bool,
        me: Snowflake,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::LoadEntranceSounds => {
                let library = &mut self.entrance_library;
                if !matches!(
                    library.status,
                    LibraryStatus::NotLoaded | LibraryStatus::Failed
                ) {
                    return;
                }
                library.status = LibraryStatus::Loading;
                let id = effects.api(ApiRequest::FetchEntranceSounds);
                self.soundboard.requests.insert(id, Request::EntranceLoad);
            }
            UserAction::SetEntranceSound { scope, sound_id } => {
                if !self.entrance_library.begin() {
                    return;
                }
                self.put_selection(scope, *sound_id, effects);
            }
            UserAction::UploadEntranceSound {
                name,
                bytes,
                select_for,
            } => self.upload_entrance_sound(name, bytes, *select_for, enabled, effects),
            UserAction::RenameEntranceSound { sound_id, name } => {
                let library = &mut self.entrance_library;
                if !library.begin() {
                    return;
                }
                let name = match trimmed_name(name) {
                    Ok(Some(name)) => name,
                    Ok(None) | Err(_) => {
                        library.fail(EntranceError::Name);
                        return;
                    }
                };
                let id = effects.api(ApiRequest::RenameEntranceSound {
                    sound_id: *sound_id,
                    name,
                });
                self.soundboard.requests.insert(id, Request::EntranceChange);
                self.entrance_library.pending = Some(EntranceOp::Renaming(*sound_id));
            }
            UserAction::DeleteEntranceSound(sound_id) => {
                if !self.entrance_library.begin() {
                    return;
                }
                let id = effects.api(ApiRequest::DeleteEntranceSound {
                    sound_id: *sound_id,
                });
                self.soundboard.requests.insert(id, Request::EntranceChange);
                self.entrance_library.pending = Some(EntranceOp::Deleting(*sound_id));
            }
            UserAction::PreviewEntranceSound(sound_id) => {
                self.preview_entrance_sound(machine, *sound_id, me, effects);
            }
            UserAction::SetEntranceListenerMute { user_id, muted } => {
                self.entrance_listeners.set_muted(*user_id, *muted);
            }
            UserAction::SetEntranceListenerVolume { user_id, percent } => {
                self.entrance_listeners.set_volume(*user_id, *percent);
            }
            _ => {}
        }
    }

    fn put_selection(
        &mut self,
        scope: &EntranceSoundScope,
        sound_id: Option<Snowflake>,
        effects: &mut Effects<'_>,
    ) {
        let scope_id = scope.id();
        let id = effects.api(ApiRequest::PutEntranceSoundSelection {
            scope_id: scope_id.clone(),
            sound_id,
        });
        self.soundboard.requests.insert(id, Request::EntranceChange);
        self.entrance_library.pending = Some(EntranceOp::Selecting(scope_id));
    }

    /// Checks an upload as the original does before it opens the trimmer and as the server
    /// will, then sends it.
    fn upload_entrance_sound(
        &mut self,
        name: &str,
        bytes: &SoundBytes,
        select_for: EntranceSoundScope,
        enabled: bool,
        effects: &mut Effects<'_>,
    ) {
        let library = &mut self.entrance_library;
        if !library.begin() {
            return;
        }
        let checked = if !enabled {
            Err(EntranceError::NotEnabled)
        } else if library.sounds.len() >= ENTRANCE_SOUND_MAX_PER_USER {
            Err(EntranceError::LibraryFull)
        } else if bytes.len() > ENTRANCE_SOUND_MAX_BYTES {
            Err(EntranceError::TooLarge)
        } else if sniff_audio(bytes.as_slice()).is_none() {
            Err(EntranceError::InvalidFormat)
        } else {
            trimmed_name(name)
                .map(|name| name.unwrap_or_else(|| DEFAULT_ENTRANCE_SOUND_NAME.to_owned()))
        };
        let name = match checked {
            Ok(name) => name,
            Err(error) => {
                library.fail(error);
                return;
            }
        };
        let id = effects.api(ApiRequest::UploadEntranceSound {
            name,
            bytes: bytes.clone(),
        });
        self.soundboard
            .requests
            .insert(id, Request::EntranceUpload(select_for));
        self.entrance_library.pending = Some(EntranceOp::Uploading);
    }

    /// Auditions a library sound at the output volume, in or out of a call.
    fn preview_entrance_sound(
        &mut self,
        machine: &MachineVoice,
        sound_id: Snowflake,
        me: Snowflake,
        effects: &mut Effects<'_>,
    ) {
        let Some(sound) = self.entrance_library.sound(sound_id) else {
            tracing::debug!("not previewing an entrance sound that is not in the library");
            return;
        };
        if sound.url.is_empty() {
            return;
        }
        let key = format!("entrance:{}", sound.hash);
        let url = sound.url.clone();
        let clip = PendingClip {
            user_id: me,
            kind: ClipKind::Preview {
                gain: clamp_gain(percent(machine.output_volume_percent())),
            },
            content_type: Some(sound.content_type.clone()).filter(|kind| !kind.is_empty()),
            duration: clip_duration(sound.duration_ms),
        };
        self.soundboard.drop_pending_previews();
        self.request_clip(machine, key, &url, clip, effects);
    }

    /// The server's answers to the library changes.
    pub(crate) fn on_entrance_result(&mut self, result: &ApiResult, effects: &mut Effects<'_>) {
        match result {
            ApiResult::EntranceSelectionSet { scope_id, sound_id } => {
                self.forget_change();
                let library = &mut self.entrance_library;
                match sound_id {
                    Some(sound_id) => {
                        library.selections.insert(scope_id.clone(), *sound_id);
                    }
                    None => {
                        library.selections.remove(scope_id);
                    }
                }
                if library.pending == Some(EntranceOp::Selecting(scope_id.clone())) {
                    library.pending = None;
                }
            }
            ApiResult::EntranceSoundUploaded(sound) => {
                let select_for =
                    self.soundboard
                        .requests
                        .iter()
                        .find_map(|(id, request)| match request {
                            Request::EntranceUpload(scope) => Some((*id, *scope)),
                            _ => None,
                        });
                self.entrance_library.upsert(sound);
                if self.entrance_library.pending == Some(EntranceOp::Uploading) {
                    self.entrance_library.pending = None;
                }
                if let Some((id, scope)) = select_for {
                    self.soundboard.requests.remove(&id);
                    // As `uploadTrimmedResult`: the new sound plays where it was uploaded for.
                    if self.entrance_library.pending.is_none() {
                        self.put_selection(&scope, Some(sound.id), effects);
                    }
                }
            }
            ApiResult::EntranceSoundRenamed(sound) => {
                self.forget_change();
                let library = &mut self.entrance_library;
                library.upsert(sound);
                if library.pending == Some(EntranceOp::Renaming(sound.id)) {
                    library.pending = None;
                }
            }
            ApiResult::EntranceSoundDeleted(sound_id) => {
                self.forget_change();
                let library = &mut self.entrance_library;
                library.remove(*sound_id);
                if library.pending == Some(EntranceOp::Deleting(*sound_id)) {
                    library.pending = None;
                }
            }
            _ => {}
        }
    }

    /// One change was answered; the store does only one at a time.
    fn forget_change(&mut self) {
        self.soundboard
            .requests
            .retain(|_, request| *request != Request::EntranceChange);
    }

    /// A library request failed (`request` was removed from the soundboard's requests).
    pub(crate) fn on_entrance_failure(&mut self, request: &Request, error: &CoreError) {
        match request {
            Request::EntranceLibrary | Request::EntranceLoad => {
                if *request == Request::EntranceLibrary {
                    self.entrance.library_failed();
                }
                let other = self.soundboard.requests.values().any(|request| {
                    matches!(request, Request::EntranceLibrary | Request::EntranceLoad)
                });
                let library = &mut self.entrance_library;
                if !other && library.status == LibraryStatus::Loading {
                    tracing::warn!(%error, "could not load the entrance sounds");
                    library.status = LibraryStatus::Failed;
                }
            }
            Request::EntranceUpload(_) | Request::EntranceChange => {
                tracing::warn!(%error, "an entrance-sound change failed");
                self.entrance_library.fail(entrance_error(error));
            }
            _ => {}
        }
    }
}

/// One scope the entrance-sound settings offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeTile {
    pub scope: EntranceSoundScope,
    /// For a guild scope: the guild's name and icon hash.
    pub guild_name: Option<String>,
    pub guild_icon: Option<String>,
}

/// One sound of the library, as the settings list it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntranceRow {
    pub id: Snowflake,
    pub name: String,
    pub duration: Duration,
    /// It is the selected scope's own selection (" · Active here").
    pub active_here: bool,
}

/// The sound that plays in the selected scope, and whose selection it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntranceResolved {
    pub sound_id: Snowflake,
    pub name: String,
    pub duration: Duration,
    pub scope: EntranceSoundScope,
}

/// What the entrance-sound section of Settings → Voice & video shows
/// (`EntranceSoundSection.tsx` with `useEntranceSound.ts`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntranceSettingsModel {
    /// The instance lets users upload their own; without, only the notice shows.
    pub enabled: bool,
    pub status: LibraryStatus,
    /// Newest first.
    pub library: Vec<EntranceRow>,
    pub count: usize,
    pub max: usize,
    pub library_full: bool,
    /// The selected scope's own selection.
    pub selected: Option<Snowflake>,
    pub resolved: Option<EntranceResolved>,
    /// Without a selection of its own: the scope the resolved sound comes from.
    pub inherited_from: Option<EntranceSoundScope>,
    /// All communities and DMs, all communities, DMs, then the current guild if any.
    pub tiles: Vec<ScopeTile>,
    /// The other guilds, in guild-list order.
    pub community_overrides: Vec<ScopeTile>,
    pub pending: Option<EntranceOp>,
    pub error: Option<EntranceError>,
}

/// The entrance-sound settings for `scope`, the scope the user picked; `current_guild` is
/// the guild the settings were opened from, whose tile follows the three fixed ones.
#[must_use]
pub fn entrance_settings(
    app: &App,
    scope: &EntranceSoundScope,
    current_guild: Option<Snowflake>,
) -> EntranceSettingsModel {
    let library = &app.voice.entrance_library;
    let selected = library.selection(scope);
    let resolved = library
        .resolve(scope)
        .map(|(sound, from)| EntranceResolved {
            sound_id: sound.id,
            name: sound.name.clone(),
            duration: clip_duration(sound.duration_ms),
            scope: from,
        });
    let inherited_from = match (&selected, &resolved) {
        (None, Some(resolved)) => Some(resolved.scope),
        _ => None,
    };
    let guild_tile = |guild_id: Snowflake| {
        let guild = app.guilds.by_id.get(&guild_id).map(|record| &record.guild);
        ScopeTile {
            scope: EntranceSoundScope::Guild(guild_id),
            guild_name: guild.map(|guild| guild.name.clone()),
            guild_icon: guild.and_then(|guild| guild.icon.clone()),
        }
    };
    let fixed = |scope| ScopeTile {
        scope,
        guild_name: None,
        guild_icon: None,
    };
    let current_guild = current_guild.filter(|guild_id| app.guilds.by_id.contains_key(guild_id));
    let mut tiles = vec![
        fixed(EntranceSoundScope::Global),
        fixed(EntranceSoundScope::Guilds),
        fixed(EntranceSoundScope::Dms),
    ];
    tiles.extend(current_guild.map(guild_tile));
    let community_overrides = guild_order(app)
        .into_iter()
        .filter(|guild_id| Some(*guild_id) != current_guild)
        .map(guild_tile)
        .collect();
    let count = library.sounds.len();
    EntranceSettingsModel {
        enabled: entrance_sounds_enabled(&app.session),
        status: library.status,
        library: library
            .sounds
            .iter()
            .map(|sound| EntranceRow {
                id: sound.id,
                name: sound.name.clone(),
                duration: clip_duration(sound.duration_ms),
                active_here: selected == Some(sound.id),
            })
            .collect(),
        count,
        max: ENTRANCE_SOUND_MAX_PER_USER,
        library_full: count >= ENTRANCE_SOUND_MAX_PER_USER,
        selected,
        resolved,
        inherited_from,
        tiles,
        community_overrides,
        pending: library.pending.clone(),
        error: library.error.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(selections: &[(&str, u64)]) -> EntranceSoundLibrary {
        let sound = |id: u64| {
            format!(
                r#"{{"id":"{id}","name":"s","hash":"h","extension":"mp3","content_type":"audio/mpeg",
                "duration_ms":1000,"size_bytes":10,"url":"https://media.test/{id}.mp3",
                "created_at":"2026-10-20T09:15:42.118Z"}}"#
            )
        };
        let selections: Vec<String> = selections
            .iter()
            .map(|(scope, id)| format!(r#"{{"scope_id":"{scope}","sound_id":"{id}"}}"#))
            .collect();
        let json = format!(
            r#"{{"sounds":[{},{}],"selections":[{}]}}"#,
            sound(1),
            sound(2),
            selections.join(",")
        );
        // `serde_json` is a dev-dependency of this crate.
        serde_json::from_str(&json).expect("a library")
    }

    fn selected_sound(
        library: &EntranceSoundLibrary,
        guild_id: Option<Snowflake>,
    ) -> Option<Snowflake> {
        let mut known = EntranceLibrary::default();
        known.replace(library);
        known
            .resolve(&EntranceSoundScope::for_voice(guild_id))
            .map(|(sound, _)| sound.id)
    }

    #[test]
    fn selection_falls_back_by_scope() {
        let guild = Some(Snowflake(9));
        let all = library(&[("global", 1), ("guilds", 2), ("dms", 2), ("guild:9", 1)]);
        assert_eq!(selected_sound(&all, guild), Some(Snowflake(1)));
        assert_eq!(selected_sound(&all, Some(Snowflake(8))), Some(Snowflake(2)));
        assert_eq!(selected_sound(&all, None), Some(Snowflake(2)));

        let global = library(&[("global", 1)]);
        assert_eq!(selected_sound(&global, guild), Some(Snowflake(1)));
        assert_eq!(selected_sound(&global, None), Some(Snowflake(1)));

        // A DM call does not use the selection for guilds, nor a guild the one for DMs.
        assert_eq!(selected_sound(&library(&[("guilds", 1)]), None), None);
        assert_eq!(selected_sound(&library(&[("dms", 1)]), guild), None);
        // A selection of a sound that is gone falls through.
        let gone = library(&[("guild:9", 77), ("global", 2)]);
        assert_eq!(selected_sound(&gone, guild), Some(Snowflake(2)));
        assert_eq!(selected_sound(&library(&[]), guild), None);
    }
}

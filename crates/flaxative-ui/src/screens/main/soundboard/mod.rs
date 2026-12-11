//! The soundboard popout the control bar's soundboard button opens, or the voice panel's
//! (`SoundboardPopoutTrigger.tsx`: `anchor="call"` / `"sidebar"`)
//! (`fork:fluxer_app/src/features/voice/components/{SoundboardPopout.tsx,SoundboardPopout.module.css}`
//! around `soundboard/SoundboardPicker.tsx`).
//!
//! ```text
//! +------------------------------------------+
//! | [ Search sounds                        ] |
//! | Unmute to play sounds.          (notice) |
//! +------------------------------------------+
//! | * FAVORITES                              |
//! | FORKED                               [+] |
//! | [📯 airhorn *] [👏 applause *] [🥁 dr. *]|
//! | [🎺 sad tro. *] [🎉 tada *]              |
//! | SECOND GUILD                             |
//! +------------------------------------------+
//!            [control bar]
//! ```
//!
//! [`picker`] is the list (its model reads the store's `soundboard_picker` selector and
//! applies the search); [`upload`] is the dialog that uploads a sound, through the
//! [`trimmer`]; [`edit`] the dialog that edits one; [`confirm`] the question before one is
//! deleted. Whether the popout is open, the search, the sound menu (right-click on a sound:
//! star, edit, delete) and the dialogs are view state ([`State`], in `Local::soundboard`);
//! everything else comes from the store, which also decides whether a sound can be sent,
//! previewed, edited or deleted.

pub mod confirm;
pub mod edit;
pub mod effect;
pub mod picker;
pub mod trimmer;
pub mod upload;

use std::time::Duration;

use flaxative_core::selectors::can_manage_sound;
use flaxative_core::voice::SoundboardBlock;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::{Endpoints, Snowflake};
use iced::widget::image::Handle;
use iced::widget::{container, image, svg, text};
use iced::{ContentFit, Rectangle, border};
use url::Url;

use crate::Element;
use crate::images::Images;
use crate::theme::Theme;
use crate::widgets::emoji::EmojiRef;

/// The search field's placeholder.
pub const SEARCH_SOUNDS: &str = msg!("Search sounds");
pub const FAVOURITES: &str = msg!("Favorites");
pub const DEFAULT_SOUNDS: &str = msg!("Default sounds");
pub const NO_SOUNDS_FOUND: &str = msg!("No sounds match your search.");
pub const NO_COMMUNITY_SOUNDS: &str = msg!("This community has no sounds yet.");
pub const UPLOAD_SOUND: &str = msg!("Upload a sound");
pub const COULD_NOT_LOAD_SOUNDS: &str = msg!("Couldn't load sounds.");
pub const TRY_AGAIN: &str = msg!("Try again");
pub const SOUND_UNAVAILABLE: &str = msg!("This sound is unavailable.");
pub const ADD_TO_FAVOURITES: &str = msg!("Add to favorites");
pub const REMOVE_FROM_FAVOURITES: &str = msg!("Remove from favorites");
pub const EDIT_SOUND: &str = msg!("Edit sound");
pub const DELETE_SOUND: &str = msg!("Delete sound");
pub const NO_SOUNDBOARD_PERMISSION: &str =
    msg!("You don't have permission to use the soundboard in this channel.");
pub const NO_SPEAK_PERMISSION: &str =
    msg!("You can't play sounds because you don't have permission to speak in this channel.");
pub const MUTED: &str = msg!("Unmute to play sounds.");
pub const DEAFENED: &str = msg!("Undeafen to play sounds.");
/// Not in the original, whose popout only exists in a call.
pub const NOT_CONNECTED: &str = msg!("Join a voice channel to play sounds.");
/// Not in the original: the instance has no soundboard (#1407). The popout closes then, so
/// this is only a fallback.
pub const UNAVAILABLE: &str = msg!("This instance has no soundboard.");
pub const SOUNDBOARD_SOUNDS_OFF: &str =
    msg!("Soundboard sounds are turned off, so you won't hear sounds others play.");
pub const COULD_NOT_PLAY_SOUND: &str = msg!("Couldn't play that sound. Try again.");

/// The tooltip of a tile's preview button.
#[must_use]
pub fn preview_label(name: &str) -> String {
    tf!(msg!("Preview {name}"), name = name)
}

/// Why no sound can be played, in the original's words. A cooldown says how long it has
/// left in whole seconds, at least one.
#[must_use]
pub fn block_notice(block: SoundboardBlock, cooldown: Option<Duration>) -> String {
    match block {
        SoundboardBlock::Unavailable => t(UNAVAILABLE).to_owned(),
        SoundboardBlock::NotConnected => t(NOT_CONNECTED).to_owned(),
        SoundboardBlock::Permission => t(NO_SOUNDBOARD_PERMISSION).to_owned(),
        SoundboardBlock::Speak => t(NO_SPEAK_PERMISSION).to_owned(),
        SoundboardBlock::Deafened => t(DEAFENED).to_owned(),
        SoundboardBlock::Muted => t(MUTED).to_owned(),
        SoundboardBlock::Cooldown => {
            let millis = cooldown.unwrap_or_default().as_millis();
            let seconds = millis.div_ceil(1000).max(1);
            tf!(
                msg!(
                    "Slow down! You can play another sound in {seconds, plural, one {# second} other {# seconds}}."
                ),
                seconds = seconds
            )
        }
    }
}

/// The view state of the popout.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The popout is shown.
    pub open: bool,
    /// The voice panel's button it was opened from (window coordinates), so it opens above
    /// it (`top-start`); `None` when the control bar opened it, above the bar.
    pub anchor: Option<Rectangle>,
    /// What is typed into the search field.
    pub query: String,
    /// The menu of the sound that was right-clicked.
    pub menu: Option<SoundMenu>,
    /// The upload dialog.
    pub upload: Option<upload::Form>,
    /// The edit dialog.
    pub edit: Option<edit::Form>,
    /// The sound whose deletion waits for a confirmation.
    pub confirm: Option<PendingDelete>,
    /// The list's scroll offset and visible height, as the list last reported them; `None`
    /// before it has (the top, [`picker::HEIGHT`] high). It decides which tiles are in view,
    /// and so which animations play (#1525).
    pub viewport: Option<picker::Viewport>,
    /// A file the upload dialog waits for, until the shell takes it.
    file_request: Option<upload::FileRequest>,
    /// The open dialog the upload dialog waits for, until the shell takes it.
    pick_request: Option<upload::PickRequest>,
    /// The outline the upload dialog's trimmer waits for, until the shell takes it.
    outline_request: Option<trimmer::OutlineRequest>,
    /// The trim the upload dialog's trimmer waits for, until the shell takes it.
    trim_request: Option<trimmer::TrimRequest>,
    /// How many times the upload dialog was opened: each opening's file reads are its own.
    uploads_opened: u64,
}

impl State {
    /// The file the upload dialog asked for, once: the shell reads it and answers with
    /// [`upload::FileRequest::answer`].
    pub fn take_file_request(&mut self) -> Option<upload::FileRequest> {
        self.file_request.take()
    }

    /// The open dialog the upload dialog asked for ("Browse…"), once: the shell shows it and
    /// answers with [`upload::PickRequest::answer`].
    pub fn take_pick_request(&mut self) -> Option<upload::PickRequest> {
        self.pick_request.take()
    }

    /// The outline the upload dialog's trimmer asked for, once: the shell has the injected
    /// `files::SoundFileReader` outline it and answers with
    /// [`trimmer::OutlineRequest::answer`] (inside [`upload::Message::Trimmer`]).
    pub fn take_outline_request(&mut self) -> Option<trimmer::OutlineRequest> {
        self.outline_request.take()
    }

    /// The trim the upload dialog's trimmer asked for, once: the shell has the injected
    /// `files::SoundFileReader` trim it and answers with [`trimmer::TrimRequest::answer`]
    /// (inside [`upload::Message::Trimmer`]).
    pub fn take_trim_request(&mut self) -> Option<trimmer::TrimRequest> {
        self.trim_request.take()
    }

    /// Whether a dialog (the delete confirmation, the edit or upload dialog, its trimmer)
    /// is open.
    #[must_use]
    pub fn has_dialog(&self) -> bool {
        self.confirm.is_some() || self.edit.is_some() || self.upload.is_some()
    }

    /// Opens the upload dialog for `guild_id` (community settings' "Upload sound", #1573).
    pub fn open_upload(&mut self, guild_id: Snowflake) {
        self.menu = None;
        self.uploads_opened += 1;
        self.upload = Some(upload::Form::opened(guild_id, self.uploads_opened));
    }

    /// Opens the edit dialog of a sound of `guild_id`, if the user may edit it.
    pub fn open_edit(&mut self, app: &App, guild_id: Snowflake, sound_id: Snowflake) {
        if can_manage_sound(app, guild_id, sound_id) {
            self.edit = edit::Form::open(app, guild_id, sound_id);
        }
    }

    /// Asks before a sound of `guild_id` is deleted, if the user may delete it.
    pub fn ask_delete(&mut self, app: &App, guild_id: Snowflake, sound_id: Snowflake) {
        if can_manage_sound(app, guild_id, sound_id) {
            self.confirm = Some(PendingDelete { guild_id, sound_id });
        }
    }

    /// Follows the store: the edit dialog closes once its changes are saved; the popout and
    /// every dialog close when the instance turns out not to have the soundboard, or after a
    /// logout (#1407).
    pub fn sync(&mut self, app: &App) {
        if !app.session.soundboard.is_supported() {
            // The trimmer's preview, if one plays, is the store's to stop: a logout already
            // stopped it, and nothing opens the dialog on an instance without the soundboard.
            let _ = self.close();
            return;
        }
        if self.edit.as_mut().is_some_and(|form| form.sync(app)) {
            self.edit = None;
        }
    }

    /// Escape: closes the innermost layer: the delete confirmation, the edit dialog, the
    /// trimmer, the upload dialog, the sound menu, then the popout. What it says to the store
    /// (the trimmer's preview stops with it).
    pub fn escape(&mut self) -> Vec<UserAction> {
        if self.confirm.is_some() {
            self.confirm = None;
        } else if self.edit.is_some() {
            self.edit = None;
        } else if let Some(form) = &mut self.upload {
            if let Some(trim) = form.trimmer.take() {
                self.outline_request = None;
                self.trim_request = None;
                return stop_preview(&trim);
            }
            self.upload = None;
            self.file_request = None;
            self.pick_request = None;
        } else if self.menu.is_some() {
            self.menu = None;
        } else {
            return self.close();
        }
        Vec::new()
    }

    /// The window shows another account (#1379): the sound menu and the upload, edit and
    /// delete dialogs close, with the file reads they wait for, so that a sound is never
    /// uploaded to (or edited in) a community of the account shown next. The popout stays.
    /// What the leaving account's store is to hear (the trimmer's preview stops).
    pub fn leave_account(&mut self) -> Vec<UserAction> {
        let stop = self
            .upload
            .as_ref()
            .and_then(|form| form.trimmer.as_ref())
            .map(stop_preview)
            .unwrap_or_default();
        self.menu = None;
        self.upload = None;
        self.edit = None;
        self.confirm = None;
        self.file_request = None;
        self.pick_request = None;
        self.outline_request = None;
        self.trim_request = None;
        stop
    }

    /// Closes the popout and everything in it. The search is kept. What it says to the store
    /// (the trimmer's preview stops with it).
    pub fn close(&mut self) -> Vec<UserAction> {
        let stop = self
            .upload
            .as_ref()
            .and_then(|form| form.trimmer.as_ref())
            .map(stop_preview)
            .unwrap_or_default();
        self.open = false;
        self.anchor = None;
        // A popout opened again starts at the top.
        self.viewport = None;
        self.menu = None;
        self.upload = None;
        self.edit = None;
        self.confirm = None;
        self.file_request = None;
        self.pick_request = None;
        self.outline_request = None;
        self.trim_request = None;
        stop
    }
}

/// `StopPreview` when `trim`'s selection plays.
fn stop_preview(trim: &trimmer::State) -> Vec<UserAction> {
    if trim.is_playing() {
        vec![UserAction::StopPreview]
    } else {
        Vec::new()
    }
}

/// A sound to delete once the user confirms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingDelete {
    pub guild_id: Snowflake,
    pub sound_id: Snowflake,
}

/// The menu of one sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundMenu {
    /// `None` for a default sound.
    pub guild_id: Option<Snowflake>,
    pub sound_id: Snowflake,
}

/// What the user did in the popout.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Click outside the popout, or Escape.
    Close,
    Search(String),
    /// The list scrolled, or its viewport changed size.
    Scrolled(picker::Viewport),
    /// A sound was clicked: play it for everyone in the channel.
    Play {
        sound_id: Snowflake,
        source_guild_id: Option<Snowflake>,
    },
    /// A tile's preview button: play the sound for oneself only.
    Preview {
        guild_id: Option<Snowflake>,
        sound_id: Snowflake,
    },
    /// A star was clicked; the key is the sound's `favourite_key`.
    ToggleFavourite(String),
    /// A sound was right-clicked.
    OpenMenu {
        guild_id: Option<Snowflake>,
        sound_id: Snowflake,
    },
    CloseMenu,
    /// "Edit sound" in the menu: open the edit dialog.
    OpenEdit,
    Edit(edit::Message),
    /// "Delete sound" in the menu: ask first.
    Delete,
    /// "Delete" in the confirmation.
    ConfirmDelete,
    /// "Cancel" in the confirmation.
    CancelDelete,
    /// "Try again" under a list that could not be loaded.
    Retry,
    /// The "+" of the current guild, or "Upload a sound".
    OpenUpload,
    Upload(upload::Message),
}

/// The control bar's soundboard button: opens the popout (the store then fetches the
/// lists it shows), or closes it.
pub fn toggle(state: &mut State) -> Vec<UserAction> {
    toggle_at(state, None)
}

/// A soundboard button: [`toggle`], with the popout anchored to the voice panel's button at
/// `anchor` when there is one.
pub fn toggle_at(state: &mut State, anchor: Option<Rectangle>) -> Vec<UserAction> {
    if state.open {
        state.close()
    } else {
        state.open = true;
        state.anchor = anchor;
        vec![UserAction::OpenSoundboard]
    }
}

/// Applies `message` to the view state and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Close => return state.close(),
        Message::Search(query) => state.query = query,
        Message::Scrolled(viewport) => state.viewport = Some(viewport),
        Message::Preview { guild_id, sound_id } => {
            let Some(sound) = app.voice.soundboard.sound(guild_id, sound_id) else {
                return Vec::new();
            };
            return vec![UserAction::PreviewSound {
                guild_id,
                sound_id,
                volume: Some(sound.volume),
            }];
        }
        Message::Play {
            sound_id,
            source_guild_id,
        } => {
            return vec![UserAction::PlaySound {
                sound_id,
                source_guild_id,
            }];
        }
        Message::ToggleFavourite(key) => {
            state.menu = None;
            return vec![UserAction::ToggleFavouriteSound(key)];
        }
        Message::OpenMenu { guild_id, sound_id } => {
            state.menu = Some(SoundMenu { guild_id, sound_id });
        }
        Message::CloseMenu => state.menu = None,
        Message::OpenEdit => {
            if let Some(SoundMenu {
                guild_id: Some(guild_id),
                sound_id,
            }) = state.menu.take()
                && can_manage_sound(app, guild_id, sound_id)
            {
                state.edit = edit::Form::open(app, guild_id, sound_id);
            }
        }
        Message::Edit(message) => {
            let Some(form) = &mut state.edit else {
                return Vec::new();
            };
            match edit::update(form, message, app) {
                edit::Outcome::None => {}
                edit::Outcome::Close => state.edit = None,
                edit::Outcome::Action(action) => return vec![action],
            }
        }
        Message::Delete => {
            if let Some(SoundMenu {
                guild_id: Some(guild_id),
                sound_id,
            }) = state.menu.take()
                && can_manage_sound(app, guild_id, sound_id)
            {
                state.confirm = Some(PendingDelete { guild_id, sound_id });
            }
        }
        Message::ConfirmDelete => {
            if let Some(PendingDelete { guild_id, sound_id }) = state.confirm.take()
                && can_manage_sound(app, guild_id, sound_id)
            {
                return vec![UserAction::DeleteSound { guild_id, sound_id }];
            }
        }
        Message::CancelDelete => state.confirm = None,
        // Opening again asks for the lists that failed.
        Message::Retry => return vec![UserAction::OpenSoundboard],
        Message::OpenUpload => {
            state.menu = None;
            if let Some(guild_id) = picker::current_guild(app) {
                state.uploads_opened += 1;
                state.upload = Some(upload::Form::opened(guild_id, state.uploads_opened));
            }
        }
        Message::Upload(message) => {
            let Some(form) = &mut state.upload else {
                return Vec::new();
            };
            match upload::update(form, message) {
                upload::Outcome::None => {}
                upload::Outcome::Close => {
                    let stop = form.trimmer.as_ref().map(stop_preview).unwrap_or_default();
                    state.upload = None;
                    state.outline_request = None;
                    state.trim_request = None;
                    return stop;
                }
                upload::Outcome::Read(request) => state.file_request = Some(request),
                upload::Outcome::Pick(request) => state.pick_request = Some(request),
                upload::Outcome::Outline(request) => state.outline_request = Some(request),
                upload::Outcome::Trim(request) => state.trim_request = Some(request),
                upload::Outcome::Actions(actions) => return actions,
            }
        }
    }
    Vec::new()
}

/// The delete confirmation, while one is asked for.
#[must_use]
pub fn confirm_model(app: &App, state: &State) -> Option<confirm::Confirm> {
    let pending = state.confirm?;
    let sound = app
        .voice
        .soundboard
        .sound(Some(pending.guild_id), pending.sound_id)?;
    Some(confirm::delete_sound(&sound.name))
}

/// The images the popout shows now (none while it is closed): the guild icons of the
/// section titles, the custom emoji and Twemoji of the tiles, and those of an open dialog's
/// emoji field. The shell requests them with the main screen's (`media::wanted`).
#[must_use]
pub fn wanted(app: &App, state: &State) -> Vec<Url> {
    if !state.open {
        return Vec::new();
    }
    let model = picker::model(app, state);
    let mut urls: Vec<Url> = Vec::new();
    for section in &model.sections {
        if let picker::SectionIcon::Guild { url: Some(url), .. } = &section.icon {
            urls.push(url.clone());
        }
        urls.extend(
            section
                .rows
                .iter()
                .flatten()
                .filter_map(|tile| tile.emoji_url.clone()),
        );
    }
    urls.extend(dialog_wanted(app, state));
    urls.sort();
    urls.dedup();
    urls
}

/// The images of the open dialog's emoji field (edit or upload).
#[must_use]
pub fn dialog_wanted(app: &App, state: &State) -> Vec<Url> {
    let mut urls = Vec::new();
    if let Some(form) = &state.edit {
        urls.extend(edit::wanted(app, form));
    }
    if let Some(form) = &state.upload {
        urls.extend(edit::field_wanted(app, &form.emoji, form.guild_id));
    }
    urls
}

/// The animations the open dialog's emoji field plays (#1575).
#[must_use]
pub fn dialog_wanted_animated(app: &App, state: &State) -> Vec<Url> {
    let mut urls = Vec::new();
    if let Some(form) = &state.edit {
        urls.extend(edit::wanted_animated(app, form));
    }
    if let Some(form) = &state.upload {
        urls.extend(edit::field_wanted_animated(app, &form.emoji, form.guild_id));
    }
    urls
}

/// The instance's endpoints, once logged in.
pub(crate) fn endpoints(app: &App) -> Option<&Endpoints> {
    match &app.session.auth {
        flaxative_core::Auth::LoggedIn { endpoints, .. } => Some(endpoints),
        _ => None,
    }
}

/// The animations of the popout's tiles that play now ([`picker::TileModel::emoji_animated`]:
/// in view, and under the grid's rule or shown as playing; #1525), and those of an open
/// dialog's emoji field (#1575); none while it is closed.
/// The shell plays them with the main screen's (`media::wanted`, `State::playing`).
#[must_use]
pub fn wanted_animated(app: &App, state: &State) -> Vec<Url> {
    if !state.open {
        return Vec::new();
    }
    let model = picker::model(app, state);
    let mut urls: Vec<Url> = model
        .sections
        .iter()
        .flat_map(|section| section.rows.iter().flatten())
        .filter_map(|tile| tile.emoji_animated.clone())
        .collect();
    // The emoji fields of the edit and upload dialogs (#1575).
    urls.extend(dialog_wanted_animated(app, state));
    urls.sort();
    urls.dedup();
    urls
}

/// An emoji and the URL of its image at the size it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiImage {
    pub emoji: EmojiRef,
    pub url: Option<Url>,
    /// The animation that plays now, for an animated custom emoji whose rule lets it play
    /// (#1525): its frame at the window's clock once loaded, the still image meanwhile.
    pub animated: Option<Url>,
}

impl EmojiImage {
    /// A still emoji: nothing plays.
    #[must_use]
    pub fn still(emoji: EmojiRef, url: Option<Url>) -> Self {
        Self {
            emoji,
            url,
            animated: None,
        }
    }
}

/// The URL of `emoji`'s animation asked for at `rung`, when it is an animated custom emoji.
#[must_use]
pub(crate) fn animation_url(emoji: &EmojiRef, app: &App, rung: u16) -> Option<Url> {
    matches!(emoji, EmojiRef::Custom { animated: true, .. })
        .then(|| crate::widgets::emoji::url_at(emoji, endpoints(app)?, rung, true))
        .flatten()
}

/// The picture a custom emoji draws with the images loaded so far: the animation's frame at
/// `elapsed` (the window's clock) while it plays and has loaded, else the still image.
#[must_use]
pub fn custom_handle(emoji: &EmojiImage, images: &Images, elapsed: Duration) -> Option<Handle> {
    emoji
        .animated
        .as_ref()
        .and_then(|url| images.picture(url))
        .map(|picture| picture.frame_at(elapsed).clone())
        .or_else(|| emoji.url.as_ref().and_then(|url| images.get(url).cloned()))
}

/// `emoji` in a `size` box: its image once loaded (an animation's frame at `elapsed` while
/// it plays), else the system's glyph (Unicode) or nothing (custom), as `widgets::emoji`
/// draws them.
pub(crate) fn emoji_view<'a, M: 'a>(
    emoji: &EmojiImage,
    size: f32,
    images: &Images,
    elapsed: Duration,
) -> Element<'a, M> {
    let loaded: Option<Element<'a, M>> = match &emoji.emoji {
        EmojiRef::Unicode(_) => emoji
            .url
            .as_ref()
            .and_then(|url| images.svg(url))
            .map(|handle| {
                svg(handle.clone())
                    .width(size)
                    .height(size)
                    .content_fit(ContentFit::Contain)
                    .into()
            }),
        EmojiRef::Custom { .. } => custom_handle(emoji, images, elapsed).map(|handle| {
            image(handle)
                .width(size)
                .height(size)
                .content_fit(ContentFit::Contain)
                .into()
        }),
    };
    let content = loaded.unwrap_or_else(|| match &emoji.emoji {
        EmojiRef::Unicode(glyph) => text(glyph.clone())
            .size(size * 0.8)
            .line_height(iced::Pixels(size))
            .into(),
        EmojiRef::Custom { .. } => iced::widget::Space::new().width(size).height(size).into(),
    });
    container(content)
        .width(size)
        .height(size)
        .center(size)
        .into()
}

/// A dialog's card: the popout's colours, rounded, with a border.
pub(crate) fn card<'a, M: 'a>(content: Element<'a, M>, width: f32, padding: f32) -> Element<'a, M> {
    container(content)
        .width(width)
        .padding(padding)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                text_color: Some(colors.text_primary),
                border: border::rounded(8.0)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

/// The popout, with the sound menu over it when one is open.
/// `elapsed` is the window's animation clock.
pub fn view<'a>(
    app: &App,
    state: &State,
    images: &Images,
    elapsed: Duration,
) -> Element<'a, Message> {
    picker::view(&picker::model(app, state), state, images, elapsed)
}

/// The dialog open over the popout, if any: the delete confirmation, the edit dialog, the
/// upload dialog or its trimmer. The main screen centres it in the window. `elapsed` is the
/// window's animation clock, for the emoji fields' animated emoji.
pub fn dialog<'a>(
    app: &App,
    state: &State,
    images: &Images,
    elapsed: Duration,
) -> Option<Element<'a, Message>> {
    if let Some(dialog) = confirm_model(app, state) {
        return Some(confirm::view(
            &dialog,
            Message::ConfirmDelete,
            Message::CancelDelete,
        ));
    }
    if let Some(form) = &state.edit {
        return Some(edit::view(form, &edit::model(form, app), images, elapsed).map(Message::Edit));
    }
    let form = state.upload.as_ref()?;
    Some(match &form.trimmer {
        Some(trim) => trimmer::view(&trimmer::model(trim, app.voice.soundboard.previewing))
            .map(|message| Message::Upload(upload::Message::Trimmer(message))),
        None => upload::view(form, &upload::model(form, app), images, elapsed).map(Message::Upload),
    })
}

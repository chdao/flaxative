//! Settings → Profile, the panel of section `profile-customization` (Profile spec §7, §8 "The
//! page" and "The preview"; `MP/MyProfileTab.tsx:798-976`, `MyProfileTab.module.css`, the
//! uploaders of `MP/my_profile_tab/`).
//!
//! ```text
//! Profile customization
//! Edit your profile appearance and see a live preview
//!
//!  Username                                  +--------------------------+
//!    charlie              [Change username]  | banner / accent colour   |
//!  Display name                              | (avatar)                 |
//!    [ Charlie                           ]   | Charlie                  |
//!  Pronouns                                  | charlie · they/them      |
//!    [                                   ]   | bio …                    |
//!  Avatar                                    +--------------------------+
//!    [Change avatar] [Remove avatar]
//!  Banner
//!    [Change banner] [Remove banner]     or: Profile banners are not enabled on this instance.
//!  Accent color
//!    [#4641D9         ✎]
//!    Customizes the border and banner color on your profile
//!  About me                                                         317
//!    [ multi-line                        ]
//!    You can use links, emoji, and Markdown.
//! ```
//!
//! The form and the preview are side by side (the preview at the right edge) while the
//! window is at least 1024 px wide, stacked below that, the preview centred
//! (`.contentLayout`, `.previewColumn`). What the fields show is the store's
//! (`selectors::profile_edit::page`); every change is a `ProfileAction::Edit` for it, and
//! nothing is sent before the bar's "Save changes".
//!
//! Pictures take the file dialog through the shell ([`Outcome::Pick`], the injected
//! `Dialogs` and `LocalFiles`, as the community Overview does). A picked image the account
//! may upload is read ([`Outcome::Read`]) for its picture: a still avatar opens the crop step
//! ("Crop avatar", round, at most 1024 px, `AssetCropModal.tsx` for `AssetType.AVATAR`),
//! whose "Save avatar" hands the PNG to the shell to be named ([`Outcome::Keep`]) and whose
//! "Skip cropping" takes the file as picked. A GIF, APNG or animated WebP (told by its bytes,
//! not its name: `LocalFiles::describe` takes the type from the extension first, so a GIF
//! named `.png` is `image/png`, spec §15), an SVG, a banner, and a file the store will refuse
//! go into the draft as picked; the store checks them and the refusal shows as the
//! original's alert ("Couldn't upload avatar", …). The pictures of picked files stay here and
//! are drawn by the preview card ([`pictures`]); they never enter the store.
//!
//! On a server with member cosmetics the page ends with the "Name style" card (member
//! cosmetics plan Task 30, spec §5.8): the banner and font picker (`cosmetics_picker`) for
//! every community at once, whose "Use in all my communities" sends what was picked
//! (`UserAction::CosmeticsEverywhere`); opening the tab has the store fetch what it lists
//! (`UserAction::OpenCosmeticsPicker`). Without the capability it is not drawn.
//!
//! The preview is the profile popout's card over `selectors::profile_edit::preview`, its
//! buttons inert. When the tab opens, the own profile is fetched once ([`sync`]) for what the
//! user object does not carry; until it arrives the card shows the user object.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use fluxer_core::admin::form::ImageValue;
use fluxer_core::chat::port::{FileRef, FileSource};
use fluxer_core::profile_edit::images::BANNERS_NOT_ENABLED;
use fluxer_core::profile_edit::{ImageSlot, ProfileAction, ProfileField, UsernameAction};
use fluxer_core::selectors::profile::ProfileLoad;
use fluxer_core::selectors::profile_edit::{self, ProfilePage};
use fluxer_core::{App, SettingsTab, UserAction};
use iced::widget::image::Handle;
use iced::widget::{Column, column, container, responsive, row, text};
use iced::{Center, Fill, Length, Pixels, Shrink};

use crate::Element;
use crate::cosmetic_fonts::LoadedFonts;
use crate::screens::main::cosmetics_picker;
use crate::screens::main::dms::group_settings::{self, Crop};
use crate::screens::main::media;
use crate::screens::main::personal_banner;
use crate::screens::main::profile_popout::{self, Pictures};
use crate::theme::Theme;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM};
use crate::theme::palette;
use crate::widgets::text_input::{error_text, field, multiline, synced};
use crate::widgets::{button as buttons, color_field, form, modal};
use fluxer_core::selectors::cosmetics::personal_card;

/// `PROFILE_CUSTOMIZATION_DESCRIPTOR` (`UserMessageDescriptors.ts:236`): the section's title.
pub const PROFILE_CUSTOMIZATION: &str = "Profile customization";
/// `EDIT_YOUR_PROFILE_APPEARANCE_AND_SEE_A_LIVE_DESCRIPTOR` (`MyProfileTab.tsx:114`).
pub const DESCRIPTION: &str = "Edit your profile appearance and see a live preview";
/// `MyProfileTabUsernameSection.tsx:74`.
pub const USERNAME: &str = "Username";
/// `MyProfileTabUsernameSection.tsx:101`.
pub const CHANGE_USERNAME: &str = fluxer_core::profile_edit::username::CHANGE_USERNAME;
/// `DISPLAY_NAME_DESCRIPTOR` (`UserMessageDescriptors.ts:251`).
pub const DISPLAY_NAME: &str = "Display name";
/// `PRONOUNS_DESCRIPTOR` (`SharedDescriptors.ts:787`).
pub const PRONOUNS: &str = "Pronouns";
/// `AvatarUploader.tsx:423, 433, 443`.
pub const AVATAR: &str = "Avatar";
pub const CHANGE_AVATAR: &str = "Change avatar";
pub const REMOVE_AVATAR: &str = "Remove avatar";
/// `BannerUploader.tsx:342, 354, 365`.
pub const BANNER: &str = "Banner";
pub const CHANGE_BANNER: &str = "Change banner";
pub const REMOVE_BANNER: &str = "Remove banner";
/// `ACCENT_COLOR_DESCRIPTOR` (`UserMessageDescriptors.ts:659`).
pub const ACCENT_COLOR: &str = "Accent color";
/// `CUSTOMIZES_THE_BORDER_AND_BANNER_COLOR_ON_YOUR_DESCRIPTOR` (`AccentColorPicker.tsx:14`).
pub const ACCENT_COLOR_DESCRIPTION: &str = "Customizes the border and banner color on your profile";
/// `DEFAULT_PROFILE_ACCENT_COLOR` (`AccentColorPicker.tsx:11`): what the field shows while
/// the accent colour is the default (`null`).
pub const DEFAULT_ACCENT_COLOR: u32 = 0x0046_41D9;
/// `ABOUT_ME_DESCRIPTOR` (`UserMessageDescriptors.ts:679`): the bio's label.
pub const ABOUT_ME: &str = "About me";
/// `DOC_I_M_FROM_THE_FUTURE_I_CAME_DESCRIPTOR` (`UserMessageDescriptors.ts:130`): the bio's
/// placeholder.
pub const BIO_PLACEHOLDER: &str = "Doc, I'm from the future. I came here in a time machine that you invented. Now, I need your help to get back to the year 1985.";
/// `BioEditor.tsx:289`: the line under the bio.
pub const BIO_DESCRIPTION: &str = "You can use links, emoji, and Markdown.";
/// `CROP_AVATAR_TITLE_DESCRIPTOR`, `AVATAR_CROP_DESCRIPTION_DESCRIPTOR` with the avatar's
/// recommended minimum (256 × 256), `SAVE_AVATAR_DESCRIPTOR` (`AssetCropModal.tsx:35, 68,
/// 115`).
pub const CROP_TITLE: &str = "Crop avatar";
pub const CROP_DESCRIPTION: &str = "Drag to reposition your avatar and use the scroll wheel or pinch to zoom. The recommended minimum size is 256×256 pixels.";
pub const SAVE_AVATAR: &str = "Save avatar";
/// The member cosmetics card (spec §5.8, the plan's strings).
pub const NAME_STYLE: &str = "Name style";
pub const USE_IN_ALL_MY_COMMUNITIES: &str = "Use in all my communities";
/// Profile local time (#1094; `MP/my_profile_tab/TimezoneProfileSettings.tsx`): the row's
/// title and line, its button, and the modal's strings ("Fluxer" is the instance's product
/// name, `RuntimeConfig.productName`).
pub const PROFILE_LOCAL_TIME: &str = "Profile local time";
pub const LOCAL_TIME_SUMMARY: &str = "Set your time zone once so Fluxer can keep your UTC offset \
                                      current when daylight saving time changes. Other people \
                                      can only see your UTC offset, not your exact time zone \
                                      identifier.";
pub const EDIT_LOCAL_TIME: &str = "Edit profile local time";
pub const TIME_ZONE: &str = "Time zone";
pub const SEARCH_TIME_ZONES: &str = "Search time zones";
pub const NOT_SET: &str = "Not set";
pub const TIME_ZONE_HELP: &str =
    "Choose the time zone Fluxer uses to calculate your UTC offset for profile local time.";
pub const TIME_ZONE_PRIVACY_NOTE: &str = "Other people can only see your current UTC offset when \
     you choose to share profile local time. They do not see your exact time zone identifier, \
     such as America/New_York. Fluxer stores that identifier only so the offset can update \
     automatically when daylight saving time changes.";
pub const EVERYONE: &str = "Everyone";
pub const EVERYONE_DESCRIPTION: &str =
    "Allow anyone who can view your full profile to see your local time";
pub const FRIENDS: &str = "Friends";
pub const FRIENDS_DESCRIPTION: &str = "Allow your friends to see your local time";
pub const COMMUNITY_MEMBERS: &str = "Community members";
pub const COMMUNITY_MEMBERS_DESCRIPTION: &str =
    "Allow members from communities you're in to see your local time";
/// The refused-image alert's button, as the community Overview's alert.
pub const CLOSE: &str = crate::screens::main::message_actions::confirm::CLOSE;

/// `.contentLayout`'s media query: side by side from a 1024 px window. The panel is the
/// window less the navigation and the content's gutters, at most the content's width: it is
/// at least this wide exactly when the window is at least 1024 px.
pub const WIDE_FROM: f32 = 1024.0 - super::nav::WIDTH - 2.0 * super::CONTENT_GUTTER;
/// `.contentLayout { gap: 1.5rem }` stacked; `.formColumn { gap: 1.5rem }`.
const STACKED_GAP: f32 = 24.0;
const ROWS_GAP: f32 = 24.0;
/// `.contentLayout { gap: clamp(2rem, 3vw, 3.5rem) }` side by side.
const WIDE_GAP_MIN: f32 = 32.0;
const WIDE_GAP_MAX: f32 = 56.0;
/// The uploaders' `.label { margin-bottom: 0.5rem; font-weight: 500; font-size: 0.875rem }`
/// and `.buttonGroup { gap: 0.5rem; margin-bottom: 0.75rem }`.
const LABEL_SIZE: f32 = 14.0;
const LABEL_LINE_HEIGHT: f32 = 20.0;
const LABEL_GAP: f32 = 8.0;
const BUTTONS_GAP: f32 = 8.0;
const BUTTONS_BOTTOM: f32 = 12.0;
/// Between the username and "Change username".
const NAME_GAP: f32 = 16.0;
/// `Button small`: 2rem high.
const SMALL_BUTTON: f32 = 32.0;
/// `.description { font-size: 0.875rem }`, `.inputFooter`.
const NOTE_SIZE: f32 = 14.0;
const NOTE_LINE_HEIGHT: f32 = 19.0;
/// `BioEditor.module.css`: `.editor [data-channel-textarea] { min-height: 6.25rem }` (four
/// 20 px lines and the padding); `.description { margin-top: 0.5rem }`.
const BIO_ROWS: u16 = 4;
const BIO_DESCRIPTION_GAP: f32 = 8.0;
/// `CharacterCounter.module.css`: `.counter { 0.75rem / 1rem }`, in the danger colour under
/// 50 left (`isNearingLimit`).
const COUNTER_SIZE: f32 = 12.0;
const COUNTER_LINE_HEIGHT: f32 = 16.0;
const COUNTER_NEAR: i64 = 50;

/// A picked file the shell reads ([`Outcome::Read`]) and hands back as [`Message::Read`].
#[derive(Clone, PartialEq, Eq)]
pub struct ReadRequest {
    pub slot: ImageSlot,
    pub file: FileRef,
    pub path: PathBuf,
    /// Read at most this many bytes (the account's `avatar_max_size`).
    pub max: usize,
}

impl fmt::Debug for ReadRequest {
    /// The slot and the file's id: no name, no path.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadRequest")
            .field("slot", &self.slot)
            .field("file", &self.file.id)
            .field("max", &self.max)
            .finish_non_exhaustive()
    }
}

/// The crop step of a picked avatar.
#[derive(Clone, PartialEq)]
pub struct AvatarCrop {
    pub crop: Crop,
    /// The pick.
    pub file: FileRef,
    /// Its picture as read: the preview after "Skip cropping".
    picture: Handle,
}

impl fmt::Debug for AvatarCrop {
    /// The pick's id: no name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AvatarCrop")
            .field("crop", &self.crop)
            .field("file", &self.file.id)
            .finish_non_exhaustive()
    }
}

/// What the page keeps between frames: the crop step, the pictures of the picked files and
/// whether the own profile was asked for since the tab opened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// "Crop avatar", while open.
    pub crop: Option<AvatarCrop>,
    /// The picture of "Save avatar", until the shell names its PNG.
    cropped: Option<Handle>,
    /// The pictures of picked files, by file id.
    previews: HashMap<u64, Handle>,
    /// The own profile was asked for since the tab opened.
    fetched: bool,
    /// The "Name style" card's draft (member cosmetics).
    pub name_style: cosmetics_picker::State,
    /// The picker's lists were asked for since the tab opened.
    name_style_fetched: bool,
    /// The "Your banner" card of the "Name style" card (personal name banners, Task 8).
    pub your_banner: personal_banner::State,
    /// The account the draft and `name_style_fetched` belong to (its server and user): the
    /// state is window-wide, so when the window shows another account both start over, and
    /// one account's banner is never sent to another's server.
    name_style_owner: Option<(url::Url, fluxer_proto::Snowflake)>,
    /// "Profile local time"'s modal is open (#1094).
    pub local_time: bool,
}

impl State {
    /// The picture of a picked file, once read.
    #[must_use]
    pub fn preview(&self, file_id: u64) -> Option<&Handle> {
        self.previews.get(&file_id)
    }
}

/// What the user did on the page, and what the shell answered.
#[derive(Clone, PartialEq)]
pub enum Message {
    GlobalName(String),
    Pronouns(String),
    Bio(String),
    /// A colour typed or picked.
    AccentColor(u32),
    /// The colour picker's "Reset": back to the default (`null`).
    AccentReset,
    /// "Change avatar", "Change banner".
    Change(ImageSlot),
    /// "Remove avatar", "Remove banner".
    Remove(ImageSlot),
    /// The file the open dialog answered with, as `LocalFiles` names it (`None`:
    /// cancelled).
    Picked(ImageSlot, Option<FileRef>),
    /// The picked file was read (`None`: it could not be).
    Read {
        slot: ImageSlot,
        file: FileRef,
        bytes: Option<Arc<Vec<u8>>>,
    },
    /// The crop step.
    Crop(group_settings::Message),
    /// The shell named the cropped PNG.
    Cropped(FileRef),
    /// "Close" on the refused-image alert.
    DismissNotice,
    /// "Change username".
    ChangeUsername,
    /// Anything the preview card sends: its buttons do nothing.
    Preview,
    /// The "Name style" card (member cosmetics).
    NameStyle(cosmetics_picker::Message),
    /// Its "Your banner" card (personal name banners).
    YourBanner(personal_banner::Message),
    /// "Community tag" (#1530): wear this community's tag (`None`: none).
    WearTag(Option<fluxer_proto::Snowflake>),
    /// "Edit profile local time" (#1094).
    OpenLocalTime,
    /// The local time modal's X, Escape or backdrop.
    CloseLocalTime,
    /// A time zone picked, or (`None`) "Not set".
    TimeZone(Option<String>),
    /// A switch of the local time modal: this `ProfileFieldPrivacyFlags` bit on or off.
    LocalTimePrivacy(u32, bool),
    /// A badge's switch: shown to other people or not (#1095).
    BadgeShown(String, bool),
    /// A badge variant's switch.
    BadgeVariant(fluxer_core::profile_edit::badges::BadgeVariant, bool),
    /// "Try again" of the badges.
    RetryBadges,
}

impl fmt::Debug for Message {
    /// No text typed, no file name, no bytes: lengths and ids only.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let len = |text: &str| format!("<{} bytes>", text.len());
        match self {
            Self::GlobalName(text) => f.debug_tuple("GlobalName").field(&len(text)).finish(),
            Self::Pronouns(text) => f.debug_tuple("Pronouns").field(&len(text)).finish(),
            Self::Bio(text) => f.debug_tuple("Bio").field(&len(text)).finish(),
            Self::AccentColor(color) => f.debug_tuple("AccentColor").field(color).finish(),
            Self::AccentReset => f.write_str("AccentReset"),
            Self::Change(slot) => f.debug_tuple("Change").field(slot).finish(),
            Self::Remove(slot) => f.debug_tuple("Remove").field(slot).finish(),
            Self::Picked(slot, file) => f
                .debug_tuple("Picked")
                .field(slot)
                .field(&file.as_ref().map(|file| file.id))
                .finish(),
            Self::Read { slot, file, bytes } => f
                .debug_struct("Read")
                .field("slot", slot)
                .field("file", &file.id)
                .field("bytes", &bytes.as_ref().map(|bytes| bytes.len()))
                .finish(),
            Self::Crop(message) => f.debug_tuple("Crop").field(message).finish(),
            Self::Cropped(file) => f.debug_tuple("Cropped").field(&file.id).finish(),
            Self::DismissNotice => f.write_str("DismissNotice"),
            Self::ChangeUsername => f.write_str("ChangeUsername"),
            Self::Preview => f.write_str("Preview"),
            Self::NameStyle(message) => f.debug_tuple("NameStyle").field(message).finish(),
            Self::YourBanner(message) => f.debug_tuple("YourBanner").field(message).finish(),
            Self::WearTag(guild) => f.debug_tuple("WearTag").field(&guild.is_some()).finish(),
            Self::OpenLocalTime => f.write_str("OpenLocalTime"),
            Self::CloseLocalTime => f.write_str("CloseLocalTime"),
            Self::TimeZone(zone) => f
                .debug_tuple("TimeZone")
                .field(&zone.as_deref().map(len))
                .finish(),
            Self::LocalTimePrivacy(flag, on) => f
                .debug_tuple("LocalTimePrivacy")
                .field(flag)
                .field(on)
                .finish(),
            Self::BadgeShown(key, on) => f.debug_tuple("BadgeShown").field(key).field(on).finish(),
            Self::BadgeVariant(variant, on) => f
                .debug_tuple("BadgeVariant")
                .field(variant)
                .field(on)
                .finish(),
            Self::RetryBadges => f.write_str("RetryBadges"),
        }
    }
}

/// What a [`Message`] asks of the shell.
pub enum Outcome {
    None,
    /// Tell the store.
    Action(UserAction),
    /// Show the open dialog for this picture, and answer with [`Message::Picked`].
    Pick(ImageSlot),
    /// Read the picked file, and answer with [`Message::Read`].
    Read(ReadRequest),
    /// Name the cropped avatar's PNG (`LocalFiles::keep_pasted`), and answer with
    /// [`Message::Cropped`].
    Keep(Arc<Vec<u8>>),
}

impl fmt::Debug for Outcome {
    /// The cropped PNG as its length, never its bytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Action(action) => f.debug_tuple("Action").field(action).finish(),
            Self::Pick(slot) => f.debug_tuple("Pick").field(slot).finish(),
            Self::Read(request) => f.debug_tuple("Read").field(request).finish(),
            Self::Keep(png) => write!(f, "Keep(<{} bytes>)", png.len()),
        }
    }
}

fn edit(field: ProfileField) -> Outcome {
    Outcome::Action(UserAction::Profile(ProfileAction::Edit(field)))
}

fn set_image(slot: ImageSlot, file: Option<FileRef>) -> Outcome {
    edit(match slot {
        ImageSlot::Avatar => ProfileField::Avatar(file),
        ImageSlot::Banner => ProfileField::Banner(file),
    })
}

/// The media type without parameters, in lower case.
fn media_type(file: &FileRef) -> String {
    file.content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// Whether `bytes` are a picture that must be sent as it is, never decoded into a still: a
/// GIF (the store takes every GIF as animated), an animated PNG (an `acTL` chunk before the
/// first `IDAT`) or an animated WebP (`VP8X` with its animation flag). Told by the bytes,
/// whatever the file's name says.
#[must_use]
pub fn keeps_its_bytes(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return true;
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut at = 8;
        while let Some(header) = bytes.get(at..at + 8) {
            let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
            match &header[4..8] {
                b"acTL" => return true,
                b"IDAT" | b"IEND" => return false,
                _ => {}
            }
            let Some(next) = usize::try_from(length)
                .ok()
                .and_then(|length| at.checked_add(12)?.checked_add(length))
            else {
                return false;
            };
            at = next;
        }
        return false;
    }
    // RIFF <size> WEBP VP8X <size> <flags>: bit 1 of the flags is the animation.
    bytes.len() > 20
        && bytes.starts_with(b"RIFF")
        && &bytes[8..12] == b"WEBP"
        && &bytes[12..16] == b"VP8X"
        && bytes[20] & 0x02 != 0
}

/// Applies `message` and says what the shell has to do.
pub fn update(state: &mut State, message: Message, app: &App) -> Outcome {
    let limits = fluxer_core::profile_edit::limits(&app.session);
    match message {
        Message::GlobalName(name) => edit(ProfileField::GlobalName(name)),
        Message::Pronouns(pronouns) => edit(ProfileField::Pronouns(pronouns)),
        Message::Bio(bio) => edit(ProfileField::Bio(bio)),
        Message::AccentColor(color) => edit(ProfileField::AccentColor(Some(color))),
        Message::AccentReset => edit(ProfileField::AccentColor(None)),
        Message::Change(ImageSlot::Banner) if !limits.banner => Outcome::None,
        Message::Change(slot) => Outcome::Pick(slot),
        Message::Remove(slot) => set_image(slot, None),
        Message::Picked(_, None) => Outcome::None,
        Message::Picked(slot, Some(file)) => {
            // A file the store will refuse (too large, not an image), an SVG (nothing here
            // draws it) and a file not on disk go as picked; the rest is read first.
            let readable = file.size <= limits.avatar_max
                && matches!(file.source, FileSource::Path(_))
                && media_type(&file).starts_with("image/")
                && media_type(&file) != "image/svg+xml";
            match &file.source {
                FileSource::Path(path) if readable => Outcome::Read(ReadRequest {
                    slot,
                    path: path.clone(),
                    max: usize::try_from(limits.avatar_max).unwrap_or(usize::MAX),
                    file,
                }),
                _ => set_image(slot, Some(file)),
            }
        }
        Message::Read { slot, file, bytes } => read(state, slot, file, bytes),
        Message::Crop(message) => crop(state, message),
        Message::Cropped(file) => match state.cropped.take() {
            Some(picture) => {
                state.previews.insert(file.id, picture);
                set_image(ImageSlot::Avatar, Some(file))
            }
            None => Outcome::None,
        },
        Message::DismissNotice => {
            Outcome::Action(UserAction::Profile(ProfileAction::DismissNotice))
        }
        Message::ChangeUsername => Outcome::Action(UserAction::Profile(ProfileAction::Username(
            UsernameAction::Open,
        ))),
        Message::Preview => Outcome::None,
        Message::OpenLocalTime => {
            state.local_time = true;
            Outcome::None
        }
        Message::CloseLocalTime => {
            state.local_time = false;
            Outcome::None
        }
        // The modal edits the form, as the original's (`form.setValue`): saved with the bar.
        Message::TimeZone(zone) => edit(ProfileField::Timezone(zone)),
        Message::LocalTimePrivacy(flag, on) => edit(ProfileField::TimezonePrivacy { flag, on }),
        Message::BadgeShown(key, shown) => edit(ProfileField::BadgeHidden {
            key,
            hidden: !shown,
        }),
        Message::BadgeVariant(variant, on) => edit(ProfileField::BadgeVariant { variant, on }),
        Message::RetryBadges => Outcome::Action(UserAction::Profile(ProfileAction::RetryBadges)),
        // Saved at once, as a whole; nothing while not live (the rows are off then).
        Message::WearTag(guild) => match fluxer_core::guild_tags::wear_model(app) {
            Some(model) if model.live && model.pending.is_none() && model.worn != guild => {
                Outcome::Action(UserAction::GuildTags(
                    fluxer_core::guild_tags::GuildTagAction::Wear(guild),
                ))
            }
            _ => Outcome::None,
        },
        Message::NameStyle(message) => {
            cosmetics_picker::update(&mut state.name_style, message, app, None)
                .into_iter()
                .next()
                .map_or(Outcome::None, Outcome::Action)
        }
        Message::YourBanner(message) => personal_banner::update(
            &mut state.your_banner,
            &mut state.name_style,
            message,
            app,
            None,
        )
        .into_iter()
        .next()
        .map_or(Outcome::None, Outcome::Action),
    }
}

/// A picked file was read: a still avatar opens the crop step; anything else goes into the
/// draft as picked, its picture kept for the preview.
fn read(state: &mut State, slot: ImageSlot, file: FileRef, bytes: Option<Arc<Vec<u8>>>) -> Outcome {
    let still = slot == ImageSlot::Avatar
        && !matches!(media_type(&file).as_str(), "image/gif" | "image/apng")
        && bytes.as_ref().is_some_and(|bytes| !keeps_its_bytes(bytes));
    // Decoded here (its first frame for an animated one), so the preview draws from the
    // first frame it is shown in.
    let decoded = bytes
        .as_ref()
        .and_then(|bytes| ::image::load_from_memory(bytes).ok())
        .map(|picture| picture.to_rgba8());
    match decoded {
        Some(picture) if still => {
            state.crop = Some(AvatarCrop {
                picture: rgba_handle(&picture),
                crop: Crop::new(file.id, picture),
                file,
            });
            return Outcome::None;
        }
        Some(picture) => {
            state.previews.insert(file.id, rgba_handle(&picture));
        }
        None => {}
    }
    set_image(slot, Some(file))
}

fn rgba_handle(picture: &::image::RgbaImage) -> Handle {
    Handle::from_rgba(picture.width(), picture.height(), picture.as_raw().clone())
}

fn crop(state: &mut State, message: group_settings::Message) -> Outcome {
    use group_settings::Message as Step;
    match message {
        Step::CropCancel => {
            state.crop = None;
            Outcome::None
        }
        Step::CropSkip => match state.crop.take() {
            Some(open) => skip(state, open),
            None => Outcome::None,
        },
        Step::CropSave => {
            let Some(open) = state.crop.take() else {
                return Outcome::None;
            };
            // Untouched and skippable: the file goes as picked (`handleSave`).
            if !open.crop.has_edits() && open.crop.skip {
                return skip(state, open);
            }
            match open.crop.export() {
                Some((png, picture)) => {
                    state.cropped = Some(Handle::from_rgba(
                        picture.width(),
                        picture.height(),
                        picture.into_raw(),
                    ));
                    Outcome::Keep(Arc::new(png))
                }
                None => Outcome::None,
            }
        }
        other => {
            if let Some(open) = state.crop.as_mut() {
                group_settings::crop_step(&mut open.crop, &other);
            }
            Outcome::None
        }
    }
}

/// "Skip cropping": the file goes as picked, its picture as the preview.
fn skip(state: &mut State, open: AvatarCrop) -> Outcome {
    state.previews.insert(open.file.id, open.picture);
    set_image(ImageSlot::Avatar, Some(open.file))
}

fn on_tab(app: &App) -> bool {
    app.ui.settings == Some(SettingsTab::MyProfile)
}

/// Follows the store: while the tab shows, asks for the own profile once per opening (the
/// store's cache answers when it has it) and, on a server with member cosmetics, what the
/// "Name style" card lists (`OpenCosmeticsPicker`, for the first community of the rail: the
/// store asks for every community's list whichever it names); leaving the tab closes the
/// crop step and forgets the card's draft; the pictures go with the form. The card's draft
/// is also forgotten, and its lists asked for again, when the window shows another account.
pub fn sync(state: &mut State, app: &App) -> Vec<UserAction> {
    if app.profile_edit.form.is_none() {
        state.previews.clear();
        state.cropped = None;
    }
    if !on_tab(app) {
        state.fetched = false;
        state.crop = None;
        state.local_time = false;
        state.name_style = cosmetics_picker::State::default();
        state.name_style_fetched = false;
        state.your_banner = personal_banner::State::default();
        return Vec::new();
    }
    let Some(me) = app.session.user() else {
        return Vec::new();
    };
    let owner = Some((app.session.instance.clone(), me.id));
    if state.name_style_owner != owner {
        state.name_style = cosmetics_picker::State::default();
        state.name_style_fetched = false;
        state.your_banner = personal_banner::State::default();
        state.name_style_owner = owner;
    }
    let mut actions = Vec::new();
    if !state.fetched {
        state.fetched = true;
        actions.push(UserAction::FetchProfile {
            user_id: me.id,
            guild_id: None,
        });
    }
    if !state.name_style_fetched && cosmetics_picker::available(app) {
        state.name_style_fetched = true;
        if let Some(guild) = fluxer_core::selectors::sidebar::guild_order(app).first() {
            actions.push(UserAction::OpenCosmeticsPicker(*guild));
        }
    }
    if cosmetics_picker::available(app) {
        actions.extend(personal_banner::sync(
            &mut state.your_banner,
            &mut state.name_style,
            app,
            None,
        ));
    }
    actions
}

/// Whether Escape is the page's: the crop step, the refused-image alert or a confirm of the
/// "Your banner" card is open.
#[must_use]
pub fn takes_escape(state: &State, app: &App) -> bool {
    on_tab(app)
        && (state.crop.is_some()
            || state.local_time
            || app.profile_edit.notice.is_some()
            || state.your_banner.confirm().is_some())
}

/// What Escape closes first: the crop step, then the "Your banner" card's confirm (as in the
/// sheet; a form whose upload is on its way stays), then the refused-image alert.
pub fn escape(state: &mut State, app: &App) -> Option<Vec<UserAction>> {
    if !on_tab(app) {
        return None;
    }
    if state.crop.take().is_some() || std::mem::take(&mut state.local_time) {
        return Some(Vec::new());
    }
    if state.your_banner.escape() {
        return Some(Vec::new());
    }
    app.profile_edit
        .notice
        .is_some()
        .then(|| vec![UserAction::Profile(ProfileAction::DismissNotice)])
}

/// The pictures of the draft's picked avatar and banner, for the preview card.
#[must_use]
pub fn pictures(state: &State, app: &App) -> Pictures {
    let picked = |value: &ImageValue| match value {
        ImageValue::Picked(file) => state.previews.get(&file.id).cloned(),
        ImageValue::Server(_) => None,
    };
    app.profile_edit
        .form
        .as_ref()
        .map_or_else(Pictures::default, |form| Pictures {
            avatar: picked(&form.draft.avatar),
            banner: picked(&form.draft.banner),
        })
}

/// The display name's placeholder: the username (`placeholder={user.username}`).
#[must_use]
pub fn display_name_placeholder(page: &ProfilePage) -> &str {
    &page.global_name_placeholder
}

/// Whether a layer is over the tab: its crop step, "Local time", the refused-image alert,
/// the username modal or the camera test (Settings draws them over the page), so the
/// page's keyboard buttons ("Your banner"'s, #1567) take no key.
#[must_use]
pub fn covered(app: &App, state: &State) -> bool {
    state.crop.is_some()
        || state.local_time
        || app.profile_edit.notice.is_some()
        || fluxer_core::selectors::profile_edit::username(app).is_some()
        || crate::screens::main::camera_preview::model(app, false).is_some()
}

/// `screen` with the crop step or the refused-image alert over it, while the tab shows.
pub fn over<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    app: &App,
    state: &State,
    map: fn(Message) -> M,
) -> Element<'a, M> {
    if !on_tab(app) {
        return screen;
    }
    if let Some(open) = &state.crop {
        let card = group_settings::crop_view_labelled(
            &open.crop,
            CROP_TITLE,
            CROP_DESCRIPTION,
            SAVE_AVATAR,
        )
        .map(move |message| map(Message::Crop(message)));
        return modal::over(
            screen,
            card,
            map(Message::Crop(group_settings::Message::CropCancel)),
        );
    }
    if state.local_time {
        let page = profile_edit::page(app);
        let card = local_time_modal(&page).map(map);
        return modal::over(screen, card, map(Message::CloseLocalTime));
    }
    if let Some(notice) = app.profile_edit.notice {
        let card = modal::card(
            notice.title(),
            Some(map(Message::DismissNotice)),
            modal::description(notice.message()),
            vec![
                buttons::primary(CLOSE)
                    .on_press(map(Message::DismissNotice))
                    .into(),
            ],
            modal::SMALL,
        );
        return modal::over(screen, card, map(Message::DismissNotice));
    }
    screen
}

/// The page with its preview, laid out for the panel's width (side by side from
/// [`WIDE_FROM`]), and, on a server with member cosmetics, the "Name style" card under it
/// (its fonts drawn once `fonts` has them).
pub fn view<'a>(
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    fonts: Option<&'a LoadedFonts>,
) -> Element<'a, Message> {
    let page: Element<'a, Message> = responsive(move |size| {
        let page = profile_edit::page(app);
        layout(&page, Some(preview(app, state, media)), size.width)
    })
    .height(Shrink)
    .into();
    let page = match community_tag(app, media) {
        Some(section) => column![page, section].spacing(ROWS_GAP).into(),
        None => page,
    };
    match name_style(app, state, media, fonts) {
        Some(card) => column![page, card].spacing(ROWS_GAP).into(),
        None => page,
    }
}

/// "Community tag" (#1530): the section's title and its line.
pub const COMMUNITY_TAG: &str = "Community tag";
pub const COMMUNITY_TAG_DESCRIPTION: &str =
    "Wear the tag of one of your communities after your name, everywhere.";
/// The row that wears none.
pub const NO_TAG: &str = "None";
/// Shown when no community of the user's has a tag.
pub const NO_TAGGED_COMMUNITIES: &str = "None of your communities has a tag yet.";
/// Under the rows while the connection is not live.
pub const TAG_NOT_LIVE: &str = "You can change this once you're connected again.";
/// The height of a "Community tag" row.
const TAG_ROW_HEIGHT: f32 = 40.0;
const TAG_ICON: f32 = 24.0;

/// The "Community tag" section: "None", then each community of the user's that has a tag (its
/// icon, name and chip), the one worn checked; a click wears it at once. `None` on a server
/// without community tags.
pub fn community_tag<'a>(app: &App, media: &media::State) -> Option<Element<'a, Message>> {
    use crate::theme::tokens::DARK;
    use crate::widgets::tag_chip::{self, ChipSize};
    let model = fluxer_core::guild_tags::wear_model(app)?;
    let images = crate::screens::main::status_popout::images(
        media,
        crate::screens::main::status_popout::endpoints(app),
    );
    let enabled = model.live && model.pending.is_none();
    let chosen = model.pending.unwrap_or(model.worn);
    let row_of = |guild: Option<fluxer_proto::Snowflake>,
                  content: Element<'a, Message>|
     -> Element<'a, Message> {
        let selected = chosen == guild;
        let radio = iced::widget::radio("", 0u8, selected.then_some(0u8), move |_| {
            Message::WearTag(guild)
        })
        .size(16);
        let line = iced::widget::row![radio, content]
            .spacing(DARK.spacing.s3)
            .align_y(iced::Center)
            .height(TAG_ROW_HEIGHT);
        let mut button = iced::widget::button(line)
            .padding([0, 8])
            .width(Fill)
            .style(move |theme: &Theme, status| {
                let colors = theme.colors();
                let hovered = matches!(
                    status,
                    iced::widget::button::Status::Hovered | iced::widget::button::Status::Pressed
                );
                iced::widget::button::Style {
                    background: (selected || hovered).then(|| {
                        if selected {
                            colors.background_modifier_selected.into()
                        } else {
                            colors.background_modifier_hover.into()
                        }
                    }),
                    text_color: colors.text_primary,
                    border: iced::border::rounded(DARK.radii.md),
                    ..iced::widget::button::Style::default()
                }
            });
        if enabled {
            button = button.on_press(Message::WearTag(guild));
        }
        button.into()
    };
    let mut rows = iced::widget::Column::new().spacing(2).push(row_of(
        None,
        text(NO_TAG)
            .size(form::BODY_SIZE)
            .line_height(iced::Pixels(form::BODY_LINE_HEIGHT))
            .into(),
    ));
    for option in &model.options {
        let picture = option
            .icon
            .as_ref()
            .and_then(|icon| media.images.get(&icon.still))
            .cloned();
        let icon: Element<'a, Message> = match picture {
            Some(handle) => container(iced::widget::image(handle).width(TAG_ICON).height(TAG_ICON))
                .width(TAG_ICON)
                .height(TAG_ICON)
                .clip(true)
                .style(|_: &Theme| container::Style {
                    border: iced::border::rounded(TAG_ICON / 2.0),
                    ..container::Style::default()
                })
                .into(),
            None => container(
                text(crate::screens::main::acronym(&option.name))
                    .size(10.0)
                    .style(crate::theme::palette::text::default),
            )
            .center(TAG_ICON)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_modifier_accent.into()),
                border: iced::border::rounded(TAG_ICON / 2.0),
                ..container::Style::default()
            })
            .into(),
        };
        let art = tag_chip::art(&option.chip, ChipSize::Cozy, images.as_ref());
        let content = iced::widget::row![
            icon,
            text(option.name.clone())
                .size(form::BODY_SIZE)
                .line_height(iced::Pixels(form::BODY_LINE_HEIGHT))
                .wrapping(iced::widget::text::Wrapping::None),
            tag_chip::view(
                &art,
                ChipSize::Cozy,
                |theme: &Theme| theme.colors().background_secondary_lighter,
                None::<fn(fluxer_proto::Snowflake, iced::Rectangle) -> Message>,
            ),
        ]
        .spacing(DARK.spacing.s3)
        .align_y(iced::Center);
        rows = rows.push(row_of(Some(option.guild_id), content.into()));
    }
    let mut content = iced::widget::Column::new()
        .spacing(DARK.spacing.s2)
        .push(rows);
    if model.options.is_empty() {
        content = content.push(form::body_text(NO_TAGGED_COMMUNITIES));
    }
    if !model.live {
        content = content.push(form::body_text(TAG_NOT_LIVE));
    }
    if let Some(error) = model.error {
        content =
            content.push(
                text(error)
                    .size(form::BODY_SIZE)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().status_danger),
                    }),
            );
    }
    Some(form::section(
        COMMUNITY_TAG,
        Some(COMMUNITY_TAG_DESCRIPTION),
        Some(content.into()),
    ))
}

/// `.card`: the settings' bordered card.
const CARD_PADDING: f32 = 16.0;
const CARD_RADIUS: f32 = 8.0;

/// The "Name style" card: the picker for every community, and "Use in all my communities".
/// `None` without member cosmetics.
pub fn name_style<'a>(
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    fonts: Option<&'a LoadedFonts>,
) -> Option<Element<'a, Message>> {
    if !cosmetics_picker::available(app) {
        return None;
    }
    let cx = cosmetics_picker::Context {
        app,
        guild: None,
        state: &state.name_style,
        media,
        fonts,
    };
    let your_banner = personal_card(app, None).map(|card| {
        personal_banner::view(
            app,
            &card,
            &state.your_banner,
            &state.name_style,
            media,
            None,
            !covered(app, state),
        )
        .map(Message::YourBanner)
    });
    let body = cosmetics_picker::body_with_card(cx, your_banner, Message::NameStyle);
    // The last result beside the button (UI review finding 10).
    let footer: Element<'a, cosmetics_picker::Message> = iced::widget::row![
        container(cosmetics_picker::status_line(app, &state.name_style)).width(Fill),
        cosmetics_picker::action(
            app,
            USE_IN_ALL_MY_COMMUNITIES,
            true,
            cosmetics_picker::can_use_everywhere(&state.name_style, app, None),
            cosmetics_picker::Message::Everywhere,
        ),
    ]
    .align_y(iced::Center)
    .into();
    let content = column![body, footer.map(Message::NameStyle)].spacing(ROWS_GAP);
    let card = container(content)
        .padding(CARD_PADDING)
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            border: iced::border::rounded(CARD_RADIUS)
                .width(1.0)
                .color(theme.colors().background_header_secondary),
            ..container::Style::default()
        });
    Some(form::section(NAME_STYLE, None, Some(card.into())))
}

/// The page without its preview: what a view that does not hold the store for its whole
/// life can draw (the card renders the bio with the store's emoji and mentions).
pub fn view_form<'a>(page: &ProfilePage) -> Element<'a, Message> {
    layout(page, None, 0.0)
}

/// The preview card: the popout's card for the own user with the draft over it and the
/// pictures of picked files; what it sends does nothing.
fn preview<'a>(app: &'a App, state: &State, media: &media::State) -> Element<'a, Message> {
    let mut model = profile_edit::preview(app);
    // No footer button (`showMessageButton` is off in the preview), and until the own
    // profile arrives the card shows what the user object has.
    model.action = None;
    if model.load == ProfileLoad::Loading {
        model.load = ProfileLoad::Loaded;
    }
    profile_popout::card_with(
        &model,
        app,
        media,
        &pictures(state, app),
        &std::collections::BTreeSet::new(),
    )
    .map(|_| Message::Preview)
}

fn layout<'a>(
    page: &ProfilePage,
    preview: Option<Element<'a, Message>>,
    width: f32,
) -> Element<'a, Message> {
    let fields = rows(page);
    let content: Element<'a, Message> = match preview {
        None => fields,
        Some(card) if width >= WIDE_FROM => {
            // The window is the panel, the navigation and the gutters (below the content's
            // maximum width).
            let window = width + super::nav::WIDTH + 2.0 * super::CONTENT_GUTTER;
            let gap = (window * 0.03).clamp(WIDE_GAP_MIN, WIDE_GAP_MAX);
            row![container(fields).width(Fill), container(card).width(Shrink)]
                .spacing(gap)
                .into()
        }
        Some(card) => column![fields, container(card).center_x(Fill)]
            .spacing(STACKED_GAP)
            .into(),
    };
    // `profileCustomizationDescription`: why the form is disabled, in the description's
    // place; the "Unclaimed account" alert above the form (#1099).
    let section = form::section(
        PROFILE_CUSTOMIZATION,
        Some(page.locked.unwrap_or(DESCRIPTION)),
        Some(content),
    );
    match page.unclaimed {
        Some(message) => column![
            crate::screens::settings::system_shortcuts::warning_alert(
                Some(profile_edit::UNCLAIMED_ACCOUNT),
                message,
                None,
            ),
            section,
        ]
        .spacing(ROWS_GAP)
        .into(),
        None => section,
    }
}

/// The form column, in the original's order; every control disabled while the account may
/// not edit its profile (`isProfileCustomizationLocked`, #1099).
fn rows<'a>(page: &ProfilePage) -> Element<'a, Message> {
    let open = page.locked.is_none();
    column![
        username_row(page),
        field(
            DISPLAY_NAME,
            synced(display_name_placeholder(page), &page.global_name)
                .on_input_maybe(open.then_some(Message::GlobalName)),
            page.errors.global_name.clone(),
        ),
        field(
            PRONOUNS,
            synced("", &page.pronouns).on_input_maybe(open.then_some(Message::Pronouns)),
            page.errors.pronouns.clone(),
        ),
        local_time_row(page),
        avatar_row(page),
        banner_row(page),
        Column::new()
            .push(
                color_field::view(
                    page.accent_color.unwrap_or(DEFAULT_ACCENT_COLOR),
                    Message::AccentColor,
                )
                .label(ACCENT_COLOR)
                .description(ACCENT_COLOR_DESCRIPTION)
                .reset_to(DEFAULT_ACCENT_COLOR, Message::AccentReset)
                .disabled(!open),
            )
            .push(page.errors.accent_color.clone().map(error_text))
            .spacing(LABEL_GAP),
        bio_row(page),
    ]
    .spacing(ROWS_GAP)
    .width(Fill)
    .into()
}

/// `.label` of the uploaders and of the username section.
fn label<'a>(content: &str) -> Element<'a, Message> {
    text(content.to_owned())
        .size(LABEL_SIZE)
        .line_height(Pixels(LABEL_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .into()
}

/// `.description`, `.inputFooter`: a muted line.
fn note<'a>(content: &str) -> Element<'a, Message> {
    text(content.to_owned())
        .size(NOTE_SIZE)
        .line_height(Pixels(NOTE_LINE_HEIGHT))
        .style(palette::text::secondary)
        .into()
}

/// `Button small`, disabled without `on_press`.
fn small<'a>(label: &str, primary: bool, on_press: Option<Message>) -> Element<'a, Message> {
    let button = if primary {
        buttons::primary(label)
    } else {
        buttons::secondary(label)
    };
    button
        .width(Length::Shrink)
        .height(SMALL_BUTTON)
        .padding([0, 12])
        .on_press_maybe(on_press)
        .into()
}

/// A label over a row of small buttons (`.buttonGroup`), then the rest.
fn uploader<'a>(
    title: &str,
    buttons: Vec<Element<'a, Message>>,
    after: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut block = Column::new().push(label(title)).spacing(LABEL_GAP);
    if !buttons.is_empty() {
        // `.buttonGroup { margin-bottom: 0.75rem }`: what follows inside the block is that
        // far below (the column's own gap included).
        let bottom = if after.is_some() {
            BUTTONS_BOTTOM - LABEL_GAP
        } else {
            BUTTONS_BOTTOM
        };
        block = block.push(
            container(iced::widget::Row::with_children(buttons).spacing(BUTTONS_GAP)).padding(
                iced::Padding {
                    bottom,
                    ..iced::Padding::ZERO
                },
            ),
        );
    }
    block.push(after).into()
}

/// `UsernameSection`: the name and, on an instance with unique usernames, "Change username"
/// (spec §6.4; with tags the row shows the tag alone).
fn username_row<'a>(page: &ProfilePage) -> Element<'a, Message> {
    let name = text(page.username.name.clone())
        .size(NOTE_SIZE)
        .line_height(Pixels(NOTE_LINE_HEIGHT));
    let actions = row![name]
        .push(page.username.can_change.then(|| {
            small(
                CHANGE_USERNAME,
                true,
                page.locked.is_none().then_some(Message::ChangeUsername),
            )
        }))
        .spacing(NAME_GAP)
        .align_y(Center);
    // `.actions { margin-bottom: 0.75rem }`.
    column![
        label(USERNAME),
        container(actions).padding(iced::Padding {
            bottom: BUTTONS_BOTTOM,
            ..iced::Padding::ZERO
        })
    ]
    .spacing(LABEL_GAP)
    .into()
}

/// "Profile local time" (`TimezoneProfileSettings`): a section of its own in the form column,
/// its line and "Edit profile local time", which opens [`local_time_modal`].
fn local_time_row<'a>(page: &ProfilePage) -> Element<'a, Message> {
    form::section(
        PROFILE_LOCAL_TIME,
        Some(LOCAL_TIME_SUMMARY),
        Some(
            Column::new()
                .push(
                    container(small(
                        EDIT_LOCAL_TIME,
                        false,
                        page.locked.is_none().then_some(Message::OpenLocalTime),
                    ))
                    .width(Shrink),
                )
                .push(page.errors.timezone.clone().map(error_text))
                .spacing(LABEL_GAP)
                .into(),
        ),
    )
}

/// `TimezoneProfileSettingsModal`: the privacy note, the time zone (a searchable list,
/// "Not set" first) with its help line, then who may see the local time; every change goes
/// into the form, saved with the bar. The switches are off and disabled while no zone is set;
/// "Everyone" on turns the other two on and disables them.
pub fn local_time_modal<'a>(page: &ProfilePage) -> Element<'a, Message> {
    use fluxer_core::profile_edit::time_zones::TIME_ZONES;
    use fluxer_proto::{
        PROFILE_FIELD_EVERYONE, PROFILE_FIELD_FRIENDS, PROFILE_FIELD_MUTUAL_GUILDS,
    };
    let mut choices = vec![form::Choice::new(None, NOT_SET)];
    choices.extend(TIME_ZONES.iter().map(|zone| {
        form::Choice::new(Some(zone.name.to_owned()), zone.label).keywords(zone.search)
    }));
    // A zone saved under another identifier of its group shows as its group's entry.
    let selected = page.timezone.as_deref().map(|saved| {
        fluxer_core::profile_edit::time_zone(saved)
            .map_or_else(|| saved.to_owned(), |zone| zone.name.to_owned())
    });
    let picker = column![
        label(TIME_ZONE),
        form::select(&choices, Some(&selected), Message::TimeZone),
        note(TIME_ZONE_HELP),
    ]
    .spacing(LABEL_GAP);
    let set = page.timezone.is_some();
    let has = |flag: u32| page.timezone_privacy & flag == flag;
    let everyone = has(PROFILE_FIELD_EVERYONE);
    let switch = |title: &str, description: &str, flag: u32, value: bool, enabled: bool| {
        let toggle = iced::widget::toggler(value)
            .size(20)
            .on_toggle_maybe(enabled.then_some(move |on| Message::LocalTimePrivacy(flag, on)));
        column![
            row![label(title), iced::widget::space().width(Fill), toggle].align_y(Center),
            note(description),
        ]
        .spacing(4)
    };
    let switches = column![
        switch(
            EVERYONE,
            EVERYONE_DESCRIPTION,
            PROFILE_FIELD_EVERYONE,
            set && everyone,
            set,
        ),
        switch(
            FRIENDS,
            FRIENDS_DESCRIPTION,
            PROFILE_FIELD_FRIENDS,
            set && (everyone || has(PROFILE_FIELD_FRIENDS)),
            set && !everyone,
        ),
        switch(
            COMMUNITY_MEMBERS,
            COMMUNITY_MEMBERS_DESCRIPTION,
            PROFILE_FIELD_MUTUAL_GUILDS,
            set && (everyone || has(PROFILE_FIELD_MUTUAL_GUILDS)),
            set && !everyone,
        ),
    ]
    .spacing(16);
    let content = column![
        modal::description(TIME_ZONE_PRIVACY_NOTE.to_owned()),
        picker,
        switches,
    ]
    .spacing(16);
    modal::card(
        PROFILE_LOCAL_TIME,
        Some(Message::CloseLocalTime),
        content.into(),
        Vec::new(),
        modal::SMALL,
    )
}

fn avatar_row<'a>(page: &ProfilePage) -> Element<'a, Message> {
    let open = page.locked.is_none();
    let mut buttons = vec![small(
        CHANGE_AVATAR,
        true,
        open.then_some(Message::Change(ImageSlot::Avatar)),
    )];
    if page.has_avatar {
        buttons.push(small(
            REMOVE_AVATAR,
            false,
            open.then_some(Message::Remove(ImageSlot::Avatar)),
        ));
    }
    uploader(AVATAR, buttons, page.errors.avatar.clone().map(error_text))
}

/// `BannerUploader` with `hideUploadWhenMissingEntitlement`: without the grant, no "Change
/// banner" and the instance's sentence.
fn banner_row<'a>(page: &ProfilePage) -> Element<'a, Message> {
    let open = page.locked.is_none();
    let mut buttons = Vec::new();
    if page.limits.banner {
        buttons.push(small(
            CHANGE_BANNER,
            true,
            open.then_some(Message::Change(ImageSlot::Banner)),
        ));
    }
    if page.has_banner {
        buttons.push(small(
            REMOVE_BANNER,
            false,
            open.then_some(Message::Remove(ImageSlot::Banner)),
        ));
    }
    let sentence = (!page.limits.banner).then(|| note(BANNERS_NOT_ENABLED));
    let error = page.errors.banner.clone().map(error_text);
    let after = match (sentence, error) {
        (Some(sentence), Some(error)) => Some(column![sentence, error].spacing(LABEL_GAP).into()),
        (sentence, error) => sentence.or(error),
    };
    uploader(BANNER, buttons, after)
}

/// `BioEditor`: "About me" with the characters left (in UTF-16 units, as the server counts),
/// the plain multi-line field, and the line under it.
fn bio_row<'a>(page: &ProfilePage) -> Element<'a, Message> {
    let max = i64::try_from(page.limits.bio_max).unwrap_or(i64::MAX);
    let used = i64::try_from(page.bio_length).unwrap_or(i64::MAX);
    let left = max.saturating_sub(used);
    let counter = text(left.to_string())
        .font(FONT_MONO)
        .size(COUNTER_SIZE)
        .line_height(Pixels(COUNTER_LINE_HEIGHT))
        .style(move |theme: &Theme| text::Style {
            color: Some(if left < COUNTER_NEAR {
                theme.colors().status_danger
            } else {
                theme.colors().text_tertiary
            }),
        });
    // The store cuts the text at the limit in UTF-16 units; the field's own cut (in
    // characters) only keeps typing from running far past it.
    let editor = multiline(&page.bio, page.limits.bio_max, Message::Bio)
        .without_counter()
        .min_rows(BIO_ROWS)
        .placeholder(BIO_PLACEHOLDER)
        .disabled(page.locked.is_some());
    column![
        row![container(label(ABOUT_ME)).width(Fill), counter].align_y(Center),
        editor,
    ]
    .push(page.errors.bio.clone().map(error_text))
    .push(note(BIO_DESCRIPTION))
    // `.labelContainer` above the field, `.description { margin-top: 0.5rem }` under it.
    .spacing(BIO_DESCRIPTION_GAP)
    .into()
}

/// `.artSlot { width: 2.5rem; height: 1.5rem }`, `.art { 1.5rem }`, `.list { gap: 1rem }`,
/// `.item`, `.row { gap: 0.75rem }`, `.variants { padding-inline-start: 3.25rem }`.
const BADGE_ART_SLOT: f32 = 40.0;
const BADGE_ART: f32 = 24.0;
const BADGE_LIST_GAP: f32 = 16.0;
const BADGE_ITEM_GAP: f32 = 12.0;
const BADGE_INDENT: f32 = 52.0;

/// The "Badges" section (`ProfileBadgeSettings.tsx`, #1095): its title and line, then the
/// spinner, the failure with "Try again", "You don't have any badges yet.", or a row per
/// badge (its art, its label, its switch) with its variants under it while it is shown.
/// The art comes from `media` once loaded; without it, the caption.
pub fn badges_view<'a>(
    section: &fluxer_core::selectors::profile_edit::BadgesSection,
    media: Option<&media::State>,
) -> Element<'a, Message> {
    use fluxer_core::selectors::profile_edit::{
        BADGES, BADGES_DESCRIPTION, BADGES_LOAD_FAILED, BadgesSection, NO_BADGES, TRY_AGAIN,
        VISIONARY_NUMBER_NEEDS_VISIONARY,
    };
    let body: Element<'a, Message> = match section {
        BadgesSection::Loading => note(crate::screens::main::personal_banner::LOADING),
        BadgesSection::Failed => row![
            note(BADGES_LOAD_FAILED),
            small(TRY_AGAIN, false, Some(Message::RetryBadges)),
        ]
        .spacing(BADGE_ITEM_GAP)
        .align_y(Center)
        .into(),
        BadgesSection::Empty => note(NO_BADGES),
        BadgesSection::Loaded(rows) => Column::with_children(rows.iter().map(|badge| {
            let key = badge.key.clone();
            let switch = iced::widget::toggler(badge.shown).size(20).on_toggle_maybe(
                badge
                    .enabled
                    .then_some(move |on| Message::BadgeShown(key.clone(), on)),
            );
            let line = row![
                container(badge_art(&badge.badge, media))
                    .center(Length::Fixed(BADGE_ART_SLOT))
                    .height(BADGE_ART),
                text(badge.badge.label.clone())
                    .size(LABEL_SIZE)
                    .line_height(Pixels(LABEL_LINE_HEIGHT))
                    .font(FONT_SANS_MEDIUM)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .width(Fill),
                switch,
            ]
            .spacing(BADGE_ITEM_GAP)
            .align_y(Center);
            let mut item = Column::new().spacing(BADGE_ITEM_GAP).push(line);
            if badge.needs_visionary {
                item = item.push(indented(note(VISIONARY_NUMBER_NEEDS_VISIONARY)));
            }
            for variant in &badge.variants {
                let which = variant.variant;
                let toggle = iced::widget::toggler(variant.on).size(20).on_toggle_maybe(
                    variant
                        .enabled
                        .then_some(move |on| Message::BadgeVariant(which, on)),
                );
                let mut texts = Column::new().push(
                    text(variant.label.clone())
                        .size(LABEL_SIZE)
                        .line_height(Pixels(LABEL_LINE_HEIGHT))
                        .font(FONT_SANS_MEDIUM),
                );
                if let Some(description) = &variant.description {
                    texts = texts.push(note(description));
                }
                item = item.push(indented(
                    row![texts.width(Fill), toggle]
                        .spacing(BADGE_ITEM_GAP)
                        .align_y(Center)
                        .into(),
                ));
            }
            item.into()
        }))
        .spacing(BADGE_LIST_GAP)
        .into(),
    };
    form::section(BADGES, Some(BADGES_DESCRIPTION), Some(body))
}

/// `content` under the badge's art (`padding-inline-start: 3.25rem`).
fn indented<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    container(content)
        .padding(iced::Padding {
            left: BADGE_INDENT,
            ..iced::Padding::ZERO
        })
        .width(Fill)
        .into()
}

/// `BadgeArt`: the image, 1.5 rem high and as wide as its ratio, or the caption
/// (`--brand-primary-light`, bold, 1 rem).
fn badge_art<'a>(
    badge: &fluxer_core::selectors::profile::ProfileBadgeView,
    media: Option<&media::State>,
) -> Element<'a, Message> {
    #[expect(clippy::cast_possible_truncation, reason = "a clamped ratio")]
    let width = BADGE_ART
        * badge
            .aspect_ratio
            .map_or(1.0, |ratio| ratio.clamp(0.25, 8.0) as f32);
    let picture = badge
        .image
        .as_deref()
        .and_then(|url| url::Url::parse(url).ok())
        .zip(media)
        .and_then(|(still, media)| {
            media.image(
                &fluxer_core::media_urls::MediaImage {
                    still,
                    animated: None,
                },
                media::Animate::No,
            )
        });
    match (picture, &badge.caption) {
        (Some(handle), _) => iced::widget::image(handle)
            .width(width.min(BADGE_ART_SLOT))
            .height(BADGE_ART)
            .content_fit(iced::ContentFit::Contain)
            .into(),
        (None, Some(caption)) => text(caption.clone())
            .size(16.0)
            .font(iced::Font {
                weight: iced::font::Weight::Bold,
                ..crate::theme::fonts::FONT_SANS
            })
            .wrapping(text::Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(palette::brand_accent(theme)),
            })
            .into(),
        (None, None) => iced::widget::space()
            .width(BADGE_ART)
            .height(BADGE_ART)
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::keeps_its_bytes;

    #[test]
    fn animated_pictures_are_told_by_their_bytes() {
        assert!(keeps_its_bytes(b"GIF89a\x01\x00\x01\x00"));
        assert!(keeps_its_bytes(b"GIF87a\x01\x00\x01\x00"));
        // A PNG with `acTL` before `IDAT` is animated; without it, still.
        let chunk = |kind: &[u8], data: &[u8]| {
            let mut out = u32::try_from(data.len())
                .expect("small")
                .to_be_bytes()
                .to_vec();
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            out.extend_from_slice(&[0, 0, 0, 0]);
            out
        };
        let png = |chunks: &[Vec<u8>]| {
            let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
            for chunk in chunks {
                out.extend_from_slice(chunk);
            }
            out
        };
        let header = chunk(b"IHDR", &[0; 13]);
        let actl = chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]);
        let idat = chunk(b"IDAT", &[1, 2, 3]);
        assert!(keeps_its_bytes(&png(&[
            header.clone(),
            actl.clone(),
            idat.clone()
        ])));
        assert!(!keeps_its_bytes(&png(&[header.clone(), idat.clone()])));
        assert!(!keeps_its_bytes(&png(&[header, idat, actl])));
        // A truncated or lying length does not panic.
        assert!(!keeps_its_bytes(b"\x89PNG\r\n\x1a\n\xff\xff\xff\xffIHDR"));
        // WebP: `VP8X` with the animation flag.
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0".to_vec();
        webp.extend_from_slice(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(keeps_its_bytes(&webp));
        webp[20] = 0;
        assert!(!keeps_its_bytes(&webp));
        assert!(!keeps_its_bytes(b""));
    }
}

//! The checks of a picked avatar or banner (Profile spec §6.2 "Images", §9), in the
//! original's order (`AvatarUploader.tsx:135-223`, `BannerUploader.tsx:181-193`), with what
//! the store knows of a file: its size and media type. The store holds no file content, so
//! an animated WebP or AVIF is the server's to refuse; a GIF or APNG is taken as animated.
//!
//! A refusal is an [`ImageNotice`]: the page shows the original's alert with
//! [`ImageNotice::title`] and [`ImageNotice::message`], and the draft is left alone.

use flaxative_i18n::{msg, t, tf};

use crate::chat::dms::file_size;
use crate::chat::port::FileRef;

use super::{ImageNotice, ImageSlot, ProfileLimits};

/// `COULDN_T_UPLOAD_AVATAR_DESCRIPTOR` (`AvatarUploader.tsx:90`): the alert's title.
pub const COULDNT_UPLOAD_AVATAR: &str = msg!("Couldn't upload avatar");
/// `COULDN_T_UPLOAD_BANNER_DESCRIPTOR` (`BannerUploader.tsx:87`): the alert's title.
pub const COULDNT_UPLOAD_BANNER: &str = msg!("Couldn't upload banner");
/// `ANIMATED_AVATARS_NOT_AVAILABLE_DESCRIPTOR` (`AvatarUploader.tsx:82`): the title of the
/// alert for an animated avatar on an instance without premium features.
pub const ANIMATED_AVATARS_NOT_AVAILABLE: &str = msg!("Animated avatars not available");
/// The message of that alert (`AvatarUploader.tsx:208`, the branch without premium
/// features), with `ANIMATED_AVATAR_FORMATS` (`formatKnownAnimatedAssetExtensions('avatar')`:
/// GIF, APNG, WebP) in place.
pub const ANIMATED_AVATARS_NOT_AVAILABLE_MESSAGE: &str = msg!(
    "Animated avatars (GIF, APNG, WebP) are not available on this instance. Upload a static image instead."
);
/// `PROFILE_BANNERS_NOT_ENABLED_DESCRIPTOR` (`BannerUploader.tsx:65`): the banner row's
/// sentence on an instance that does not grant banners, and the alert's message for a
/// banner picked there.
pub const BANNERS_NOT_ENABLED: &str = msg!("Profile banners are not enabled on this instance.");
/// `INVALID_IMAGE_TRY_ANOTHER_DESCRIPTOR` (`CommonMessageDescriptors.ts:299`): a file that
/// is not an image the client knows.
pub const INVALID_IMAGE_TRY_ANOTHER: &str = crate::chat::dms::INVALID_IMAGE_MESSAGE;

/// The media types the original's file dialog offers for an avatar or a banner
/// (`RASTER_FULL`, `AssetFormatPolicy.ts`).
pub const IMAGE_TYPES: [&str; 10] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/avif",
    "image/heic",
    "image/heif",
    "image/jxl",
    "image/svg+xml",
    "image/gif",
    "image/apng",
];

/// The media types the store takes as animated.
const ANIMATED_TYPES: [&str; 2] = ["image/gif", "image/apng"];

/// Whether `file` may go into the draft as the profile's `slot`.
///
/// # Errors
///
/// The [`ImageNotice`] the page shows: a banner without `feature_animated_banner`; then, in
/// the original's order, over `avatar_max_size`, a type outside [`IMAGE_TYPES`], a GIF or
/// APNG avatar without `feature_animated_avatar`.
pub fn check(file: &FileRef, slot: ImageSlot, limits: &ProfileLimits) -> Result<(), ImageNotice> {
    // The page offers no "Change banner" without the grant; a pick that gets here anyway
    // is refused before anything else.
    if slot == ImageSlot::Banner && !limits.banner {
        return Err(ImageNotice::BannerNotAllowed);
    }
    if file.size > limits.avatar_max {
        return Err(ImageNotice::TooLarge {
            slot,
            max: limits.avatar_max,
        });
    }
    let content_type = media_type(file);
    if !IMAGE_TYPES.contains(&content_type.as_str()) {
        return Err(ImageNotice::InvalidImage { slot });
    }
    if slot == ImageSlot::Avatar
        && !limits.animated_avatar
        && ANIMATED_TYPES.contains(&content_type.as_str())
    {
        return Err(ImageNotice::AnimatedAvatarNotAllowed);
    }
    Ok(())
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

impl ImageNotice {
    /// The alert's title.
    #[must_use]
    pub fn title(&self) -> &'static str {
        match self {
            Self::AnimatedAvatarNotAllowed => t(ANIMATED_AVATARS_NOT_AVAILABLE),
            Self::TooLarge {
                slot: ImageSlot::Avatar,
                ..
            }
            | Self::InvalidImage {
                slot: ImageSlot::Avatar,
            } => t(COULDNT_UPLOAD_AVATAR),
            Self::TooLarge {
                slot: ImageSlot::Banner,
                ..
            }
            | Self::InvalidImage {
                slot: ImageSlot::Banner,
            }
            | Self::BannerNotAllowed => t(COULDNT_UPLOAD_BANNER),
        }
    }

    /// The alert's message: `AVATAR_FILE_IS_TOO_LARGE_PLEASE_CHOOSE_A_DESCRIPTOR`
    /// (`AvatarUploader.tsx:73`) or `BANNER_FILE_IS_TOO_LARGE_PLEASE_CHOOSE_A_DESCRIPTOR`
    /// (`BannerUploader.tsx:78`) with the limit as `formatFileSize` writes it, or the
    /// sentence of the refusal.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::TooLarge { slot, max } => {
                let size = file_size(*max);
                match slot {
                    ImageSlot::Avatar => tf!(
                        "Avatar file is too large. Choose a file smaller than {imageMaxSizeLabel}.",
                        imageMaxSizeLabel = size
                    ),
                    ImageSlot::Banner => tf!(
                        "Banner file is too large. Choose a file smaller than {imageMaxSizeLabel}.",
                        imageMaxSizeLabel = size
                    ),
                }
            }
            Self::AnimatedAvatarNotAllowed => t(ANIMATED_AVATARS_NOT_AVAILABLE_MESSAGE).to_owned(),
            Self::InvalidImage { .. } => t(INVALID_IMAGE_TRY_ANOTHER).to_owned(),
            Self::BannerNotAllowed => t(BANNERS_NOT_ENABLED).to_owned(),
        }
    }
}

//! The client's fonts, embedded in the binary.
//!
//! "Fluxer Sans" and "Fluxer Mono" are the fork's renamed builds of IBM Plex
//! (`fork:packages/fonts/files/FluxerSans`, `FluxerMono`), converted from WOFF2 to TrueType
//! because iced's text stack (cosmic-text / fontdb) does not read WOFF2. Only the weights the
//! web app's CSS uses are bundled: 400, 500, 600 and 700 for Sans, 400 and 700 for Mono, each
//! with its italic. Licence: `assets/fonts/LICENSE-IBM-PLEX.txt` and `NOTICE.md`.

use std::borrow::Cow;

use iced::Font;
use iced::font::{Style, Weight};

/// The UI font, regular weight.
pub const FONT_SANS: Font = Font::with_name("Fluxer Sans");
/// The code font, regular weight.
pub const FONT_MONO: Font = Font::with_name("Fluxer Mono");

/// [`FONT_SANS`] at weight 500.
pub const FONT_SANS_MEDIUM: Font = Font {
    weight: Weight::Medium,
    ..FONT_SANS
};
/// [`FONT_SANS`] at weight 600.
pub const FONT_SANS_SEMIBOLD: Font = Font {
    weight: Weight::Semibold,
    ..FONT_SANS
};
/// [`FONT_SANS`] at weight 700.
pub const FONT_SANS_BOLD: Font = Font {
    weight: Weight::Bold,
    ..FONT_SANS
};
/// [`FONT_SANS`] in italic.
pub const FONT_SANS_ITALIC: Font = Font {
    style: Style::Italic,
    ..FONT_SANS
};
/// [`FONT_MONO`] at weight 700.
pub const FONT_MONO_BOLD: Font = Font {
    weight: Weight::Bold,
    ..FONT_MONO
};

macro_rules! font_files {
    ($($file:literal),+ $(,)?) => {
        [$(include_bytes!(concat!("../../assets/fonts/", $file, ".ttf")).as_slice()),+]
    };
}

/// Every bundled font file.
static FONT_FILES: [&[u8]; 12] = font_files![
    "FluxerSans-Regular",
    "FluxerSans-Italic",
    "FluxerSans-Medium",
    "FluxerSans-MediumItalic",
    "FluxerSans-SemiBold",
    "FluxerSans-SemiBoldItalic",
    "FluxerSans-Bold",
    "FluxerSans-BoldItalic",
    "FluxerMono-Regular",
    "FluxerMono-Italic",
    "FluxerMono-Bold",
    "FluxerMono-BoldItalic",
];

/// The bundled font files, to register with iced before the first frame: pass each one to
/// `iced::Application::font`. The data is borrowed from the binary, so this does not copy it.
pub fn load() -> Vec<Cow<'static, [u8]>> {
    FONT_FILES.iter().copied().map(Cow::Borrowed).collect()
}

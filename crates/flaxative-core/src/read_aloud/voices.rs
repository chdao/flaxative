//! The natural voice's 12 narrators (read aloud spec §6.1, `KC:42`, best first within each
//! accent): ids, names and accents. The assets (URLs, sizes, SHA-256s) are
//! `flaxative-speech::assets`, keyed by the same ids (read aloud Decision 3).

use flaxative_i18n::{msg, t};

/// The English accent of a narrator voice, and of an English speech locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Accent {
    /// English (United States): eSpeak NG's `en-us`.
    Us,
    /// English (United Kingdom): eSpeak NG's `en`.
    Uk,
}

/// A narrator voice of the natural voice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NarratorVoice {
    AfHeart,
    AfBella,
    AfNicole,
    AfSarah,
    AfKore,
    AmMichael,
    AmFenrir,
    AmPuck,
    BfEmma,
    BfIsabella,
    BmGeorge,
    BmFable,
}

impl NarratorVoice {
    /// Every voice, in the fork's order (`KC:42`).
    pub const ALL: [Self; 12] = [
        Self::AfHeart,
        Self::AfBella,
        Self::AfNicole,
        Self::AfSarah,
        Self::AfKore,
        Self::AmMichael,
        Self::AmFenrir,
        Self::AmPuck,
        Self::BfEmma,
        Self::BfIsabella,
        Self::BmGeorge,
        Self::BmFable,
    ];

    /// The voice's id (its asset's file name and the stored value).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::AfHeart => "af_heart",
            Self::AfBella => "af_bella",
            Self::AfNicole => "af_nicole",
            Self::AfSarah => "af_sarah",
            Self::AfKore => "af_kore",
            Self::AmMichael => "am_michael",
            Self::AmFenrir => "am_fenrir",
            Self::AmPuck => "am_puck",
            Self::BfEmma => "bf_emma",
            Self::BfIsabella => "bf_isabella",
            Self::BmGeorge => "bm_george",
            Self::BmFable => "bm_fable",
        }
    }

    /// The voice's name as the settings show it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::AfHeart => "Heart",
            Self::AfBella => "Bella",
            Self::AfNicole => "Nicole",
            Self::AfSarah => "Sarah",
            Self::AfKore => "Kore",
            Self::AmMichael => "Michael",
            Self::AmFenrir => "Fenrir",
            Self::AmPuck => "Puck",
            Self::BfEmma => "Emma",
            Self::BfIsabella => "Isabella",
            Self::BmGeorge => "George",
            Self::BmFable => "Fable",
        }
    }

    /// The voice's accent: it decides the eSpeak NG voice of its phonemes.
    #[must_use]
    pub const fn accent(self) -> Accent {
        match self {
            Self::BfEmma | Self::BfIsabella | Self::BmGeorge | Self::BmFable => Accent::Uk,
            _ => Accent::Us,
        }
    }

    /// The voice of a stored id; an unknown id is `None`.
    #[must_use]
    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|voice| voice.id() == id)
    }

    /// "{name} · English (United States)" / "… (United Kingdom)", the combobox's option.
    #[must_use]
    pub fn label(self) -> String {
        let accent = match self.accent() {
            Accent::Us => t(msg!("English (United States)")),
            Accent::Uk => t(msg!("English (United Kingdom)")),
        };
        format!("{} · {accent}", self.name())
    }
}

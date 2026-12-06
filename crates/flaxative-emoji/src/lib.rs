//! Unicode emoji dataset, search, Twemoji codepoints and frecency; pure data, no I/O
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.

mod data;
mod emoticons;
pub mod frecency;
mod jumbo;
mod search;
mod twemoji;

pub use data::{Category, Dataset, Emoji, SkinTone, SkinVariant, dataset};
pub use emoticons::emoticon_at;
pub use frecency::Frecency;
pub use jumbo::{JumboToken, MAX_JUMBO_EMOJI, is_jumbo};
pub use search::{MatchTier, compare_names, match_tier, normalize_query, search, search_with};
pub use twemoji::{twemoji_codepoints, twemoji_url};

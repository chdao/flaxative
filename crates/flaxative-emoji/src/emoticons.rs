//! Text emoticons (`:)`, `<3`, …) of the dataset's `shortcuts`, matched as the original's
//! `EMOTICON_PREFIX_RE` (`feat/expressions/utils/UnicodeEmojis.ts`): anchored at the start of
//! the text, the first shortcut in dataset order that matches wins.

use crate::data::dataset;

/// The emoticon at the start of `text`: the emoji name it stands for and its length in
/// bytes. Whether the emoticon stands alone is the caller's rule.
pub fn emoticon_at(text: &str) -> Option<(&'static str, usize)> {
    dataset()
        .shortcuts()
        .iter()
        .find(|(shortcut, _)| text.starts_with(shortcut.as_str()))
        .map(|(shortcut, name)| (name.as_str(), shortcut.len()))
}

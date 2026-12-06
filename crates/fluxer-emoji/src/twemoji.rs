//! Twemoji file names and URLs, as the original's `feat/expressions/utils/EmojiCodepointUtils.ts`
//! and `EmojiUtils.ts`.

const ZWJ: char = '\u{200D}';
const VS16: char = '\u{FE0F}';
const EYE_IN_SPEECH_BUBBLE: &str = "\u{1F441}\u{200D}\u{1F5E8}";

/// The Twemoji file name of an emoji: lowercase hex code points joined by `-`. FE0F is
/// dropped unless the sequence has a ZWJ (and is not the eye in speech bubble).
pub fn twemoji_codepoints(surrogates: &str) -> String {
    let stripped: String = surrogates.chars().filter(|&c| c != VS16).collect();
    let keep_vs16 = surrogates.contains(ZWJ) && stripped != EYE_IN_SPEECH_BUBBLE;
    let source = if keep_vs16 {
        surrogates
    } else {
        stripped.as_str()
    };
    source
        .chars()
        .map(|c| format!("{:x}", c as u32))
        .collect::<Vec<_>>()
        .join("-")
}

/// `{static_cdn}/emoji/{codepoints}.svg?v=2`, with trailing slashes of the endpoint dropped.
pub fn twemoji_url(static_cdn: &str, surrogates: &str) -> String {
    format!(
        "{}/emoji/{}.svg?v=2",
        static_cdn.trim_end_matches('/'),
        twemoji_codepoints(surrogates)
    )
}

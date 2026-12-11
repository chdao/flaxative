//! The system's locale (i18n spec §5.5; plan Task 8).
//!
//! [`system_locale`] is what the interface starts in while the machine never chose a language
//! (`flaxative_core::language::startup_language`), what the "System format" regional format
//! follows, and what `IDENTIFY` sends as `system_locale`. It asks the operating system through
//! `sys-locale` (the environment's `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` and `LANG` on Linux, the
//! user's preferred languages on Windows and macOS) and reads nothing else.

/// What is written when the system names no locale, or one that is not a language tag (the
/// POSIX `C` locale): the source language.
pub const UNKNOWN: &str = "en-US";

/// The system's locale as a BCP 47 tag (`fr-CA`, `de`), or `en-US` when it names none or one
/// that is not a language ([`from_system`]).
#[must_use]
pub fn system_locale() -> String {
    from_system(sys_locale::get_locale().as_deref())
}

/// [`system_locale`] over what the system said: a POSIX name's `_`, encoding and modifier
/// mended (`fr_CA.UTF-8` is `fr-CA`); `en-US` for nothing, the `C` and `POSIX` locales and
/// anything that is not shaped as a language tag.
#[must_use]
pub fn from_system(tag: Option<&str>) -> String {
    tag.filter(|tag| {
        let name = tag.trim().split(['.', '@']).next().unwrap_or("");
        !name.eq_ignore_ascii_case("c") && !name.eq_ignore_ascii_case("posix")
    })
    .and_then(flaxative_core::language::formatting_tag)
    .unwrap_or_else(|| UNKNOWN.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_kept() {
        assert_eq!(from_system(Some("fr-CA")), "fr-CA");
        assert_eq!(from_system(Some("de")), "de");
        assert_eq!(from_system(Some("zh-Hant-TW")), "zh-Hant-TW");
    }

    #[test]
    fn a_posix_name_is_mended() {
        assert_eq!(from_system(Some("fr_CA.UTF-8")), "fr-CA");
        assert_eq!(from_system(Some("de_DE@euro")), "de-DE");
        assert_eq!(from_system(Some("pt_BR")), "pt-BR");
    }

    #[test]
    fn nothing_and_the_c_locale_are_en_us() {
        for tag in [
            None,
            Some(""),
            Some("  "),
            Some("C"),
            Some("C.UTF-8"),
            Some("POSIX"),
        ] {
            assert_eq!(from_system(tag), "en-US", "{tag:?}");
        }
    }

    #[test]
    fn what_is_not_a_tag_is_en_us() {
        for tag in ["x", "1234", "en-??", "-US", "english language"] {
            assert_eq!(from_system(Some(tag)), "en-US", "{tag}");
        }
    }

    /// Whatever this test's environment says, the answer is a tag the formatter takes.
    #[test]
    fn the_system_answer_is_a_tag() {
        let locale = system_locale();
        assert_eq!(
            flaxative_core::language::formatting_tag(&locale).as_deref(),
            Some(locale.as_str())
        );
    }
}

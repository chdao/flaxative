//! Interface language: marked messages, the original's locales, embedded catalogues and the
//! active language; no I/O
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.

mod catalogue;
mod format;
mod language;
mod locale;
mod message;
pub mod po;
#[cfg(feature = "pseudo")]
mod pseudo;

pub use catalogue::Catalogue;
pub use format::{format, format_ctx, set_number_formatter, t_rich, validate};
pub use language::{direction, language, set_language, with_catalogue, with_language};
pub use locale::{
    Direction, LOCALES, Locale, SOURCE, direction_of, find_locale, normalize_locale, resolve_locale,
};
pub use message::{Arg, Args, Category, MessageError, Part};
#[cfg(feature = "pseudo")]
pub use pseudo::PSEUDO;

/// Marks a literal as a message, for `cargo xtask i18n extract` to find. Expands to the literal
/// itself, so it works in a `const`, a `static`, an array and a `match` arm:
///
/// ```
/// use flaxative_i18n::msg;
/// const TIME_FORMAT: &str = msg!("Time format");
/// const KEY: &str = msg!(ctx: "keyboard-key-name", "Delete");
/// assert_eq!(TIME_FORMAT, "Time format");
/// assert_eq!(KEY, "Delete");
/// ```
///
/// The context (`ctx:`) tells apart messages that read the same in English; whoever displays
/// the message passes it to [`tc`].
#[macro_export]
macro_rules! msg {
    ($s:literal) => {
        $s
    };
    (ctx: $c:literal, $s:literal) => {
        $s
    };
}

/// The message in the current language ([`language`]). In English it is `source` itself, the
/// same pointer; a message the catalogue lacks is `source` too.
pub fn t(source: &'static str) -> &'static str {
    language::translate(None, source).unwrap_or(source)
}

/// [`t`] for a message marked with a context (`msg!(ctx: "…", "…")`).
pub fn tc(context: &'static str, source: &'static str) -> &'static str {
    language::translate(Some(context), source).unwrap_or(source)
}

/// The translation of a source that is not `'static` (one built at run time and compared with
/// a message), or `None` in English and when the catalogue lacks it.
pub fn lookup(context: Option<&str>, source: &str) -> Option<&'static str> {
    language::translate(context, source)
}

/// A message with arguments in the current language (ICU MessageFormat, spec §5.3), as a
/// `String`: `tf!(MESSAGE, name = value, …)`, or `tf!(ctx: "context", MESSAGE, …)` for a
/// message marked with a context. A positional argument is named by its number (`0 = value`).
/// A value is anything [`ToArg`]: text, an integer or a float.
///
/// ```
/// use flaxative_i18n::{msg, tf};
/// const FOUND: &str = msg!(
///     "Found {resultCount, plural, one {# result} other {# results}} in {categoryCount, plural, one {# category} other {# categories}}"
/// );
/// assert_eq!(tf!(FOUND, resultCount = 3, categoryCount = 1), "Found 3 results in 1 category");
/// let name = String::from("Ada");
/// assert_eq!(tf!("Welcome back, {name}!", name = name), "Welcome back, Ada!");
/// assert_eq!(tf!(ctx: "greeting", "Hi {0}", 0 = "you"), "Hi you");
/// ```
#[macro_export]
macro_rules! tf {
    (ctx: $context:expr, $message:expr $(, $name:tt = $value:expr)* $(,)?) => {
        $crate::format_ctx(
            $context,
            $message,
            &[$(($crate::__tf_name!($name), $crate::ToArg::to_arg(&$value))),*],
        )
    };
    ($message:expr $(, $name:tt = $value:expr)* $(,)?) => {
        $crate::format(
            $message,
            &[$(($crate::__tf_name!($name), $crate::ToArg::to_arg(&$value))),*],
        )
    };
}

/// The name of a `tf!` argument: an identifier, or a number for a positional argument.
#[doc(hidden)]
#[macro_export]
macro_rules! __tf_name {
    ($name:ident) => {
        stringify!($name)
    };
    ($position:literal) => {
        stringify!($position)
    };
}

/// A value a message's argument can take ([`tf!`], [`Arg`]).
pub trait ToArg {
    fn to_arg(&self) -> Arg<'_>;
}

impl ToArg for str {
    fn to_arg(&self) -> Arg<'_> {
        Arg::Text(self)
    }
}

impl ToArg for String {
    fn to_arg(&self) -> Arg<'_> {
        Arg::Text(self)
    }
}

impl ToArg for std::borrow::Cow<'_, str> {
    fn to_arg(&self) -> Arg<'_> {
        Arg::Text(self)
    }
}

impl ToArg for Arg<'_> {
    fn to_arg(&self) -> Arg<'_> {
        *self
    }
}

impl<T: ToArg + ?Sized> ToArg for &T {
    fn to_arg(&self) -> Arg<'_> {
        (**self).to_arg()
    }
}

macro_rules! int_arg {
    ($($ty:ty),*) => {$(
        impl ToArg for $ty {
            fn to_arg(&self) -> Arg<'_> {
                Arg::Int(i64::from(*self))
            }
        }
    )*};
}
int_arg!(i8, i16, i32, i64, u8, u16, u32);

macro_rules! wide_int_arg {
    ($($ty:ty),*) => {$(
        impl ToArg for $ty {
            fn to_arg(&self) -> Arg<'_> {
                match i64::try_from(*self) {
                    Ok(n) => Arg::Int(n),
                    #[allow(clippy::cast_precision_loss)]
                    Err(_) => Arg::Float(*self as f64),
                }
            }
        }
    )*};
}
wide_int_arg!(isize, u64, usize, u128, i128);

impl ToArg for f64 {
    fn to_arg(&self) -> Arg<'_> {
        Arg::Float(*self)
    }
}

impl ToArg for f32 {
    fn to_arg(&self) -> Arg<'_> {
        Arg::Float(f64::from(*self))
    }
}

//! Messages with arguments in the current language (spec §5.3): the translation is looked up,
//! parsed once, checked against its source and rendered with the language's plural rules
//! (ICU4X) and number formatter. A translation that does not parse or does not match its
//! source is not used: the English source is shown.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use fixed_decimal::Decimal;
use icu_locale_core::Locale as IcuLocale;
use icu_plurals::{PluralCategory, PluralOperands, PluralRules};

use crate::language;
use crate::locale::{Direction, LOCALES, SOURCE, direction_of, index_of};
use crate::message::{self, Arg, Args, Category, Env, Message, MessageError, Part};

/// The formatter of `#` and `{n, number}`: the locale's code and the number.
type NumberFormatter = fn(locale: &str, n: f64) -> String;

static NUMBER_FORMATTER: RwLock<NumberFormatter> = RwLock::new(plain_digits);

fn plain_digits(_locale: &str, n: f64) -> String {
    message::plain_number(n)
}

/// Sets how `#` and `{n, number}` write a number, for every thread: `flaxative-core` installs
/// ICU's, by the regional format (i18n Task 7). The default writes plain digits (`1000`,
/// `2.5`), as the client did before. `locale` is the interface language's code.
pub fn set_number_formatter(f: fn(locale: &str, n: f64) -> String) {
    *NUMBER_FORMATTER
        .write()
        .unwrap_or_else(PoisonError::into_inner) = f;
}

fn number_formatter() -> NumberFormatter {
    *NUMBER_FORMATTER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The message with `args`, in the current language. Tags (`<0>…</0>`) are left out and their
/// content kept; [`t_rich`] keeps them.
pub fn format(source: &'static str, args: &Args<'_>) -> String {
    message::flatten(&render(None, source, args))
}

/// [`format`] for a message marked with a context (`msg!(ctx: "…", "…")`).
pub fn format_ctx(context: &'static str, source: &'static str, args: &Args<'_>) -> String {
    message::flatten(&render(Some(context), source, args))
}

/// The message with `args`, in the current language, its numbered tags kept: a sentence with
/// a link or an emphasis inside, which the caller draws piece by piece. Adjacent text is one
/// [`Part::Text`].
pub fn t_rich(source: &'static str, args: &Args<'_>) -> Vec<Part> {
    render(None, source, args)
}

/// Whether `translation` may stand for `source`: both parse, and the translation has the
/// source's arguments and tags. `build.rs` drops a translation that fails, `cargo xtask i18n
/// check` reports it, and at run time one that fails is not shown (the English source is).
///
/// `locale` is the translation's language. No check depends on it yet: a plural that lacks a
/// category of the language is accepted and takes `other` for it, as in the original.
pub fn validate(source: &str, translation: &str, locale: &str) -> Result<(), MessageError> {
    let _ = locale;
    let source = message::parse(source)?;
    let translation = message::parse(translation)?;
    message::check(&source, &translation)
}

fn render(context: Option<&'static str>, source: &'static str, args: &Args<'_>) -> Vec<Part> {
    let translation = language::translate(context, source);
    let code = language::language();
    let message = effective(source, translation);
    message.render(args, &Live::new(code))
}

/// The parsed message to render, by (source, translation): the translation when it is
/// accepted, else the source; a source that does not parse is shown as it is written.
type Key = (&'static str, Option<&'static str>);

static CACHE: LazyLock<RwLock<HashMap<Key, Arc<Message>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

fn effective(source: &'static str, translation: Option<&'static str>) -> Arc<Message> {
    let key = (source, translation);
    if let Some(message) = CACHE
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return Arc::clone(message);
    }
    let message = Arc::new(build(source, translation));
    CACHE
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(key)
        .or_insert(message)
        .clone()
}

fn build(source: &str, translation: Option<&str>) -> Message {
    let Ok(parsed_source) = message::parse(source) else {
        return Message::literal(source);
    };
    if let Some(translation) = translation
        && let Ok(parsed) = message::parse(translation)
        && message::check(&parsed_source, &parsed).is_ok()
    {
        return parsed;
    }
    parsed_source
}

/// The current language, as rendering needs it.
struct Live {
    code: &'static str,
    rules: Option<Rc<PluralRules>>,
    right_to_left: bool,
    number: NumberFormatter,
}

impl Live {
    fn new(code: &'static str) -> Self {
        Live {
            code,
            rules: rules_at(index_of(code).unwrap_or_else(source_index)),
            right_to_left: direction_of(code) == Direction::Rtl,
            number: number_formatter(),
        }
    }
}

impl Env for Live {
    fn category(&self, n: Arg<'_>) -> Category {
        let operands = match n {
            Arg::Int(n) => PluralOperands::from(n),
            Arg::Float(n) => match Decimal::try_from_str(&message::plain_number(n)) {
                Ok(decimal) => PluralOperands::from(&decimal),
                Err(_) => return Category::Other,
            },
            Arg::Text(text) => match Decimal::try_from_str(text.trim()) {
                Ok(decimal) => PluralOperands::from(&decimal),
                Err(_) => return Category::Other,
            },
        };
        self.rules.as_ref().map_or(Category::Other, |rules| {
            category(rules.category_for(operands))
        })
    }

    fn number(&self, n: f64) -> String {
        (self.number)(self.code, n)
    }

    fn isolate(&self, text: &str) -> bool {
        self.right_to_left || message::has_right_to_left(text)
    }
}

fn category(category: PluralCategory) -> Category {
    match category {
        PluralCategory::Zero => Category::Zero,
        PluralCategory::One => Category::One,
        PluralCategory::Two => Category::Two,
        PluralCategory::Few => Category::Few,
        PluralCategory::Many => Category::Many,
        PluralCategory::Other => Category::Other,
    }
}

fn source_index() -> usize {
    index_of(SOURCE).unwrap_or_default()
}

/// The cardinal plural rules of `LOCALES[index]`, made on first use on each thread (ICU4X's
/// rules are not `Sync`; with compiled data they are a pointer to static tables). `None`
/// only if the compiled data lacked the locale and English, which it does not.
fn rules_at(index: usize) -> Option<Rc<PluralRules>> {
    thread_local! {
        static RULES: RefCell<HashMap<usize, Option<Rc<PluralRules>>>> =
            RefCell::new(HashMap::new());
    }
    let code = LOCALES.get(index)?.code;
    RULES.with(|rules| {
        rules
            .borrow_mut()
            .entry(index)
            .or_insert_with(|| {
                parse_locale(code)
                    .or_else(|| parse_locale("en"))
                    .map(Rc::new)
            })
            .clone()
    })
}

fn parse_locale(code: &str) -> Option<PluralRules> {
    let locale = IcuLocale::try_from_str(code).ok()?;
    PluralRules::try_new_cardinal((&locale).into()).ok()
}

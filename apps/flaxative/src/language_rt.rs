//! The interface language at run time (i18n spec §5.2, §5.5; plan Task 8).
//!
//! The process's language is `flaxative-i18n`'s, and this module is the one place that sets
//! it (`flaxative_i18n::set_language`; `cargo xtask i18n check` refuses a call anywhere but
//! `apps/flaxative`):
//!
//! - **at start**, before the window's first frame, from the startup load: the forced language
//!   (`FLAXATIVE_LANG`), else the machine's, else the system's locale, else `en-US`
//!   ([`startup`], over `flaxative_core::language::startup_language`);
//! - **when the store asks** (`Effect::ApplyLanguage`): a language chosen in Settings, the
//!   account's `locale` adopted, the system's locale while the machine never chose.
//!
//! A forced language holds for the whole run: what the store asks is then logged and left
//! (the machine's language and the account's `locale` are still written by the store, so the
//! next run without `FLAXATIVE_LANG` starts in the chosen one).

use flaxative_core::Client;
use flaxative_core::language::startup_language;
use flaxative_core::shell::TrayModel;
use flaxative_core::shell::tray::tray_model;
use flaxative_i18n::resolve_locale;

/// The pseudo-locale's code (`flaxative_i18n::PSEUDO`, compiled in only with the crate's
/// `pseudo` feature, which test builds enable): `FLAXATIVE_LANG=x-pseudo` starts in it there,
/// and in English elsewhere.
pub const PSEUDO: &str = "x-pseudo";

/// The language to start in: the pseudo-locale when it is forced, else
/// [`startup_language`] (`forced`, else `machine`, else `system`, each resolved by the
/// original's rules; `en-US` when none resolves).
#[must_use]
pub fn startup(forced: Option<&str>, machine: Option<&str>, system: &str) -> &'static str {
    if forced.is_some_and(|code| code.eq_ignore_ascii_case(PSEUDO)) {
        return PSEUDO;
    }
    startup_language(machine, system, forced)
}

/// Whether `code` (from `FLAXATIVE_LANG`) names a language: one of the list by the original's
/// rules, or the pseudo-locale.
#[must_use]
pub fn is_language(code: &str) -> bool {
    code.eq_ignore_ascii_case(PSEUDO) || resolve_locale(code).is_some()
}

/// The process's language, as the runtime sets it.
#[derive(Debug, Default)]
pub(crate) struct LanguageRuntime {
    /// `FLAXATIVE_LANG` named a language: it holds for the run.
    forced: bool,
}

impl LanguageRuntime {
    /// Sets the language to start in ([`startup`]), from `FLAXATIVE_LANG` (`forced`), the
    /// machine's stored language and the system's locale. Called once, with the startup load,
    /// before the first snapshot is published (so before the window's first frame). A forced
    /// code that names no language is ignored (and logged).
    pub(crate) fn start(forced: Option<&str>, machine: Option<&str>, system: &str) -> Self {
        let forced = forced.filter(|code| {
            let known = is_language(code);
            if !known {
                tracing::warn!(
                    code,
                    "FLAXATIVE_LANG names no language of the list; ignored"
                );
            }
            known
        });
        let code = startup(forced, machine, system);
        set(code);
        tracing::info!(
            language = code,
            forced = forced.is_some(),
            "the interface language"
        );
        Self {
            forced: forced.is_some(),
        }
    }

    /// `Effect::ApplyLanguage`: the store's language, unless one is forced for this run.
    /// Whether the language changed: what the platform shows in it outside the window (the
    /// tray, the desktop entry, the badge's description) is then made again
    /// ([`retranslated_tray`], `MachineRuntime::follow`).
    pub(crate) fn apply(&self, code: &'static str) -> bool {
        if self.forced {
            tracing::debug!(
                code,
                "a language to apply; FLAXATIVE_LANG holds for this run"
            );
            return false;
        }
        let changed = code != flaxative_i18n::language();
        if changed {
            tracing::info!(language = code, "the interface language changes");
        }
        set(code);
        changed
    }
}

/// The tray as `client` stands, made in the current language: the store made the model it
/// last sent before the language was applied (its menu and tooltip are text), so the runtime
/// shows this one after a change ([`LanguageRuntime::apply`]). `None`: no icon is shown.
#[must_use]
pub(crate) fn retranslated_tray(client: &Client) -> Option<TrayModel> {
    tray_model(&client.view())
}

/// The one call of `flaxative_i18n::set_language` (spec §5.2).
fn set(code: &str) {
    flaxative_i18n::set_language(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pseudo_locale_is_forced_by_its_code() {
        assert_eq!(startup(Some("x-pseudo"), Some("fr"), "de-DE"), PSEUDO);
        assert_eq!(startup(Some("X-PSEUDO"), None, "en-US"), PSEUDO);
        assert!(is_language("x-pseudo"));
    }

    #[test]
    fn otherwise_forced_then_machine_then_system() {
        assert_eq!(startup(Some("ja"), Some("fr"), "de-DE"), "ja");
        assert_eq!(startup(None, Some("fr"), "de-DE"), "fr");
        assert_eq!(startup(None, None, "de-DE"), "de");
        assert_eq!(startup(None, None, "C"), "en-US");
    }

    /// A client with its settings loaded and a tray host: the store sent a tray model.
    fn client_with_a_tray() -> Client {
        use flaxative_core::shell::TrayAvailability;
        use flaxative_core::{
            AccountsStored, ClientEvent, ClientLoad, CoreConfig, CoreEvent, LocalSettings,
            ShellEvent,
        };

        let instance = url::Url::parse("https://chat.example.com").expect("a URL");
        let mut settings = LocalSettings::new(uuid::Uuid::from_u128(7), String::new());
        settings.instance_url = instance.clone();
        let load = ClientLoad {
            machine: settings.split().0,
            stored: AccountsStored::default(),
            accounts: Vec::new(),
        };
        let (mut client, _) = Client::from_load(CoreConfig::new(instance), load);
        client.apply(ClientEvent::Machine(CoreEvent::Shell(
            ShellEvent::TrayAvailability(TrayAvailability::Available),
        )));
        client
    }

    fn labels(model: &TrayModel) -> Vec<String> {
        use flaxative_core::shell::TrayItem;
        model
            .menu
            .iter()
            .filter_map(|item| match item {
                TrayItem::Action { label, .. }
                | TrayItem::Radio { label, .. }
                | TrayItem::Submenu { label, .. } => Some(label.clone()),
                TrayItem::Separator => None,
            })
            .collect()
    }

    /// i18n plan Task 27: the model the store sent was made in the language of its event;
    /// after a change the runtime shows the tray made again, in the new language (the test's
    /// thread language stands for the process's, which only the runtime sets).
    #[test]
    fn tray_menu_follows_the_language() {
        use std::sync::LazyLock;

        use flaxative_i18n::{Catalogue, with_catalogue};

        static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
            Catalogue::from_po(concat!(
                "msgid \"Open settings\"\nmsgstr \"Ouvrir les réglages\"\n\n",
                "msgid \"Quit {appName}\"\nmsgstr \"Quitter {appName}\"\n\n",
            ))
            .expect("the test catalogue parses")
        });

        let client = client_with_a_tray();
        let sent = client
            .machine()
            .shell
            .tray_model
            .clone()
            .expect("the store sent a tray");
        assert!(labels(&sent).iter().any(|label| label == "Open settings"));
        let english = retranslated_tray(&client).expect("a tray in English");
        assert!(
            labels(&english)
                .iter()
                .any(|label| label == "Open settings")
        );

        let french =
            with_catalogue("fr", &FRENCH, || retranslated_tray(&client)).expect("a tray in French");
        assert_ne!(french, sent);
        let labels = labels(&french);
        assert!(
            labels.iter().any(|label| label == "Ouvrir les réglages"),
            "{labels:?}"
        );
        assert!(
            labels.iter().any(|label| label == "Quitter Flaxative"),
            "{labels:?}"
        );
        assert!(!labels.iter().any(|label| label == "Open settings"));
    }

    #[test]
    fn a_forced_code_must_name_a_language() {
        assert!(is_language("pt-BR"));
        assert!(is_language("fr_CA"));
        assert!(!is_language("klingon"));
        assert!(!is_language(""));
    }
}

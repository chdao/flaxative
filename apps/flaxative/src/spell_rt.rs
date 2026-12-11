//! Spellcheck at run time (i18n spec §8.3, §8.5; plan Task 32): [`SpellRuntime`] implements
//! `flaxative_ui::spell::Speller` over `flaxative-spell` and the dictionary store
//! (`flaxative_platform::spell_store`).
//!
//! - **Off the UI thread.** The UI polls the futures of [`Speller::check`] and
//!   [`Speller::suggest`] on iced's executor; all their work (finding the files, verifying,
//!   parsing, checking, suggesting) runs on the tokio runtime's blocking pool, and the future
//!   only waits for the answer. A suggestion can take a second (Catalan, Danish) and Greek's
//!   dictionary holds some 60 MB once parsed (Task 29's measurements).
//! - **Which dictionary.** Per language tag: the bundled English (`dictionary-en`, en-US), else
//!   the system's (Linux), else the cache, else nothing until it is downloaded
//!   ([`Speller::ensure`]). Each is parsed once, when first needed, and kept for the run; one
//!   that does not parse (the original's Turkish) is reported [`DictionaryState::Failed`],
//!   never a panic.
//! - **Which languages.** Those picked by hand; with "Detect while typing", the draft's language
//!   too (among the table's, `en-GB` when the system prefers it). With neither, the system's
//!   language when it has a dictionary here, else English. A language whose dictionary is not
//!   here is not checked; a picked one is fetched, a detected one after its third detection in
//!   the run ([`DETECTIONS_BEFORE_DOWNLOAD`]), so one foreign word does not fetch 19 MB.
//! - **The checker** is rebuilt when the dictionaries or the personal words change.
//! - **Privacy.** No word or text leaves the machine; a download names only a language's
//!   package. Logs carry tags, package names, sizes, counts and error kinds, never text or words.
//! - `FLUXER_SPELL_FORBID=1` ([`FORBID_ENV`]): nothing is downloaded; bundled, system and cached
//!   dictionaries still work. `FLAXATIVE_SPELL_BASE_URL` ([`BASE_URL_ENV`], tests): downloads
//!   come from that loopback server instead of the original's host.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Instant;

use flaxative_platform::spell_store::{SpellStore, SystemPair};
use flaxative_spell::{
    BUNDLED_PACKAGE, Checker, Dictionary, LANGUAGES, Package, detect_preferring, language_for,
};
use flaxative_ui::spell::{DictionaryState, DictionaryStatus, SpellLanguages, Speller};
use futures_util::future::BoxFuture;
use url::Url;

/// Set to `1`: no dictionary is downloaded (tests, CI, a run that must not fetch).
pub const FORBID_ENV: &str = "FLUXER_SPELL_FORBID";
/// A loopback `http` URL the dictionaries are downloaded from instead of the original's host
/// (tests).
pub const BASE_URL_ENV: &str = "FLAXATIVE_SPELL_BASE_URL";
/// A detected language's dictionary is fetched once it has been detected this many times in
/// the run (spec §8.3).
pub const DETECTIONS_BEFORE_DOWNLOAD: u32 = 3;

/// The spellchecker the window is given (`Services::speller`). Cheap to clone.
#[derive(Clone)]
pub struct SpellRuntime {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for SpellRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpellRuntime").finish_non_exhaustive()
    }
}

/// What a checker was built from: its dictionaries and the personal words.
type CheckerKey = (Vec<Key>, Vec<String>);

/// A parsed dictionary, or the knowledge that it does not parse.
type Slot = Arc<OnceLock<Option<Dictionary>>>;

/// What a dictionary is, once a tag is resolved.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Key {
    Bundled,
    /// A system pair, by its `.aff` file.
    System(PathBuf),
    /// A package of the table, from the cache.
    Package(&'static str),
}

/// A package's download.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fetch {
    Running(u8),
    Failed,
}

#[derive(Default)]
struct State {
    /// The system dictionaries found, by tag (of the table).
    system: HashMap<&'static str, SystemPair>,
    /// System pairs that could not be read or parsed: never offered again this run.
    bad_system: HashSet<PathBuf>,
    /// The packages whose files are in the cache.
    cached: HashSet<&'static str>,
    /// Downloads running or failed, by package.
    fetches: HashMap<&'static str, Fetch>,
    /// How often each tag was detected while its dictionary was not here.
    detections: HashMap<&'static str, u32>,
    /// The dictionaries the last check used, for its suggestions.
    last_keys: Vec<Key>,
}

struct Shared {
    store: SpellStore,
    handle: tokio::runtime::Handle,
    /// The system's languages, best first (`en-GB` for English when one of them is).
    preferred: Vec<String>,
    /// The table's packages, with the replacements of [`SpellRuntime::start_with_table`].
    packages: Vec<Package>,
    state: Mutex<State>,
    loaded: Mutex<HashMap<Key, Slot>>,
    checker: Mutex<Option<(CheckerKey, Arc<Checker>)>>,
}

impl SpellRuntime {
    /// The spellchecker of a client: its store from `data_dir` and the run's configuration
    /// ([`store_for`]), its work on `handle`'s runtime, the system's locale for English's
    /// region.
    #[must_use]
    pub fn for_client(
        config: &crate::Config,
        data_dir: &Path,
        handle: tokio::runtime::Handle,
        system_locale: &str,
    ) -> Self {
        Self::start(
            store_for(config, data_dir),
            handle,
            vec![system_locale.to_owned()],
        )
    }

    /// A spellchecker over `store`, working on `handle`'s runtime; `preferred` are the
    /// system's languages. Looks for the system's and the cached dictionaries in the
    /// background, for [`Speller::status`].
    #[must_use]
    pub fn start(
        store: SpellStore,
        handle: tokio::runtime::Handle,
        preferred: Vec<String>,
    ) -> Self {
        Self::start_with_table(store, handle, preferred, Vec::new())
    }

    /// [`Self::start`] with packages that replace the table's of the same name (tests: a
    /// package served by a local server with files of their own).
    #[must_use]
    pub fn start_with_table(
        store: SpellStore,
        handle: tokio::runtime::Handle,
        preferred: Vec<String>,
        replaced: Vec<Package>,
    ) -> Self {
        let mut packages = replaced;
        for package in flaxative_spell::PACKAGES {
            if !packages.iter().any(|known| known.name == package.name) {
                packages.push(package);
            }
        }
        let shared = Arc::new(Shared {
            store,
            handle,
            preferred,
            packages,
            state: Mutex::new(State::default()),
            loaded: Mutex::new(HashMap::new()),
            checker: Mutex::new(None),
        });
        let scan = Arc::clone(&shared);
        drop(shared.handle.spawn_blocking(move || scan.scan()));
        Self { shared }
    }

    /// Runs `work` on the blocking pool and answers with its result; `fallback` if it panics
    /// or the runtime has stopped.
    fn off_thread<T, F>(&self, fallback: T, work: F) -> BoxFuture<'static, T>
    where
        T: Send + 'static,
        F: FnOnce(&Arc<Shared>) -> T + Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let shared = Arc::clone(&self.shared);
        drop(self.shared.handle.spawn_blocking(move || {
            let _ = tx.send(work(&shared));
        }));
        Box::pin(async move { rx.await.unwrap_or(fallback) })
    }
}

/// The store of this run: under `data_dir`; downloads from [`crate::Config::spell_base_url`]
/// when it is set; none with [`crate::Config::spell_forbid`], or with `--devserver` unless a
/// base is set (a fixture run fetches nothing from the internet).
#[must_use]
pub fn store_for(config: &crate::Config, data_dir: &Path) -> SpellStore {
    let store = SpellStore::new(data_dir);
    let store = match &config.spell_base_url {
        Some(base) => match store.clone().with_base_url(base) {
            Some(local) => local,
            None => {
                tracing::warn!("{BASE_URL_ENV} is not a loopback http URL; downloads off");
                store.without_downloads()
            }
        },
        None if config.devserver.is_some() => store.without_downloads(),
        None => store,
    };
    if config.spell_forbid {
        store.without_downloads()
    } else {
        store
    }
}

/// Whether `url` may be [`BASE_URL_ENV`]: `http` on the loopback interface.
#[must_use]
pub fn is_test_base(url: &Url) -> bool {
    SpellStore::new(Path::new("")).with_base_url(url).is_some()
}

impl Speller for SpellRuntime {
    fn check(
        &self,
        text: String,
        languages: SpellLanguages,
    ) -> BoxFuture<'static, Vec<Range<usize>>> {
        self.off_thread(Vec::new(), move |shared| shared.check(&text, &languages))
    }

    fn suggest(&self, word: String, languages: SpellLanguages) -> BoxFuture<'static, Vec<String>> {
        self.off_thread(Vec::new(), move |shared| shared.suggest(&word, &languages))
    }

    fn status(&self) -> Vec<DictionaryStatus> {
        self.shared.status()
    }

    fn ensure(&self, tag: String) {
        Shared::ensure(&self.shared, &tag, true);
    }
}

impl Shared {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn package(&self, name: &str) -> Option<&Package> {
        self.packages.iter().find(|package| package.name == name)
    }

    /// Finds the system's and the cached dictionaries of every language (blocking: `stat`s).
    fn scan(&self) {
        let mut system = Vec::new();
        let mut cached = Vec::new();
        for language in &LANGUAGES {
            if language.package == BUNDLED_PACKAGE {
                continue;
            }
            let Some(package) = self.package(language.package) else {
                continue;
            };
            if let Some(pair) = self.store.system_pair(language.tag, package) {
                system.push((language.tag, pair));
            }
            if self.store.is_cached(package) {
                cached.push(package.name);
            }
        }
        tracing::debug!(
            system = system.len(),
            cached = cached.len(),
            "spellcheck: dictionaries found"
        );
        let mut state = self.state();
        for (tag, pair) in system {
            if !state.bad_system.contains(&pair.aff) {
                state.system.entry(tag).or_insert(pair);
            }
        }
        state.cached.extend(cached);
    }

    /// The dictionary of `tag` if it is here (blocking: `stat`s).
    fn resolve(&self, tag: &str) -> Option<Key> {
        let language = language_for(tag)?;
        if language.package == BUNDLED_PACKAGE {
            return Some(Key::Bundled);
        }
        let package = self.package(language.package)?;
        if let Some(pair) = self.state().system.get(language.tag) {
            return Some(Key::System(pair.aff.clone()));
        }
        if let Some(pair) = self.store.system_pair(language.tag, package) {
            let mut state = self.state();
            if !state.bad_system.contains(&pair.aff) {
                let key = Key::System(pair.aff.clone());
                state.system.insert(language.tag, pair);
                return Some(key);
            }
        }
        if self.store.is_cached(package) {
            let mut state = self.state();
            state.cached.insert(package.name);
            if state.fetches.get(package.name) == Some(&Fetch::Failed) {
                // Cached, but it does not parse: reported failed until asked again.
                return None;
            }
            return Some(Key::Package(package.name));
        }
        self.state().cached.remove(package.name);
        None
    }

    /// Starts fetching `tag`'s dictionary unless it is bundled, installed, cached or being
    /// fetched; a failed one is tried again only when `retry_failed` (asked from the
    /// settings), not when a check finds it missing again.
    fn ensure(self: &Arc<Self>, tag: &str, retry_failed: bool) {
        let Some(language) = language_for(tag) else {
            return;
        };
        if language.package == BUNDLED_PACKAGE {
            return;
        }
        let Some(package) = self.package(language.package).copied() else {
            return;
        };
        let tag = language.tag;
        {
            let mut state = self.state();
            if state.system.contains_key(tag) {
                return;
            }
            match state.fetches.get(package.name) {
                Some(Fetch::Running(_)) => return,
                Some(Fetch::Failed) if !retry_failed => return,
                Some(Fetch::Failed) => {
                    state.fetches.remove(package.name);
                    // A cached package that did not parse is parsed again.
                    self.forget(&Key::Package(package.name));
                }
                None if state.cached.contains(package.name) => return,
                None => {}
            }
            if !self.store.downloads_allowed() {
                tracing::debug!(tag, "spellcheck: downloads are off; not fetched");
                return;
            }
            state.fetches.insert(package.name, Fetch::Running(0));
        }
        tracing::info!(
            tag,
            package = package.name,
            "spellcheck: fetching a dictionary"
        );
        let shared = Arc::clone(self);
        drop(self.handle.spawn(async move {
            let lookup = Arc::clone(&shared);
            let here = shared
                .handle
                .spawn_blocking(move || lookup.resolve(tag))
                .await
                .ok()
                .flatten();
            if here.is_some() {
                shared.state().fetches.remove(package.name);
                return;
            }
            let progress = {
                let shared = Arc::clone(&shared);
                move |percent: u8| {
                    if let Some(fetch) = shared.state().fetches.get_mut(package.name) {
                        *fetch = Fetch::Running(percent.min(99));
                    }
                }
            };
            let result = shared.store.download(&package, progress).await;
            let mut state = shared.state();
            match result {
                Ok(()) => {
                    state.fetches.remove(package.name);
                    state.cached.insert(package.name);
                    drop(state);
                    shared.forget(&Key::Package(package.name));
                }
                Err(error) => {
                    tracing::warn!(tag, %error, "spellcheck: a dictionary could not be fetched");
                    state.fetches.insert(package.name, Fetch::Failed);
                }
            }
        }));
    }

    /// Drops what is known of a dictionary, so it is read again when next needed.
    fn forget(&self, key: &Key) {
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
        *self.checker.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The parsed dictionary of `key`, parsing it the first time (blocking; a concurrent
    /// caller waits for that parse instead of starting its own).
    fn load(&self, key: &Key) -> Option<Dictionary> {
        let slot = Arc::clone(
            self.loaded
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key.clone())
                .or_default(),
        );
        slot.get_or_init(|| self.parse(key)).clone()
    }

    fn parse(&self, key: &Key) -> Option<Dictionary> {
        let started = Instant::now();
        let (name, read) = match key {
            Key::Bundled => return Some(flaxative_spell::english().clone()),
            Key::System(aff) => {
                let pair = SystemPair {
                    aff: aff.clone(),
                    dic: aff.with_extension("dic"),
                };
                ("system", SpellStore::read_system(&pair))
            }
            Key::Package(name) => {
                let package = self.package(name)?;
                (*name, self.store.read_cached(package))
            }
        };
        let parsed = read
            .map_err(|error| error.to_string())
            .and_then(|(aff, dic)| Dictionary::parse(&aff, &dic).map_err(|_| "parse".to_owned()));
        match parsed {
            Ok(dictionary) => {
                tracing::info!(
                    dictionary = name,
                    dropped_lines = dictionary.dropped_lines(),
                    ms = started.elapsed().as_millis(),
                    "spellcheck: a dictionary was loaded"
                );
                Some(dictionary)
            }
            Err(error) => {
                tracing::warn!(
                    dictionary = name,
                    error,
                    "spellcheck: a dictionary cannot be used"
                );
                let mut state = self.state();
                match key {
                    Key::System(aff) => {
                        state.bad_system.insert(aff.clone());
                        state.system.retain(|_, pair| pair.aff != *aff);
                    }
                    Key::Package(name) => {
                        state.fetches.insert(name, Fetch::Failed);
                    }
                    Key::Bundled => {}
                }
                None
            }
        }
    }

    /// The dictionaries to check `text` with; see the module documentation. Counts a
    /// detection when `detecting`.
    fn keys_for(
        self: &Arc<Self>,
        text: &str,
        languages: &SpellLanguages,
        detecting: bool,
    ) -> Vec<Key> {
        let mut wanted: Vec<&'static str> = Vec::new();
        for tag in &languages.languages {
            if let Some(language) = language_for(tag)
                && !wanted.contains(&language.tag)
            {
                wanted.push(language.tag);
            }
        }
        let mut detected = None;
        if languages.auto_detect && detecting {
            let among: Vec<&str> = LANGUAGES.iter().map(|language| language.tag).collect();
            let preferred: Vec<&str> = self.preferred.iter().map(String::as_str).collect();
            detected = detect_preferring(text, &among, &preferred);
            if let Some(tag) = detected
                && !wanted.contains(&tag)
            {
                wanted.push(tag);
            }
        }
        if wanted.is_empty() {
            let system = self
                .preferred
                .iter()
                .filter_map(|tag| language_for(tag))
                .map(|language| language.tag)
                .find(|tag| self.resolve(tag).is_some());
            wanted.push(system.unwrap_or("en-US"));
        }
        let mut keys = Vec::new();
        for tag in wanted {
            match self.resolve(tag) {
                Some(key) => {
                    if !keys.contains(&key) {
                        keys.push(key);
                    }
                }
                None if Some(tag) == detected => {
                    let seen = {
                        let mut state = self.state();
                        let seen = state.detections.entry(tag).or_default();
                        *seen += 1;
                        *seen
                    };
                    if seen == DETECTIONS_BEFORE_DOWNLOAD {
                        self.ensure(tag, false);
                    }
                }
                None => self.ensure(tag, false),
            }
        }
        keys.sort();
        keys
    }

    /// The checker over `keys` and the personal words, rebuilt when either changed.
    fn checker(&self, keys: Vec<Key>, personal: &[String]) -> Arc<Checker> {
        let wanted = (keys, personal.to_vec());
        if let Some((built, checker)) =
            &*self.checker.lock().unwrap_or_else(PoisonError::into_inner)
            && *built == wanted
        {
            return Arc::clone(checker);
        }
        let dictionaries: Vec<Dictionary> =
            wanted.0.iter().filter_map(|key| self.load(key)).collect();
        let checker = Arc::new(Checker::new(dictionaries, personal));
        tracing::debug!(
            dictionaries = wanted.0.len(),
            personal = personal.len(),
            "spellcheck: the checker was rebuilt"
        );
        *self.checker.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((wanted, Arc::clone(&checker)));
        checker
    }

    fn check(self: &Arc<Self>, text: &str, languages: &SpellLanguages) -> Vec<Range<usize>> {
        let started = Instant::now();
        let keys = self.keys_for(text, languages, true);
        self.state().last_keys.clone_from(&keys);
        let checker = self.checker(keys, &languages.personal);
        let ranges = checker.misspelled(text);
        tracing::debug!(
            misspelled = ranges.len(),
            ms = started.elapsed().as_millis(),
            "spellcheck: a text was checked"
        );
        ranges
    }

    fn suggest(self: &Arc<Self>, word: &str, languages: &SpellLanguages) -> Vec<String> {
        let started = Instant::now();
        let last = self.state().last_keys.clone();
        let keys = if last.is_empty() {
            self.keys_for(word, languages, false)
        } else {
            last
        };
        let suggestions = self.checker(keys, &languages.personal).suggest(word);
        tracing::debug!(
            suggestions = suggestions.len(),
            ms = started.elapsed().as_millis(),
            "spellcheck: suggestions were made"
        );
        suggestions
    }

    fn status(&self) -> Vec<DictionaryStatus> {
        let state = self.state();
        LANGUAGES
            .iter()
            .map(|language| {
                let state = if language.package == BUNDLED_PACKAGE {
                    DictionaryState::Bundled
                } else if state.system.contains_key(language.tag) {
                    DictionaryState::Installed
                } else {
                    match state.fetches.get(language.package) {
                        Some(Fetch::Running(percent)) => DictionaryState::Downloading(*percent),
                        Some(Fetch::Failed) => DictionaryState::Failed,
                        None if state.cached.contains(language.package) => DictionaryState::Ready,
                        None => DictionaryState::Absent,
                    }
                };
                DictionaryStatus {
                    tag: language.tag.to_owned(),
                    state,
                }
            })
            .collect()
    }
}

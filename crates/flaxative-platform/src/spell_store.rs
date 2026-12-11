//! The dictionary store (i18n spec §8.3, D11): where a spellcheck language's Hunspell pair
//! comes from, in this order:
//!
//! 1. **bundled**: `dictionary-en` (en-US), compiled into `flaxative-spell`; nothing to read;
//! 2. **the system's**, on Linux: `.aff`/`.dic` pairs under `/usr/share/hunspell`,
//!    `/usr/share/myspell` (and `myspell/dicts`) and the same under every `XDG_DATA_DIRS` entry
//!    ([`system_dirs`], [`SpellStore::system_pair`]);
//! 3. **downloaded on demand** from the original's source, [`DICTIONARY_BASE`]
//!    (`<package>@<version>/index.aff` and `index.dic`), with the original's table of sizes and
//!    SHA-256 (`flaxative_spell::PACKAGES`), into `<data_dir>/spellcheck/<package>@<version>/`
//!    ([`SpellStore::download`]): the host list is that one host ([`DICTIONARY_HOSTS`]); each
//!    file is checked for size and SHA-256 before it is used and deleted when it fails; a read
//!    may wait 15 s for bytes ([`READ_TIMEOUT`]); a failed file is tried again after 5, 15 and
//!    45 s ([`RETRY_DELAYS`]).
//!
//! A cached file is checked again (size, then SHA-256) every time it is read
//! ([`SpellStore::read_cached`]), so a file changed on disk is never parsed.
//!
//! Everything here blocks or awaits I/O: never on the UI thread. Logs carry package names,
//! sizes and error kinds, never a path's contents, a word or a text.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use flaxative_spell::{FileSpec, Package};
use fluxer_proto::update::{Asset, AssetKind};
use sha2::{Digest, Sha256};
use url::{Host, Url};

use crate::update::{DownloadError, Downloader, HostPolicy, UpdateHttp};

/// Where the original's desktop app downloads its dictionaries (`Spellcheck.ts:98-101`):
/// `<base><package>@<version>/index.aff` and `index.dic`.
pub const DICTIONARY_BASE: &str = "https://fluxerstatic.com/desktop/spellcheck/dictionaries/";

/// The one host dictionaries are fetched from (spec §8.3), HTTPS only.
pub const DICTIONARY_HOSTS: HostPolicy = HostPolicy {
    hosts: &["fluxerstatic.com"],
    https_only: true,
};

/// The hosts a test server may run on ([`SpellStore::with_base_url`]): the loopback interface
/// only.
pub const LOOPBACK_HOSTS: HostPolicy = HostPolicy {
    hosts: &["127.0.0.1", "localhost"],
    https_only: false,
};

/// How long a download may wait for its next bytes (`Spellcheck.ts:102`).
pub const READ_TIMEOUT: Duration = Duration::from_secs(15);

/// After a failed try, a file is tried again after each of these (`Spellcheck.ts:103-104`).
pub const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(45),
];

/// The largest system dictionary file read: the original's largest `.dic` is 19.4 MB.
pub const MAX_SYSTEM_FILE: u64 = 128 * 1024 * 1024;

/// The folder under the data directory the downloads are cached in.
pub const CACHE_FOLDER: &str = "spellcheck";

/// The user agent of the dictionary downloads: the product, no version and no account.
const USER_AGENT: &str = "Flaxative";

/// Why a dictionary could not be had. No variant carries a URL, a path or file contents.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    /// Downloads are off (`FLUXER_SPELL_FORBID`, or a run that must not fetch).
    #[error("dictionary downloads are off")]
    Forbidden,
    /// The download failed, after its retries.
    #[error(transparent)]
    Download(#[from] DownloadError),
    /// A cached file is not the table's (size or SHA-256); it was deleted.
    #[error("the dictionary file is damaged")]
    Damaged,
    /// A file is larger than [`MAX_SYSTEM_FILE`].
    #[error("the dictionary file is too large")]
    TooLarge,
    /// A file is not UTF-8 (some system dictionaries are in a legacy encoding).
    #[error("the dictionary file is not UTF-8")]
    NotUtf8,
    /// The file could not be read: the I/O error's kind.
    #[error("the dictionary file could not be read: {0}")]
    Io(String),
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind().to_string())
    }
}

/// A system dictionary: the two files of one pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPair {
    pub aff: PathBuf,
    pub dic: PathBuf,
}

/// Where dictionaries are looked for and fetched from; see the module documentation. Cheap
/// to clone.
#[derive(Debug, Clone)]
pub struct SpellStore {
    cache_dir: PathBuf,
    system_dirs: Vec<PathBuf>,
    base: Url,
    policy: HostPolicy,
    retry_delays: Vec<Duration>,
    downloads: bool,
}

impl SpellStore {
    /// The store of a client whose data directory is `data_dir`: the cache under
    /// `data_dir/spellcheck`, the system's dictionary folders ([`system_dirs`]),
    /// [`DICTIONARY_BASE`] and its host, [`RETRY_DELAYS`], downloads on.
    ///
    /// # Panics
    ///
    /// Never: [`DICTIONARY_BASE`] is a valid URL.
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            cache_dir: data_dir.join(CACHE_FOLDER),
            system_dirs: system_dirs(),
            base: Url::parse(DICTIONARY_BASE).expect("the dictionary base is a URL"),
            policy: DICTIONARY_HOSTS,
            retry_delays: RETRY_DELAYS.to_vec(),
            downloads: true,
        }
    }

    /// Downloads from `base` instead (`FLAXATIVE_SPELL_BASE_URL`, tests): only an `http` URL
    /// on the loopback interface is taken, and the host list becomes [`LOOPBACK_HOSTS`]; any
    /// other URL is refused (`None`), so no setting can point the client at another host.
    #[must_use]
    pub fn with_base_url(mut self, base: &Url) -> Option<Self> {
        if !is_loopback_http(base) {
            return None;
        }
        let mut base = base.clone();
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        self.base = base;
        self.policy = LOOPBACK_HOSTS;
        Some(self)
    }

    /// Looks for system dictionaries in `dirs` instead of [`system_dirs`] (tests: none, or a
    /// temporary folder).
    #[must_use]
    pub fn with_system_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.system_dirs = dirs;
        self
    }

    /// Other waits between tries than [`RETRY_DELAYS`] (tests).
    #[must_use]
    pub fn with_retry_delays(mut self, delays: Vec<Duration>) -> Self {
        self.retry_delays = delays;
        self
    }

    /// Nothing is downloaded ([`StoreError::Forbidden`]); bundled, system and cached
    /// dictionaries still work.
    #[must_use]
    pub fn without_downloads(mut self) -> Self {
        self.downloads = false;
        self
    }

    /// Whether [`Self::download`] may fetch.
    #[must_use]
    pub fn downloads_allowed(&self) -> bool {
        self.downloads
    }

    /// The folder a package's files are cached in: `<cache>/<package>@<version>`.
    #[must_use]
    pub fn package_dir(&self, package: &Package) -> PathBuf {
        self.cache_dir
            .join(format!("{}@{}", package.name, package.version))
    }

    /// The URL of one of a package's files.
    fn url(&self, package: &Package, file: &str) -> Option<Url> {
        self.base
            .join(&format!("{}@{}/{file}", package.name, package.version))
            .ok()
    }

    /// Whether both of a package's files are in the cache with the table's sizes. Blocks
    /// (two `stat`s); the hashes are checked when the files are read.
    #[must_use]
    pub fn is_cached(&self, package: &Package) -> bool {
        let dir = self.package_dir(package);
        has_size(&dir.join("index.aff"), package.aff.size)
            && has_size(&dir.join("index.dic"), package.dic.size)
    }

    /// A package's files from the cache, each checked for its size and then its SHA-256
    /// against the table. Blocks (reads and hashes up to 20 MB).
    ///
    /// # Errors
    ///
    /// [`StoreError::Damaged`] when a file is not the table's (both files are deleted);
    /// [`StoreError::Io`] when one is missing or cannot be read; [`StoreError::NotUtf8`].
    pub fn read_cached(&self, package: &Package) -> Result<(String, String), StoreError> {
        let dir = self.package_dir(package);
        let read = |name: &str, spec: &FileSpec| read_verified(&dir.join(name), spec);
        match read("index.aff", &package.aff)
            .and_then(|aff| Ok((aff, read("index.dic", &package.dic)?)))
        {
            Ok((aff, dic)) => Ok((text(aff)?, text(dic)?)),
            Err(StoreError::Damaged) => {
                tracing::warn!(
                    package = package.name,
                    "a cached dictionary is not the table's; deleted"
                );
                remove(&dir.join("index.aff"));
                remove(&dir.join("index.dic"));
                Err(StoreError::Damaged)
            }
            Err(error) => Err(error),
        }
    }

    /// The system dictionary for the language `tag` of `package`, if one is installed
    /// ([`system_names`] in each of the store's system folders, in order). Blocks (`stat`s).
    #[must_use]
    pub fn system_pair(&self, tag: &str, package: &Package) -> Option<SystemPair> {
        let names = system_names(tag, package);
        for dir in &self.system_dirs {
            for name in &names {
                let pair = SystemPair {
                    aff: dir.join(format!("{name}.aff")),
                    dic: dir.join(format!("{name}.dic")),
                };
                if pair.aff.is_file() && pair.dic.is_file() {
                    return Some(pair);
                }
            }
            if let Some(pair) = any_regional(dir, &names) {
                return Some(pair);
            }
        }
        None
    }

    /// Reads a system pair. Blocks.
    ///
    /// # Errors
    ///
    /// [`StoreError::TooLarge`], [`StoreError::NotUtf8`] or [`StoreError::Io`].
    pub fn read_system(pair: &SystemPair) -> Result<(String, String), StoreError> {
        let read = |path: &Path| -> Result<String, StoreError> {
            if fs::metadata(path)?.len() > MAX_SYSTEM_FILE {
                return Err(StoreError::TooLarge);
            }
            text(fs::read(path)?)
        };
        Ok((read(&pair.aff)?, read(&pair.dic)?))
    }

    /// Downloads a package's two files into its cache folder ([`Self::package_dir`]), unless
    /// they are there already, each checked for size and SHA-256 before it is kept (the
    /// existing [`Downloader`]). A file that fails is tried again after each of the store's
    /// retry delays. `progress` gets the percentage of both files done.
    ///
    /// # Errors
    ///
    /// [`StoreError::Forbidden`] when downloads are off; else the last try's
    /// [`StoreError::Download`] ([`DownloadError::HostRefused`] at once, without a request,
    /// for a URL off the host list).
    pub async fn download(
        &self,
        package: &Package,
        progress: impl Fn(u8) + Send + Sync,
    ) -> Result<(), StoreError> {
        if !self.downloads {
            return Err(StoreError::Forbidden);
        }
        let dir = self.package_dir(package);
        let total = package.aff.size + package.dic.size;
        let report = |done: u64| {
            let percent = done.saturating_mul(100) / total.max(1);
            progress(u8::try_from(percent.min(100)).unwrap_or(100));
        };
        let downloader = Downloader::new(UpdateHttp::with_hosts_and_read_timeout(
            USER_AGENT,
            self.policy,
            READ_TIMEOUT,
        ));
        for (name, spec, before) in [
            ("index.aff", &package.aff, 0),
            ("index.dic", &package.dic, package.aff.size),
        ] {
            let Some(asset) = self.asset(package, name, spec) else {
                return Err(DownloadError::HostRefused.into());
            };
            self.download_file(&downloader, &asset, &dir, |received| {
                report(before + received);
            })
            .await
            .inspect_err(|error| {
                tracing::warn!(
                    package = package.name,
                    file = name,
                    size = spec.size,
                    %error,
                    "a dictionary download failed"
                );
            })?;
        }
        tracing::info!(
            package = package.name,
            size = total,
            "a dictionary was downloaded and verified"
        );
        Ok(())
    }

    /// One file, with its retries.
    async fn download_file(
        &self,
        downloader: &Downloader,
        asset: &Asset,
        dir: &Path,
        progress: impl Fn(u64) + Send + Sync,
    ) -> Result<(), StoreError> {
        let mut delays = self.retry_delays.iter();
        loop {
            match downloader
                .download(asset, dir, |received, _| progress(received))
                .await
            {
                Ok(_) => return Ok(()),
                Err(error) => {
                    let lasting = matches!(
                        error,
                        DownloadError::HostRefused
                            | DownloadError::NoSpace
                            | DownloadError::ReadOnly
                            | DownloadError::Cancelled
                    );
                    match delays.next() {
                        Some(delay) if !lasting => {
                            tracing::debug!(
                                %error,
                                after_ms = delay.as_millis(),
                                "a dictionary file is tried again"
                            );
                            tokio::time::sleep(*delay).await;
                        }
                        _ => return Err(error.into()),
                    }
                }
            }
        }
    }

    fn asset(&self, package: &Package, name: &str, spec: &FileSpec) -> Option<Asset> {
        Some(Asset {
            name: name.to_owned(),
            url: self.url(package, name)?,
            sha256: sha256_bytes(spec.sha256)?,
            size: spec.size,
            kind: AssetKind::Unknown(String::new()),
        })
    }
}

/// The folders system dictionaries are looked for in, on Linux: `/usr/share/hunspell`,
/// `/usr/share/myspell`, `/usr/share/myspell/dicts`, and the same three under each
/// `XDG_DATA_DIRS` entry. None elsewhere.
#[must_use]
pub fn system_dirs() -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        system_dirs_from(std::env::var("XDG_DATA_DIRS").ok().as_deref())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

/// [`system_dirs`] over a given `XDG_DATA_DIRS` value.
#[must_use]
pub fn system_dirs_from(xdg_data_dirs: Option<&str>) -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("/usr/share")];
    for entry in xdg_data_dirs.unwrap_or_default().split(':') {
        let entry = entry.trim();
        if entry.starts_with('/') {
            roots.push(PathBuf::from(entry.trim_end_matches('/')));
        }
    }
    let mut out = Vec::new();
    for root in roots {
        for sub in ["hunspell", "myspell", "myspell/dicts"] {
            let dir = root.join(sub);
            if !out.contains(&dir) {
                out.push(dir);
            }
        }
    }
    out
}

/// The file names (without `.aff`/`.dic`) a system dictionary for `tag` may have, best
/// first, as the original's `system-hunspell` names them: `pt_BR` for `pt-BR`; for a tag
/// without a region, the language (`fr`) and its usual region (`fr_FR`, `nb_NO`).
#[must_use]
pub fn system_names(tag: &str, package: &Package) -> Vec<String> {
    let tag = tag.trim().replace('_', "-");
    let mut parts = tag.split('-');
    let language = parts.next().unwrap_or_default().to_ascii_lowercase();
    let region = parts.next().map(str::to_ascii_uppercase);
    let package_language = package
        .name
        .strip_prefix("dictionary-")
        .unwrap_or(package.name)
        .split('-')
        .next()
        .unwrap_or_default()
        .to_owned();
    let mut names = Vec::new();
    let mut push = |name: String| {
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    };
    if let Some(region) = region.filter(|region| region.len() == 2) {
        push(format!("{language}_{region}"));
        return names;
    }
    for language in [language.as_str(), package_language.as_str()] {
        if let Some(region) = usual_region(language) {
            push(format!("{language}_{region}"));
        }
        push(language.to_owned());
    }
    names
}

/// For a language whose table has one dictionary, any `<language>_<REGION>` pair in `dir`
/// (the first by name), when none of `names` is there. Not for English and Portuguese, whose
/// regions are different dictionaries.
fn any_regional(dir: &Path, names: &[String]) -> Option<SystemPair> {
    let language = names.last()?;
    if language.contains('_') || matches!(language.as_str(), "en" | "pt") {
        return None;
    }
    let prefix = format!("{language}_");
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "aff")
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| stem.starts_with(&prefix))
        })
        .collect();
    found.sort();
    found.into_iter().find_map(|aff| {
        let dic = aff.with_extension("dic");
        dic.is_file().then_some(SystemPair { aff, dic })
    })
}

/// The region a language's system dictionary is usually filed under.
fn usual_region(language: &str) -> Option<&'static str> {
    Some(match language {
        "be" => "BY",
        "bg" => "BG",
        "ca" | "es" | "eu" | "gl" => "ES",
        "cs" => "CZ",
        "da" => "DK",
        "de" => "DE",
        "el" => "GR",
        "en" => "US",
        "et" => "EE",
        "fa" => "IR",
        "fo" => "FO",
        "fr" => "FR",
        "he" => "IL",
        "hr" => "HR",
        "hu" => "HU",
        "is" => "IS",
        "it" => "IT",
        "ko" => "KR",
        "lt" => "LT",
        "lv" => "LV",
        "nb" | "no" => "NO",
        "nl" => "NL",
        "pl" => "PL",
        "pt" => "BR",
        "ro" => "RO",
        "ru" => "RU",
        "sk" => "SK",
        "sl" => "SI",
        "sr" => "RS",
        "sv" => "SE",
        "tr" => "TR",
        "uk" => "UA",
        "vi" => "VN",
        _ => return None,
    })
}

/// Whether `url` is `http` on the loopback interface.
fn is_loopback_http(url: &Url) -> bool {
    url.scheme() == "http"
        && url.username().is_empty()
        && url.password().is_none()
        && match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            Some(Host::Ipv6(_)) | None => false,
        }
}

fn has_size(path: &Path, size: u64) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == size)
}

/// The file at `path` if it has the size of `spec` (checked first, before reading) and its
/// SHA-256.
fn read_verified(path: &Path, spec: &FileSpec) -> Result<Vec<u8>, StoreError> {
    let mut file = File::open(path)?;
    if file.metadata()?.len() != spec.size {
        return Err(StoreError::Damaged);
    }
    let mut bytes = Vec::with_capacity(usize::try_from(spec.size).unwrap_or(0));
    file.read_to_end(&mut bytes)?;
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    if Some(digest) != sha256_bytes(spec.sha256) {
        return Err(StoreError::Damaged);
    }
    Ok(bytes)
}

fn text(bytes: Vec<u8>) -> Result<String, StoreError> {
    String::from_utf8(bytes).map_err(|_| StoreError::NotUtf8)
}

/// The 32 bytes of a lowercase hex SHA-256.
fn sha256_bytes(hex: &str) -> Option<[u8; 32]> {
    let hex = hex.as_bytes();
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0_u8; 32];
    for (index, pair) in hex.chunks(2).enumerate() {
        let digit = |c: u8| char::from(c).to_digit(16);
        out[index] = u8::try_from(digit(pair[0])? * 16 + digit(pair[1])?).ok()?;
    }
    Some(out)
}

fn remove(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(kind = %error.kind(), "cannot remove a dictionary file");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str) -> &'static Package {
        flaxative_spell::package_named(name).expect("a package of the table")
    }

    #[test]
    fn system_names_follow_the_tag() {
        assert_eq!(system_names("pt-BR", package("dictionary-pt")), ["pt_BR"]);
        assert_eq!(
            system_names("en-GB", package("dictionary-en-gb")),
            ["en_GB"]
        );
        assert_eq!(
            system_names("fr", package("dictionary-fr")),
            ["fr_FR", "fr"]
        );
        assert_eq!(
            system_names("no", package("dictionary-nb")),
            ["no_NO", "no", "nb_NO", "nb"]
        );
    }

    #[test]
    fn system_dirs_add_each_xdg_entry() {
        let dirs = system_dirs_from(Some("/opt/share:relative:/usr/share/"));
        assert_eq!(dirs[0], PathBuf::from("/usr/share/hunspell"));
        assert!(dirs.contains(&PathBuf::from("/opt/share/myspell/dicts")));
        assert!(!dirs.iter().any(|dir| dir.starts_with("relative")));
        assert_eq!(dirs.len(), 6);
    }

    #[test]
    fn only_loopback_http_replaces_the_base() {
        let store = || SpellStore::new(Path::new("/nonexistent"));
        for refused in [
            "https://fluxerstatic.com/",
            "http://example.org/",
            "https://127.0.0.1/",
            "http://user@127.0.0.1/",
        ] {
            let url = Url::parse(refused).expect("url");
            assert!(store().with_base_url(&url).is_none(), "{refused}");
        }
        let url = Url::parse("http://127.0.0.1:9/dicts").expect("url");
        let store = store().with_base_url(&url).expect("loopback");
        assert_eq!(
            store
                .url(package("dictionary-fr"), "index.aff")
                .map(String::from),
            Some(format!(
                "http://127.0.0.1:9/dicts/dictionary-fr@{}/index.aff",
                package("dictionary-fr").version
            ))
        );
    }

    #[test]
    fn the_table_hashes_decode() {
        for package in &flaxative_spell::PACKAGES {
            assert!(
                sha256_bytes(package.aff.sha256).is_some(),
                "{}",
                package.name
            );
            assert!(
                sha256_bytes(package.dic.sha256).is_some(),
                "{}",
                package.name
            );
        }
        assert_eq!(sha256_bytes("zz"), None);
    }
}

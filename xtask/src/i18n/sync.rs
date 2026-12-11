//! `cargo xtask i18n sync --from <fork> [--rev <commit>]`: for each of the 43 non-source
//! locales, the entries of the fork's `fluxer_app/src/features/i18n/locales/<locale>/
//! messages.po` whose (context, source) is in `source.pot` and whose translation is not empty
//! go to `locales/upstream/<locale>.po`, without comments, its header naming the fork's
//! commit. The messages of `source.pot` that no catalogue of the fork has (the client's own)
//! go to `locales/own/TODO.pot`. Nothing else of `own/` is touched. A translation that does
//! not validate (`flaxative_i18n::validate`) is left out and named.
//!
//! The fork is read, never written: from its working tree, or with `--rev` from that commit
//! (`git show`). Nothing is downloaded.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, bail, ensure};
use flaxative_i18n::po;

use super::{Key, LOCALES_DIR, po_entry, po_header};

/// A locale's catalogue in the fork, from its root.
fn catalogue_path(code: &str) -> String {
    format!("fluxer_app/src/features/i18n/locales/{code}/messages.po")
}

/// The messages of `source.pot`, in its order.
fn source_messages(root: &Path) -> Result<Vec<Key>> {
    let path = root.join(LOCALES_DIR).join("source.pot");
    let text = fs::read_to_string(&path)
        .with_context(|| format!("read {} (run `cargo xtask i18n extract`)", path.display()))?;
    let entries =
        po::parse(&text).map_err(|error| anyhow::anyhow!("{}: {error}", path.display()))?;
    Ok(entries
        .into_iter()
        .map(|entry| (entry.context, entry.source))
        .collect())
}

/// Reads the fork: its working tree, or one commit of it.
struct Fork<'a> {
    dir: &'a Path,
    rev: Option<&'a str>,
}

impl Fork<'_> {
    /// The file at `path` from the fork's root; `None` when it is not there.
    fn read(&self, path: &str) -> Result<Option<String>> {
        match self.rev {
            None => match fs::read_to_string(self.dir.join(path)) {
                Ok(text) => Ok(Some(text)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error).with_context(|| format!("read {path} of the fork")),
            },
            Some(rev) => {
                let output = self
                    .git()
                    .args(["show", &format!("{rev}:{path}")])
                    .output()
                    .context("run `git show` in the fork")?;
                if !output.status.success() {
                    return Ok(None);
                }
                String::from_utf8(output.stdout)
                    .map(Some)
                    .with_context(|| format!("{path} at {rev} is not UTF-8"))
            }
        }
    }

    /// The commit the catalogues are read at, in full; "unknown" outside a git checkout.
    fn commit(&self) -> Result<String> {
        let rev = self.rev.unwrap_or("HEAD");
        let output = self
            .git()
            .args(["rev-parse", "--verify", &format!("{rev}^{{commit}}")])
            .output();
        match output {
            Ok(output) if output.status.success() => {
                Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
            }
            _ if self.rev.is_some() => bail!("`{rev}` is not a commit of {}", self.dir.display()),
            _ => Ok("unknown".to_owned()),
        }
    }

    fn git(&self) -> Command {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(self.dir);
        cmd
    }
}

pub(super) fn run(root: &Path, from: &Path, rev: Option<&str>) -> Result<()> {
    let fork = Fork { dir: from, rev };
    let commit = fork.commit()?;
    let sources = source_messages(root)?;
    // Each message's place in `source.pot`.
    let wanted: HashMap<&Key, usize> = sources
        .iter()
        .enumerate()
        .map(|(i, key)| (key, i))
        .collect();
    let upstream_dir = root.join(LOCALES_DIR).join("upstream");
    fs::create_dir_all(&upstream_dir)
        .with_context(|| format!("create {}", upstream_dir.display()))?;

    // Every (context, source) any catalogue of the fork has, translated or not.
    let mut known: BTreeSet<Key> = BTreeSet::new();
    let mut read_any = false;
    for locale in flaxative_i18n::LOCALES {
        if locale.code == flaxative_i18n::SOURCE {
            continue;
        }
        let Some(text) = fork.read(&catalogue_path(locale.code))? else {
            eprintln!("    {:<7} no catalogue in the fork", locale.code);
            continue;
        };
        read_any = true;
        let entries = po::parse(&text)
            .map_err(|error| anyhow::anyhow!("{}: {error}", catalogue_path(locale.code)))?;
        // By place in `source.pot`; the first entry of a pair wins.
        let mut kept: BTreeMap<usize, &po::Entry> = BTreeMap::new();
        for entry in &entries {
            let key = (entry.context.clone(), entry.source.clone());
            if !entry.translation.is_empty()
                && let Some(&place) = wanted.get(&key)
            {
                // A translation this client cannot read (an ICU branch the original's
                // parser takes and ours refuses) is left out: the English shows, as the
                // build would do with it anyway, and `i18n check` stays an error for own/.
                match flaxative_i18n::validate(&entry.source, &entry.translation, locale.code) {
                    Ok(()) => {
                        kept.entry(place).or_insert(entry);
                    }
                    Err(error) => eprintln!(
                        "    {:<7} left out {:?}: {error}",
                        locale.code, entry.source
                    ),
                }
            }
            known.insert(key);
        }
        let mut out = po_header(&[
            ("Language", locale.code),
            ("X-Generator", "cargo xtask i18n sync"),
            ("X-Source-Commit", &commit),
        ]);
        for entry in kept.values() {
            po_entry(
                &mut out,
                entry.context.as_deref(),
                &entry.source,
                &entry.translation,
            );
        }
        let path = upstream_dir.join(format!("{}.po", locale.code));
        fs::write(&path, out.trim_end().to_owned() + "\n")
            .with_context(|| format!("write {}", path.display()))?;
        eprintln!(
            "    {:<7} {} found, {} missing",
            locale.code,
            kept.len(),
            sources.len() - kept.len()
        );
    }
    ensure!(
        read_any,
        "no catalogue found under {}/fluxer_app/src/features/i18n/locales{}",
        from.display(),
        rev.map(|rev| format!(" at {rev}")).unwrap_or_default()
    );

    let own: Vec<&Key> = sources.iter().filter(|key| !known.contains(*key)).collect();
    let own_dir = root.join(LOCALES_DIR).join("own");
    fs::create_dir_all(&own_dir).with_context(|| format!("create {}", own_dir.display()))?;
    let mut out = po_header(&[
        ("X-Generator", "cargo xtask i18n sync"),
        ("X-Source-Commit", &commit),
    ]);
    for (context, source) in &own {
        po_entry(&mut out, context.as_deref(), source, "");
    }
    let path = own_dir.join("TODO.pot");
    fs::write(&path, out.trim_end().to_owned() + "\n")
        .with_context(|| format!("write {}", path.display()))?;
    eprintln!(
        "    {} messages: {} shared with the original, {} the client's own (own/TODO.pot); fork at {commit}",
        sources.len(),
        sources.len() - own.len(),
        own.len()
    );
    Ok(())
}

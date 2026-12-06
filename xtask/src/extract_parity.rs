//! `cargo xtask extract-parity --fork <path>`: turn the Electron app's settings search index
//! into the settings parity list, `docs/parity/settings.toml`.
//!
//! Input: every `*Index.ts` under
//! `<fork>/fluxer_app/src/features/user/components/settings_utils/search_index/`. Each
//! declares one `Array<SearchableSettingDescriptor>` of object literals; of every entry this
//! reads `id`, `tabType`, `sectionId`, `audience`, `tags` and `label`. A label is a string, a
//! `msg({message: '…'})` descriptor constant, or `{...DESCRIPTOR, values: {…}}`; a descriptor
//! is looked up in the index file itself and then in the `@app/…` module the file imports it
//! from. The files are read as text (no TypeScript parser): strings, comments and bracket
//! nesting are understood, nothing else needs to be.
//!
//! Output: one `[[setting]]` table per entry with `id`, `tab`, `section`, `label`,
//! `audience`, `tags`, `status = "planned"` and `owner` (the number of the sub-project that
//! builds it, see the program overview). Running it again merges: entries already in the list
//! keep their place, their `status`, their `owner` and any other key added by hand (only the
//! fields read from the fork are refreshed), entries the fork's index does not have are left
//! alone, and new ids are appended. Comments in the file are not kept.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};
use toml::{Table, Value};

/// The parity list, relative to the workspace root.
pub const DEFAULT_LIST: &str = "docs/parity/settings.toml";
/// The fork's settings search index, relative to the fork checkout.
const INDEX_DIR: &str = "fluxer_app/src/features/user/components/settings_utils/search_index";
/// What the fork's `@app/` import alias points at, relative to the fork checkout.
const APP_SRC: &str = "fluxer_app/src";
/// The declaration every index file has exactly one of.
const INDEX_DECLARATION: &str = "Array<SearchableSettingDescriptor> = [";
/// The keys this tool writes, in the order it writes them. Other keys follow.
const KNOWN_KEYS: [&str; 8] = [
    "id", "tab", "section", "label", "audience", "tags", "status", "owner",
];
/// The status of an entry nobody has looked at yet.
const STATUS_NEW: &str = "planned";

const HEADER: &str = "\
# Settings parity list: every setting of the original (Electron) client and where the native
# client stands on it. `cargo xtask extract-parity --fork <fork checkout>` generated it from the
# fork's settings search index and merges new entries in when run again; `cargo xtask
# parity-check` (part of `cargo xtask ci`) fails when an entry lacks a status or an owner.
#
# Maintained by hand: `status` (\"planned\", \"done\" or \"dropped\"), `owner` (the number of
# the sub-project that builds the setting, 1 to 20, see the program overview) and `note`.
# Everything else comes from the fork and is overwritten by the next extract. Entries whose id
# the fork's index does not have (fork additions, sections without a search entry) are kept.
# Comments other than this header are not kept.
";

/// One entry of the fork's settings search index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extracted {
    pub id: String,
    pub tab: String,
    pub section: Option<String>,
    pub label: String,
    pub audience: Option<String>,
    pub tags: Vec<String>,
}

/// The sub-project that builds the settings of a tab unless the list says otherwise
/// (`docs/superpowers/specs/2026-11-11-fluxer-native-program-overview.md`): voice is 2, text
/// chat 4, the desktop shell (notification settings, shortcuts, the desktop tab) 6, and the
/// parity long tail, 7, takes the rest.
fn default_owner(tab: &str) -> &'static str {
    match tab {
        "voice_video" => "2",
        "chat_settings" => "4",
        "notifications" | "keybinds" | "desktop_settings" => "6",
        _ => "7",
    }
}

/// Extracts the fork's index and merges it into the list at `out` (default:
/// [`DEFAULT_LIST`] under `workspace_root`). With `dry_run`, prints the ids that would be
/// added, one per line, and writes nothing.
pub fn run(workspace_root: &Path, fork: &Path, out: Option<&Path>, dry_run: bool) -> Result<()> {
    let out: PathBuf = match out {
        Some(path) => path.to_path_buf(),
        None => workspace_root.join(DEFAULT_LIST),
    };
    let extracted = extract(fork)?;
    let existing = if out.exists() {
        read_list(&out)?
    } else {
        Vec::new()
    };
    let (merged, added) = merge(existing, &extracted);
    if dry_run {
        for id in &added {
            println!("{id}");
        }
        eprintln!(
            "xtask extract-parity: {} entries in the fork, {} not in {}",
            extracted.len(),
            added.len(),
            out.display()
        );
        return Ok(());
    }
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    fs::write(&out, render_list(&merged)).with_context(|| format!("write {}", out.display()))?;
    eprintln!(
        "xtask extract-parity: wrote {} ({} entries, {} new)",
        out.display(),
        merged.len(),
        added.len()
    );
    Ok(())
}

/// The ids of the fork's index that `list` does not have.
pub fn missing_ids(fork: &Path, list: &[Table]) -> Result<Vec<String>> {
    let known: HashSet<&str> = list
        .iter()
        .filter_map(|setting| str_of(setting, "id"))
        .collect();
    Ok(extract(fork)?
        .into_iter()
        .map(|entry| entry.id)
        .filter(|id| !known.contains(id.as_str()))
        .collect())
}

/// Reads and parses a parity list: its `[[setting]]` tables, in file order.
pub fn read_list(path: &Path) -> Result<Vec<Table>> {
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    parse_list(&text).with_context(|| format!("parse {}", path.display()))
}

fn parse_list(text: &str) -> Result<Vec<Table>> {
    let mut document: Table = text.parse().context("not valid TOML")?;
    let settings = match document.remove("setting") {
        None => return Ok(Vec::new()),
        Some(Value::Array(settings)) => settings,
        Some(_) => bail!("`setting` must be an array of tables (`[[setting]]`)"),
    };
    settings
        .into_iter()
        .map(|setting| match setting {
            Value::Table(table) => Ok(table),
            _ => Err(anyhow!(
                "`setting` must be an array of tables (`[[setting]]`)"
            )),
        })
        .collect()
}

/// The string under `key`, if there is one.
pub fn str_of<'a>(setting: &'a Table, key: &str) -> Option<&'a str> {
    setting.get(key).and_then(Value::as_str)
}

/// Merges the fork's entries into the list. Returns the new list and the ids that were added.
fn merge(mut list: Vec<Table>, extracted: &[Extracted]) -> (Vec<Table>, Vec<String>) {
    let mut added = Vec::new();
    for entry in extracted {
        let existing = list
            .iter_mut()
            .find(|setting| str_of(setting, "id") == Some(entry.id.as_str()));
        match existing {
            Some(setting) => apply_fork_fields(setting, entry),
            None => {
                let mut setting = Table::new();
                apply_fork_fields(&mut setting, entry);
                setting.insert("status".into(), Value::String(STATUS_NEW.into()));
                setting.insert(
                    "owner".into(),
                    Value::String(default_owner(&entry.tab).into()),
                );
                list.push(setting);
                added.push(entry.id.clone());
            }
        }
    }
    (list, added)
}

/// Sets the fields that come from the fork; `status`, `owner` and hand-added keys stay.
fn apply_fork_fields(setting: &mut Table, entry: &Extracted) {
    let mut set = |key: &str, value: Option<&String>| match value {
        Some(value) => {
            setting.insert(key.into(), Value::String(value.clone()));
        }
        None => {
            setting.remove(key);
        }
    };
    set("id", Some(&entry.id));
    set("tab", Some(&entry.tab));
    set("section", entry.section.as_ref());
    set("label", Some(&entry.label));
    set("audience", entry.audience.as_ref());
    let tags = entry.tags.iter().cloned().map(Value::String).collect();
    setting.insert("tags".into(), Value::Array(tags));
}

/// The list as TOML: the header, then one `[[setting]]` per entry with the known keys first.
fn render_list(list: &[Table]) -> String {
    let mut out = String::from(HEADER);
    for setting in list {
        out.push_str("\n[[setting]]\n");
        for key in KNOWN_KEYS {
            if let Some(value) = setting.get(key) {
                let _ = writeln!(out, "{key} = {}", render_value(value));
            }
        }
        for (key, value) in setting {
            if !KNOWN_KEYS.contains(&key.as_str()) {
                let _ = writeln!(out, "{key} = {}", render_value(value));
            }
        }
    }
    out
}

/// Strings (and arrays of them) always as basic strings, so the file reads the same whatever
/// a label contains; anything else as the `toml` crate prints it.
fn render_value(value: &Value) -> String {
    match value {
        Value::String(text) => basic_string(text),
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(render_value).collect();
            format!("[{}]", items.join(", "))
        }
        other => other.to_string(),
    }
}

fn basic_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Reads every index file of the fork, in file-name order, entries in source order.
pub fn extract(fork: &Path) -> Result<Vec<Extracted>> {
    let dir = fork.join(INDEX_DIR);
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .with_context(|| {
            format!(
                "read {} (is --fork the fluxer fork checkout, the directory containing \
                 `fluxer_app/`?)",
                dir.display()
            )
        })?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with("Index.ts"))
        })
        .collect();
    files.sort();
    ensure!(!files.is_empty(), "no `*Index.ts` in {}", dir.display());

    let mut modules = Modules::new(fork);
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for file in &files {
        let source =
            fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
        let found = extract_file(&source, &mut modules)
            .with_context(|| format!("in {}", file.display()))?;
        for entry in found {
            ensure!(
                seen.insert(entry.id.clone()),
                "setting id `{}` appears twice in the fork's index (second time in {})",
                entry.id,
                file.display()
            );
            entries.push(entry);
        }
    }
    Ok(entries)
}

/// The entries of one index file.
fn extract_file(source: &str, modules: &mut Modules) -> Result<Vec<Extracted>> {
    let start = source
        .find(INDEX_DECLARATION)
        .with_context(|| format!("no `{INDEX_DECLARATION}` declaration"))?;
    // The `[` that ends the declaration opens the array.
    let open = start + INDEX_DECLARATION.len() - 1;
    let close = matching_bracket(source, open).context("the index array is not closed")?;
    let local = descriptors(source);
    let imports = imports(source);

    let mut entries = Vec::new();
    for element in split_top_level(&source[open + 1..close]) {
        let element = element.trim();
        if element.is_empty() {
            continue;
        }
        ensure!(
            element.starts_with('{') && element.ends_with('}'),
            "an index entry that is not an object literal: `{}`",
            excerpt(element)
        );
        let properties = properties(&element[1..element.len() - 1]);
        let get = |key: &str| properties.get(key).copied();
        let id = get("id")
            .and_then(string_value)
            .with_context(|| format!("an entry without a string `id`: `{}`", excerpt(element)))?;
        let tab = get("tabType")
            .and_then(string_value)
            .with_context(|| format!("entry `{id}` has no string `tabType`"))?;
        let label_source = get("label").with_context(|| format!("entry `{id}` has no `label`"))?;
        let label = resolve_label(label_source, &local, &imports, modules)
            .with_context(|| format!("label of entry `{id}`"))?;
        let tags = match get("tags") {
            Some(tags) => string_array(tags)
                .with_context(|| format!("entry `{id}`: `tags` is not an array of strings"))?,
            None => Vec::new(),
        };
        entries.push(Extracted {
            section: get("sectionId").and_then(string_value),
            audience: get("audience").and_then(string_value),
            id,
            tab,
            label,
            tags,
        });
    }
    Ok(entries)
}

/// The text of a label: a string literal, or the `message` of the descriptor it names.
fn resolve_label(
    value: &str,
    local: &HashMap<String, String>,
    imports: &HashMap<String, Import>,
    modules: &mut Modules,
) -> Result<String> {
    if let Some(text) = string_value(value) {
        return Ok(text);
    }
    // `NAME`, or `{...NAME, values: {…}}`.
    let name = match value.strip_prefix('{') {
        Some(object) => object
            .trim_start()
            .strip_prefix("...")
            .map(|rest| identifier_prefix(rest.trim_start()))
            .filter(|name| !name.is_empty())
            .with_context(|| format!("unsupported label `{}`", excerpt(value)))?,
        None => {
            let name = identifier_prefix(value);
            ensure!(
                !name.is_empty() && name.len() == value.len(),
                "unsupported label `{}`",
                excerpt(value)
            );
            name
        }
    };
    if let Some(message) = local.get(name) {
        return Ok(message.clone());
    }
    let import = imports
        .get(name)
        .with_context(|| format!("`{name}` is neither declared nor imported"))?;
    modules
        .descriptor(&import.module, &import.name)
        .with_context(|| format!("`{name}` (imported from `{}`)", import.module))
}

/// A name imported into a file: where from, and what it is called there.
#[derive(Debug)]
struct Import {
    module: String,
    name: String,
}

/// The descriptors of the fork's modules, read when first asked for.
struct Modules {
    app_src: PathBuf,
    loaded: HashMap<String, HashMap<String, String>>,
}

impl Modules {
    fn new(fork: &Path) -> Self {
        Self {
            app_src: fork.join(APP_SRC),
            loaded: HashMap::new(),
        }
    }

    /// The `message` of descriptor `name` exported by `module` (an `@app/…` specifier).
    fn descriptor(&mut self, module: &str, name: &str) -> Result<String> {
        if !self.loaded.contains_key(module) {
            let relative = module
                .strip_prefix("@app/")
                .with_context(|| format!("`{module}` is not an `@app/` module"))?;
            let source = ["ts", "tsx"]
                .iter()
                .find_map(|extension| {
                    fs::read_to_string(self.app_src.join(format!("{relative}.{extension}"))).ok()
                })
                .with_context(|| {
                    format!(
                        "cannot read `{relative}.ts(x)` under {}",
                        self.app_src.display()
                    )
                })?;
            self.loaded.insert(module.to_owned(), descriptors(&source));
        }
        self.loaded
            .get(module)
            .and_then(|descriptors| descriptors.get(name))
            .cloned()
            .with_context(|| format!("`{module}` declares no `msg()` descriptor `{name}`"))
    }
}

/// Every `const NAME = msg({ message: '…', … })` of a file: name to message.
fn descriptors(source: &str) -> HashMap<String, String> {
    const MARKER: &str = "= msg(";
    let mut found = HashMap::new();
    let mut from = 0;
    while let Some(at) = source[from..].find(MARKER) {
        let marker = from + at;
        from = marker + MARKER.len();
        let name = identifier_suffix(source[..marker].trim_end());
        let Some(open) = source[from..].find('{').map(|i| from + i) else {
            continue;
        };
        if !source[from..open].trim().is_empty() {
            continue;
        }
        let Some(close) = matching_bracket(source, open) else {
            continue;
        };
        let properties = properties(&source[open + 1..close]);
        if let Some(message) = properties.get("message").copied().and_then(string_value)
            && !name.is_empty()
        {
            found.insert(name.to_owned(), message);
        }
        from = close;
    }
    found
}

/// Every named import of a file: local name to module and exported name.
fn imports(source: &str) -> HashMap<String, Import> {
    let mut found = HashMap::new();
    let mut rest = source;
    while let Some(at) = find_statement(rest, "import ") {
        rest = &rest[at + "import ".len()..];
        let Some(end) = rest.find(';') else { break };
        let statement = &rest[..end];
        rest = &rest[end..];
        let (Some(open), Some(close)) = (statement.find('{'), statement.find('}')) else {
            continue;
        };
        let Some(module) = statement[close..]
            .find("from")
            .and_then(|from| string_value(statement[close + from + "from".len()..].trim()))
        else {
            continue;
        };
        for name in statement[open + 1..close].split(',') {
            let name = name.trim();
            let name = name.strip_prefix("type ").unwrap_or(name).trim();
            if name.is_empty() {
                continue;
            }
            let (exported, local) = match name.split_once(" as ") {
                Some((exported, local)) => (exported.trim(), local.trim()),
                None => (name, name),
            };
            found.insert(
                local.to_owned(),
                Import {
                    module: module.clone(),
                    name: exported.to_owned(),
                },
            );
        }
    }
    found
}

/// The offset of the next `keyword` that starts a line.
fn find_statement(source: &str, keyword: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = source[from..].find(keyword) {
        let at = from + at;
        if at == 0 || source.as_bytes()[at - 1] == b'\n' {
            return Some(at);
        }
        from = at + keyword.len();
    }
    None
}

/// The leading identifier characters of `text`.
fn identifier_prefix(text: &str) -> &str {
    let end = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
        .unwrap_or(text.len());
    &text[..end]
}

/// The trailing identifier characters of `text`.
fn identifier_suffix(text: &str) -> &str {
    let start = text
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
        .map_or(0, |i| i + 1);
    &text[start..]
}

/// The top-level `key: value` pairs of an object literal's body, values trimmed. Spreads and
/// shorthand properties have no `key:` and are skipped.
fn properties(body: &str) -> HashMap<&str, &str> {
    let mut found = HashMap::new();
    for part in split_top_level(body) {
        let part = part.trim();
        let key = identifier_prefix(part);
        if key.is_empty() {
            continue;
        }
        if let Some(value) = part[key.len()..].trim_start().strip_prefix(':') {
            found.insert(key, value.trim());
        }
    }
    found
}

/// Splits at the commas that are not inside a string, a comment or brackets.
fn split_top_level(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut depth = 0_usize;
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if let Some(after) = skip_string_or_comment(text, i) {
            i = after;
            continue;
        }
        match bytes[i] {
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&text[start..]);
    parts
}

/// The offset of the bracket closing the one at `open`.
fn matching_bracket(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0_usize;
    let mut i = open;
    while i < bytes.len() {
        if let Some(after) = skip_string_or_comment(text, i) {
            i = after;
            continue;
        }
        match bytes[i] {
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// If a string literal or a comment starts at `at`, the offset just after it.
fn skip_string_or_comment(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    match bytes[at] {
        quote @ (b'\'' | b'"' | b'`') => {
            let mut i = at + 1;
            while i < bytes.len() {
                match bytes[i] {
                    b'\\' => i += 1,
                    b if b == quote => return Some(i + 1),
                    _ => {}
                }
                i += 1;
            }
            Some(bytes.len())
        }
        b'/' if bytes.get(at + 1) == Some(&b'/') => {
            Some(text[at..].find('\n').map_or(bytes.len(), |i| at + i))
        }
        b'/' if bytes.get(at + 1) == Some(&b'*') => Some(
            text[at + 2..]
                .find("*/")
                .map_or(bytes.len(), |i| at + 2 + i + 2),
        ),
        _ => None,
    }
}

/// The value of a string literal, or of string literals joined with `+`. `None` when `source`
/// is anything else.
fn string_value(source: &str) -> Option<String> {
    let mut value = String::new();
    let mut rest = source.trim();
    loop {
        let (part, after) = string_literal(rest)?;
        value.push_str(&part);
        rest = after.trim_start();
        match rest.strip_prefix('+') {
            Some(more) => rest = more.trim_start(),
            None => return rest.is_empty().then_some(value),
        }
    }
}

/// `['a', 'b']` as its strings.
fn string_array(source: &str) -> Option<Vec<String>> {
    let inner = source.trim().strip_prefix('[')?.strip_suffix(']')?;
    split_top_level(inner)
        .into_iter()
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(string_value)
        .collect()
}

/// Parses the string literal `source` starts with: its value and what follows it.
fn string_literal(source: &str) -> Option<(String, &str)> {
    let mut chars = source.char_indices();
    let (_, quote) = chars
        .next()
        .filter(|(_, c)| matches!(c, '\'' | '"' | '`'))?;
    let mut value = String::new();
    while let Some((i, c)) = chars.next() {
        match c {
            c if c == quote => return Some((value, &source[i + c.len_utf8()..])),
            '\\' => {
                let (_, escaped) = chars.next()?;
                match escaped {
                    'n' => value.push('\n'),
                    't' => value.push('\t'),
                    'r' => value.push('\r'),
                    'u' => {
                        let digits: String = chars.by_ref().take(4).map(|(_, c)| c).collect();
                        value.push(char::from_u32(u32::from_str_radix(&digits, 16).ok()?)?);
                    }
                    other => value.push(other),
                }
            }
            c => value.push(c),
        }
    }
    None
}

/// The start of `text` on one line, for error messages.
fn excerpt(text: &str) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(80) {
        Some((end, _)) => format!("{}…", &flat[..end]),
        None => flat,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_literals_with_escapes_and_concatenation() {
        assert_eq!(string_value("'a'"), Some("a".into()));
        assert_eq!(string_value("\"it's\""), Some("it's".into()));
        assert_eq!(string_value("'it\\'s \\u00e9'"), Some("it's é".into()));
        assert_eq!(string_value("'a' +\n\t'b'"), Some("ab".into()));
        assert_eq!(string_value("NAME"), None);
        assert_eq!(string_value("'a' b"), None);
        assert_eq!(string_value("'unterminated"), None);
    }

    #[test]
    fn commas_inside_strings_comments_and_brackets_do_not_split() {
        let parts = split_top_level("a: 'x, y', b: [1, 2], // c, d\n e: () => f(1, 2)");
        assert_eq!(parts.len(), 3, "{parts:?}");
    }

    #[test]
    fn properties_skip_spreads() {
        let found = properties("...BASE, values: {a: 1}, message: 'm'");
        assert_eq!(found.get("message"), Some(&"'m'"));
        assert_eq!(found.get("values"), Some(&"{a: 1}"));
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn new_entries_get_the_owner_of_their_tab() {
        assert_eq!(default_owner("voice_video"), "2");
        assert_eq!(default_owner("chat_settings"), "4");
        assert_eq!(default_owner("keybinds"), "6");
        assert_eq!(default_owner("my_profile"), "7");
        assert_eq!(default_owner("a_tab_added_later"), "7");
    }

    #[test]
    fn rendered_list_parses_back() {
        let entry = Extracted {
            id: "x".into(),
            tab: "appearance".into(),
            section: None,
            label: "Say \"hi\" \\ bye".into(),
            audience: None,
            tags: vec!["a".into()],
        };
        let (list, added) = merge(Vec::new(), &[entry]);
        assert_eq!(added, ["x"]);
        let parsed = parse_list(&render_list(&list)).expect("valid TOML");
        assert_eq!(parsed, list);
        assert_eq!(str_of(&parsed[0], "label"), Some("Say \"hi\" \\ bye"));
    }
}

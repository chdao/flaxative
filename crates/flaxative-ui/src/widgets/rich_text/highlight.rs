//! Code-block syntax highlighting (Text chat 9, textchat spec §10).
//!
//! [`highlight`] turns a fenced block's language and source into coloured byte ranges, the
//! way the original's `useArboriumHighlightedHtml` does
//! (`fork:fluxer_app/src/features/code_highlighting/utils/ArboriumHighlighting.ts`): the
//! fence's first word, lower-cased, through the original's alias map; `auto`, `text` and
//! unknown languages stay plain; sources of [`MAX_CODE_HIGHLIGHT_SOURCE_LENGTH`] UTF-16 units
//! or more stay plain; Markdown blocks get the fork's inline-Markdown tags on top
//! (`MarkdownInlineHighlight.ts`, [`markdown_inline`]).
//!
//! The tokens are classified with the original's vocabulary: [`TokenClass`] is one variant
//! per arborium tag (`<a-k>`, `<a-s>`, …), and [`TokenClass::style`] is what the original's
//! `ArboriumThemeBridge.css` draws for it in the dark theme, read from arborium's
//! `github-dark.css` (vendored next to this file, `@arborium/arborium@2.18.2`).
//!
//! The grammars are Sublime syntaxes run by `syntect`, the plan's fallback for `arborium`:
//! the tree-sitter grammars of the ~30 languages add ~45 MB to a release binary, over the
//! plan's 15 MB limit (`README.md`, "Code highlighting"). Syntect's TextMate scopes are mapped
//! to the arborium classes ([`class_for_scopes`]). The ten languages of the plan's list that
//! syntect's default syntaxes lack (Dockerfile, INI, Kotlin, Nix, PowerShell, Swift, TOML,
//! TSX, TypeScript, Zig) are Sublime syntaxes vendored in `assets/syntaxes/` (Daily use 10,
//! #293), which `build.rs` links with the defaults into one dump ([`SYNTAX_SET`]).
//!
//! [`code_block`](super::code_block) calls [`highlight_cached`], which keeps the result for a
//! block's (language, source), so each block is highlighted once, not once per frame. In the
//! running app ([`in_background`], #539) a block the cache does not have yet is drawn plain
//! while a worker thread highlights it (the first block of a language also compiles its
//! grammar: ~150 ms for TypeScript), and the app draws again when the tokens are in;
//! elsewhere (tests, screenshots) it is highlighted where it is drawn.

mod markdown_inline;

use std::collections::HashSet;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::mpsc;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use iced::Color;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

/// `MAX_CODE_HIGHLIGHT_SOURCE_LENGTH` (`fork:packages/constants/src/LimitConstants.ts:56`):
/// a source this long or longer, in UTF-16 code units, is not highlighted.
pub const MAX_CODE_HIGHLIGHT_SOURCE_LENGTH: usize = 50_000;
/// `MAX_CODE_HIGHLIGHT_OUTPUT_LENGTH` (`LimitConstants.ts:57`): highlighting whose HTML
/// would be longer than this is dropped.
const MAX_CODE_HIGHLIGHT_OUTPUT_LENGTH: usize = 200_000;
/// `MAX_HIGHLIGHT_LANGUAGE_LENGTH` (`ArboriumHighlighting.ts`).
const MAX_HIGHLIGHT_LANGUAGE_LENGTH: usize = 128;
/// `AUTO_DETECT_LANGUAGE_CODE`: the original guesses the language; this stays plain.
const AUTO_DETECT_LANGUAGE: &str = "auto";
/// `PLAIN_TEXT_LANGUAGE`.
const PLAIN_TEXT_LANGUAGE: &str = "text";
/// The canonical name of Markdown, which gets the inline tags.
const MARKDOWN: &str = "markdown";

/// The highlighted ranges of a source: byte ranges with their class.
pub type Tokens = Vec<(Range<usize>, TokenClass)>;

/// Highlights `source` as `language` (a fence's info string). `None` when the block stays
/// plain: no or an unknown language, `auto`, plain text, an empty source, or a source of
/// [`MAX_CODE_HIGHLIGHT_SOURCE_LENGTH`] UTF-16 units or more.
///
/// The grammar's tokens come first: sorted, not overlapping, on char boundaries, text the
/// grammar leaves unclassified absent. A Markdown block then has its inline tokens, sorted
/// by start with an enclosing token before the ones inside it: they are drawn over the
/// grammar's, as the original nests its inline tags inside the grammar's.
#[must_use]
pub fn highlight(language: &str, source: &str) -> Option<Tokens> {
    if source.is_empty() || utf16_len(source) >= MAX_CODE_HIGHLIGHT_SOURCE_LENGTH {
        return None;
    }
    let canonical = resolve_language(language)?;
    let syntax_set = &*SYNTAX_SET;
    let syntax = syntax_for(syntax_set, canonical)?;
    let mut tokens = grammar_tokens(syntax_set, syntax, source)?;
    if canonical == MARKDOWN {
        let inline = markdown_inline::inline_spans(source);
        // `addMarkdownInlineHighlights` keeps the grammar's HTML when the tagged one would
        // be over the output limit.
        let tags: usize = inline.iter().map(|span| tag_cost(span.class)).sum();
        if html_len(source, &tokens) + tags <= MAX_CODE_HIGHLIGHT_OUTPUT_LENGTH {
            tokens.extend(
                inline
                    .into_iter()
                    .map(|span| (span.start..span.end, span.class)),
            );
        }
    }
    if html_len(source, &tokens) > MAX_CODE_HIGHLIGHT_OUTPUT_LENGTH {
        return None;
    }
    Some(tokens)
}

/// The canonical language a fence's info string highlights as, when this build has it
/// (`resolveHighlightLanguage`): its first word, lower-cased, through the original's alias
/// map. `None` for `auto`, plain text and languages without a grammar here.
#[must_use]
pub fn resolve_language(language: &str) -> Option<&'static str> {
    let token = language.split_whitespace().next()?.to_lowercase();
    if utf16_len(&token) > MAX_HIGHLIGHT_LANGUAGE_LENGTH || token == AUTO_DETECT_LANGUAGE {
        return None;
    }
    let candidate = LANGUAGE_ALIAS_MAP
        .iter()
        .find(|(alias, _)| *alias == token)
        .map_or(token.as_str(), |(_, canonical)| *canonical);
    if candidate == PLAIN_TEXT_LANGUAGE {
        return None;
    }
    SUPPORTED
        .iter()
        .find(|(canonical, _)| *canonical == candidate)
        .map(|(canonical, _)| *canonical)
}

/// [`highlight`], remembered per (language, source): a block is highlighted the first time
/// it is drawn, not on every frame. At most [`CACHE_ENTRIES`] results and
/// [`CACHE_BYTES`] of source are kept, the least recently used dropped first (the
/// original's `MAX_CACHE_ENTRIES` and `MAX_CACHE_BYTES`).
#[must_use]
pub fn highlight_cached(language: &str, source: &str) -> Option<Arc<Tokens>> {
    if source.is_empty() || language.trim().is_empty() {
        return None;
    }
    let key = (language.to_owned(), source.to_owned());
    if let Some(hit) = CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return hit;
    }
    if let Some(jobs) = WORKER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|worker| worker.jobs.clone())
    {
        // In the background: plain until the worker is done, then drawn again.
        let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
        if pending.insert(key.clone()) && jobs.send(key.clone()).is_err() {
            pending.remove(&key);
        } else {
            return None;
        }
    }
    let result = highlight(language, source).map(Arc::new);
    CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, result.clone());
    result
}

/// The worker that highlights in the background ([`in_background`]).
struct Worker {
    jobs: mpsc::Sender<CacheKey>,
}

static WORKER: LazyLock<Mutex<Option<Worker>>> = LazyLock::new(Mutex::default);
/// The blocks the worker has been given and not finished.
static PENDING: LazyLock<Mutex<HashSet<CacheKey>>> = LazyLock::new(Mutex::default);

/// From now on, [`highlight_cached`] highlights what its cache does not have on a worker
/// thread and returns `None` meanwhile (the block is drawn plain); `done` runs after each
/// result is in the cache, so the app draws again (#539). A second call replaces `done`.
/// Whether the worker runs: `false` when its thread could not be started, and highlighting
/// stays where the blocks are drawn.
pub fn in_background(done: impl Fn() + Send + 'static) -> bool {
    let (jobs, queue) = mpsc::channel::<CacheKey>();
    let spawned = std::thread::Builder::new()
        .name("code-highlight".to_owned())
        .spawn(move || {
            for key in queue {
                let result = highlight(&key.0, &key.1).map(Arc::new);
                CACHE
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(key.clone(), result);
                PENDING
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&key);
                done();
            }
        });
    if spawned.is_err() {
        return false;
    }
    // The previous worker's queue closes with its sender; it ends after its current job.
    *WORKER.lock().unwrap_or_else(PoisonError::into_inner) = Some(Worker { jobs });
    true
}

/// How many highlight results [`highlight_cached`] keeps.
const CACHE_ENTRIES: usize = 128;
/// How much source [`highlight_cached`] keeps, in bytes.
const CACHE_BYTES: usize = 4 * 1024 * 1024;

type CacheKey = (String, String);

/// The results of [`highlight_cached`], least recently used first in `order`.
#[derive(Default)]
struct Cache {
    results: HashMap<CacheKey, Option<Arc<Tokens>>>,
    order: VecDeque<CacheKey>,
    bytes: usize,
}

impl Cache {
    fn get(&mut self, key: &CacheKey) -> Option<Option<Arc<Tokens>>> {
        let hit = self.results.get(key)?.clone();
        if let Some(at) = self.order.iter().position(|k| k == key)
            && let Some(key) = self.order.remove(at)
        {
            self.order.push_back(key);
        }
        Some(hit)
    }

    fn insert(&mut self, key: CacheKey, result: Option<Arc<Tokens>>) {
        let size = key.0.len() + key.1.len();
        if size > CACHE_BYTES || self.results.contains_key(&key) {
            return;
        }
        while self.results.len() >= CACHE_ENTRIES || self.bytes + size > CACHE_BYTES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.bytes -= oldest.0.len() + oldest.1.len();
            self.results.remove(&oldest);
        }
        self.bytes += size;
        self.order.push_back(key.clone());
        self.results.insert(key, result);
    }
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

/// The syntax dump `build.rs` writes: syntect's default syntaxes and the grammars vendored in
/// `assets/syntaxes/`, linked together.
static SYNTAX_DUMP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/syntaxes.packdump"));

/// The syntaxes, read from [`SYNTAX_DUMP`] on first use (timed in the README, "Code
/// highlighting"). The build wrote the dump; should it still not load, every block stays plain
/// rather than the app panicking (falling back to syntect's own defaults would put a second
/// copy of them in the binary).
static SYNTAX_SET: LazyLock<SyntaxSet> =
    LazyLock::new(|| syntect::dumps::from_uncompressed_data(SYNTAX_DUMP).unwrap_or_default());

/// The languages of the plan's list, by canonical (arborium) name, with the syntect syntax
/// for each: syntect's defaults, then the ten vendored in `assets/syntaxes/` (Daily use 10).
const SUPPORTED: [(&str, &str); 30] = [
    ("bash", "Bourne Again Shell (bash)"),
    ("c", "C"),
    ("cpp", "C++"),
    ("c-sharp", "C#"),
    ("css", "CSS"),
    ("diff", "Diff"),
    ("go", "Go"),
    ("html", "HTML"),
    ("java", "Java"),
    ("javascript", "JavaScript"),
    ("json", "JSON"),
    ("lua", "Lua"),
    (MARKDOWN, "Markdown"),
    ("php", "PHP"),
    ("python", "Python"),
    ("ruby", "Ruby"),
    ("rust", "Rust"),
    ("sql", "SQL"),
    ("xml", "XML"),
    ("yaml", "YAML"),
    ("dockerfile", "Dockerfile"),
    ("ini", "INI"),
    ("kotlin", "Kotlin"),
    ("nix", "Nix"),
    ("powershell", "PowerShell"),
    ("swift", "Swift"),
    ("toml", "TOML"),
    ("tsx", "TypeScriptReact"),
    ("typescript", "TypeScript"),
    ("zig", "Zig"),
];

fn syntax_for<'a>(syntax_set: &'a SyntaxSet, canonical: &str) -> Option<&'a SyntaxReference> {
    let (_, name) = SUPPORTED.iter().find(|(c, _)| *c == canonical)?;
    syntax_set.find_syntax_by_name(name)
}

/// `LANGUAGE_ALIAS_MAP` of `ArboriumHighlighting.ts:16-132`, verbatim (aliases whose language
/// this build lacks resolve to nothing in [`resolve_language`]).
const LANGUAGE_ALIAS_MAP: &[(&str, &str)] = &[
    ("adoc", "asciidoc"),
    ("ansible", "yaml"),
    ("bat", "batch"),
    ("cjs", "javascript"),
    ("cl", "commonlisp"),
    ("clj", "clojure"),
    ("cljc", "clojure"),
    ("cljs", "clojure"),
    ("cmd", "batch"),
    ("comp", "glsl"),
    ("conf", "ini"),
    ("config", "ini"),
    ("c#", "c-sharp"),
    ("cs", "c-sharp"),
    ("csharp", "c-sharp"),
    ("c++", "cpp"),
    ("cc", "cpp"),
    ("cfg", "ini"),
    ("cts", "typescript"),
    ("cxx", "cpp"),
    ("diff", "diff"),
    ("docker", "dockerfile"),
    ("dts", "devicetree"),
    ("dtsi", "devicetree"),
    ("ecmascript", "javascript"),
    ("erl", "erlang"),
    ("ex", "elixir"),
    ("exs", "elixir"),
    ("f#", "fsharp"),
    ("frag", "glsl"),
    ("fs", "fsharp"),
    ("fsi", "fsharp"),
    ("fsx", "fsharp"),
    ("gql", "graphql"),
    ("graphqls", "graphql"),
    ("h", "cpp"),
    ("hrl", "erlang"),
    ("hs", "haskell"),
    ("hh", "cpp"),
    ("htm", "html"),
    ("hpp", "cpp"),
    ("hxx", "cpp"),
    ("j2", "jinja2"),
    ("jinja", "jinja2"),
    ("js", "javascript"),
    ("json5", "json"),
    ("jsonc", "json"),
    ("jl", "julia"),
    ("jsx", "tsx"),
    ("kt", "kotlin"),
    ("kts", "kotlin"),
    ("ksh", "bash"),
    ("lisp", "commonlisp"),
    ("log", "text"),
    ("md", "markdown"),
    ("mdown", "markdown"),
    ("mjs", "javascript"),
    ("mkdn", "markdown"),
    ("ml", "ocaml"),
    ("mli", "ocaml"),
    ("mm", "objc"),
    ("mts", "typescript"),
    ("nasm", "x86asm"),
    ("node", "javascript"),
    ("obj-c", "objc"),
    ("objective-c", "objc"),
    ("patch", "diff"),
    ("pbtxt", "textproto"),
    ("pgsql", "sql"),
    ("plain", "text"),
    ("plaintext", "text"),
    ("pl", "perl"),
    ("plist", "xml"),
    ("pm", "perl"),
    ("postgres", "sql"),
    ("postgresql", "sql"),
    ("proto", "textproto"),
    ("protobuf", "textproto"),
    ("ps", "postscript"),
    ("ps1", "powershell"),
    ("psd1", "powershell"),
    ("psm1", "powershell"),
    ("psql", "sql"),
    ("pwsh", "powershell"),
    ("py", "python"),
    ("py3", "python"),
    ("python3", "python"),
    ("rb", "ruby"),
    ("res", "rescript"),
    ("resi", "rescript"),
    ("rq", "sparql"),
    ("rs", "rust"),
    ("scm", "scheme"),
    ("sh", "bash"),
    ("shell", "bash"),
    ("shellscript", "bash"),
    ("ss", "scheme"),
    ("svg", "xml"),
    ("sv", "verilog"),
    ("svh", "verilog"),
    ("terraform", "hcl"),
    ("tf", "hcl"),
    ("tfvars", "hcl"),
    ("tla", "tlaplus"),
    ("ts", "typescript"),
    ("txt", "text"),
    ("typ", "typst"),
    ("vbnet", "vb"),
    ("vhd", "vhdl"),
    ("viml", "vim"),
    ("vimscript", "vim"),
    ("vert", "glsl"),
    ("xhtml", "html"),
    ("yml", "yaml"),
    ("zshell", "zsh"),
];

// ---------------------------------------------------------------------------------------
// Grammar tokens
// ---------------------------------------------------------------------------------------

/// Runs the grammar over `source` and classifies each run of text by its scope stack.
/// `None` when the grammar fails (the original then shows the code plain).
fn grammar_tokens(
    syntax_set: &SyntaxSet,
    syntax: &SyntaxReference,
    source: &str,
) -> Option<Tokens> {
    let rules = &*SCOPE_RULES;
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut tokens: Tokens = Vec::new();
    let mut push = |mut range: Range<usize>, stack: &ScopeStack| {
        // Line breaks belong to no token (a line comment's scope runs past its end).
        let text = &source[range.clone()];
        range.end -= text.len() - text.trim_end_matches(['\n', '\r']).len();
        if range.is_empty() {
            return;
        }
        let text = &source[range.clone()];
        let Some(class) = class_for_scopes(rules, stack.as_slice(), text) else {
            return;
        };
        match tokens.last_mut() {
            Some((last, last_class)) if last.end == range.start && *last_class == class => {
                last.end = range.end;
            }
            _ => tokens.push((range, class)),
        }
    };
    let mut line_start = 0;
    for line in LinesWithEndings::from(source) {
        let ops = state.parse_line(line, syntax_set).ok()?;
        let mut at = 0;
        for (index, op) in ops {
            let index = floor_boundary(line, index);
            if index > at {
                push(line_start + at..line_start + index, &stack);
                at = index;
            }
            stack.apply(&op).ok()?;
        }
        if line.len() > at {
            push(line_start + at..line_start + line.len(), &stack);
        }
        line_start += line.len();
    }
    Some(tokens)
}

fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// What a scope (a prefix of the scopes it matches) means for the class of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// The run has this class.
    Class(TokenClass),
    /// `storage.type`: a keyword (`let`, `fn`, `def`) or a built-in type (`int`, `i32`),
    /// which Sublime syntaxes do not tell apart and tree-sitter does.
    StorageType,
    /// Look at the enclosing scope instead (`punctuation.definition.string` inside a
    /// string). Also Markdown's inline scopes (`markup.bold`, …): in a Markdown block the
    /// fork's inline highlighting draws those, as in the original, whose grammar has none.
    Enclosing,
}

/// TextMate scope prefixes and what they mean, most specific first. Scopes no prefix
/// matches (`meta.*`, `source.*`) are skipped like [`Rule::Enclosing`].
const SCOPE_RULE_TABLE: &[(&str, Rule)] = &[
    ("punctuation.definition.string", Rule::Enclosing),
    ("punctuation.definition.comment", Rule::Enclosing),
    ("punctuation.definition.heading", Rule::Enclosing),
    ("punctuation.definition.annotation", Rule::Enclosing),
    ("punctuation.definition.bold", Rule::Enclosing),
    ("punctuation.definition.italic", Rule::Enclosing),
    ("punctuation.definition.raw.begin", Rule::Enclosing),
    ("punctuation.definition.raw.end", Rule::Enclosing),
    ("punctuation.definition.link", Rule::Enclosing),
    ("punctuation.definition.metadata", Rule::Enclosing),
    ("punctuation.definition.strikethrough", Rule::Enclosing),
    ("punctuation.definition.raw.code-fence", Rule::Enclosing),
    (
        "punctuation.definition.list_item",
        Rule::Class(TokenClass::PunctuationSpecial),
    ),
    (
        "punctuation.definition.generic",
        Rule::Class(TokenClass::PunctuationBracket),
    ),
    (
        "punctuation.definition.tag",
        Rule::Class(TokenClass::TagDelimiter),
    ),
    (
        "punctuation.definition.variable",
        Rule::Class(TokenClass::PunctuationSpecial),
    ),
    (
        "punctuation.section.embedded",
        Rule::Class(TokenClass::PunctuationSpecial),
    ),
    (
        "punctuation.section",
        Rule::Class(TokenClass::PunctuationBracket),
    ),
    (
        "punctuation.separator",
        Rule::Class(TokenClass::PunctuationDelimiter),
    ),
    (
        "punctuation.terminator",
        Rule::Class(TokenClass::PunctuationDelimiter),
    ),
    (
        "punctuation.accessor",
        Rule::Class(TokenClass::PunctuationDelimiter),
    ),
    ("punctuation", Rule::Class(TokenClass::Punctuation)),
    (
        "comment.block.documentation",
        Rule::Class(TokenClass::CommentDocumentation),
    ),
    (
        "comment.line.documentation",
        Rule::Class(TokenClass::CommentDocumentation),
    ),
    ("comment", Rule::Class(TokenClass::Comment)),
    ("string.regexp", Rule::Class(TokenClass::StringRegexp)),
    ("string", Rule::Class(TokenClass::String)),
    (
        "constant.character.escape",
        Rule::Class(TokenClass::StringEscape),
    ),
    ("constant.character", Rule::Class(TokenClass::Character)),
    ("constant.numeric", Rule::Class(TokenClass::Number)),
    (
        "constant.language",
        Rule::Class(TokenClass::ConstantBuiltin),
    ),
    (
        "constant.other.placeholder",
        Rule::Class(TokenClass::StringSpecial),
    ),
    ("constant.other.language-name", Rule::Enclosing),
    ("constant", Rule::Class(TokenClass::Constant)),
    (
        "keyword.operator.word",
        Rule::Class(TokenClass::KeywordOperator),
    ),
    ("keyword.operator", Rule::Class(TokenClass::Operator)),
    (
        "keyword.control.import",
        Rule::Class(TokenClass::KeywordImport),
    ),
    (
        "keyword.control.conditional",
        Rule::Class(TokenClass::KeywordConditional),
    ),
    (
        "keyword.control.exception",
        Rule::Class(TokenClass::KeywordException),
    ),
    (
        "keyword.control.return",
        Rule::Class(TokenClass::KeywordReturn),
    ),
    (
        "keyword.control.flow.return",
        Rule::Class(TokenClass::KeywordReturn),
    ),
    (
        "keyword.control.loop",
        Rule::Class(TokenClass::KeywordRepeat),
    ),
    (
        "keyword.declaration.function",
        Rule::Class(TokenClass::KeywordFunction),
    ),
    (
        "keyword.other.import",
        Rule::Class(TokenClass::KeywordImport),
    ),
    ("keyword", Rule::Class(TokenClass::Keyword)),
    (
        "storage.type.function",
        Rule::Class(TokenClass::KeywordFunction),
    ),
    ("storage.type", Rule::StorageType),
    ("storage.modifier", Rule::Class(TokenClass::KeywordModifier)),
    ("storage", Rule::Class(TokenClass::Keyword)),
    ("entity.name.function", Rule::Class(TokenClass::Function)),
    ("entity.name.macro", Rule::Class(TokenClass::Macro)),
    // A TOML key is a property in tree-sitter-toml (`(bare_key) @property`).
    ("entity.name.tag.toml", Rule::Class(TokenClass::Property)),
    ("entity.name.tag", Rule::Class(TokenClass::Tag)),
    ("entity.name.namespace", Rule::Class(TokenClass::Namespace)),
    ("entity.name.module", Rule::Class(TokenClass::Namespace)),
    ("entity.name.label", Rule::Class(TokenClass::Label)),
    ("entity.name.constant", Rule::Class(TokenClass::Constant)),
    // An INI section name is a type in tree-sitter-ini (`(section_name (text) @type)`);
    // Markdown's headings keep their `markup.heading` title.
    ("entity.name.section.ini", Rule::Class(TokenClass::Type)),
    ("entity.name.section", Rule::Enclosing),
    ("entity.name", Rule::Class(TokenClass::Type)),
    (
        "entity.other.attribute-name",
        Rule::Class(TokenClass::Attribute),
    ),
    (
        "entity.other.inherited-class",
        Rule::Class(TokenClass::Type),
    ),
    ("support.function", Rule::Class(TokenClass::FunctionBuiltin)),
    ("support.macro", Rule::Class(TokenClass::Macro)),
    (
        "support.type.property-name",
        Rule::Class(TokenClass::Property),
    ),
    ("support.type", Rule::Class(TokenClass::TypeBuiltin)),
    ("support.class", Rule::Class(TokenClass::Type)),
    ("support.constant", Rule::Class(TokenClass::ConstantBuiltin)),
    ("support.variable", Rule::Class(TokenClass::VariableBuiltin)),
    (
        "variable.parameter",
        Rule::Class(TokenClass::VariableParameter),
    ),
    (
        "variable.language",
        Rule::Class(TokenClass::VariableBuiltin),
    ),
    ("variable.function", Rule::Class(TokenClass::FunctionCall)),
    ("variable.annotation", Rule::Class(TokenClass::Attribute)),
    (
        "variable.other.member",
        Rule::Class(TokenClass::VariableMember),
    ),
    ("variable.other.property", Rule::Class(TokenClass::Property)),
    ("variable", Rule::Class(TokenClass::Variable)),
    ("meta.annotation", Rule::Class(TokenClass::Attribute)),
    ("meta.mapping.key", Rule::Class(TokenClass::Property)),
    ("markup.heading", Rule::Class(TokenClass::TextTitle)),
    ("markup.bold", Rule::Enclosing),
    ("markup.italic", Rule::Enclosing),
    ("markup.strikethrough", Rule::Enclosing),
    ("markup.underline.link", Rule::Enclosing),
    ("markup.raw.inline", Rule::Enclosing),
    ("markup.raw", Rule::Enclosing),
    ("markup.inserted", Rule::Class(TokenClass::DiffAddition)),
    ("markup.deleted", Rule::Class(TokenClass::DiffDeletion)),
    ("invalid", Rule::Class(TokenClass::Error)),
];

static SCOPE_RULES: LazyLock<Vec<(Scope, Rule)>> = LazyLock::new(|| {
    SCOPE_RULE_TABLE
        .iter()
        .filter_map(|(prefix, rule)| Scope::new(prefix).ok().map(|scope| (scope, *rule)))
        .collect()
});

/// `storage.type` words that are keywords in tree-sitter's grammars, not types.
const STORAGE_KEYWORDS: [&str; 30] = [
    "let",
    "mut",
    "fn",
    "struct",
    "enum",
    "impl",
    "trait",
    "type",
    "mod",
    "const",
    "static",
    "union",
    "class",
    "interface",
    "var",
    "function",
    "def",
    "lambda",
    "async",
    "await",
    "extern",
    "crate",
    "dyn",
    "where",
    "typedef",
    "namespace",
    "package",
    "module",
    "func",
    "local",
];

/// The class of a run of `text` under `scopes` (outermost first): the innermost scope a
/// rule gives a class decides.
fn class_for_scopes(rules: &[(Scope, Rule)], scopes: &[Scope], text: &str) -> Option<TokenClass> {
    for scope in scopes.iter().rev() {
        let Some((_, rule)) = rules.iter().find(|(prefix, _)| prefix.is_prefix_of(*scope)) else {
            continue;
        };
        match rule {
            Rule::Class(class) => return Some(*class),
            Rule::StorageType => {
                let word = text.trim();
                return Some(if STORAGE_KEYWORDS.contains(&word) {
                    TokenClass::Keyword
                } else {
                    TokenClass::TypeBuiltin
                });
            }
            Rule::Enclosing => {}
        }
    }
    None
}

// ---------------------------------------------------------------------------------------
// Limits
// ---------------------------------------------------------------------------------------

/// The length of `text` in UTF-16 code units, as JavaScript's `String.length`.
fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// How long the original's HTML for these tokens would be, in UTF-16 units: the escaped
/// source plus `<a-x>…</a-x>` around each token.
fn html_len(source: &str, tokens: &Tokens) -> usize {
    let escaped: usize = source
        .chars()
        .map(|c| match c {
            '<' | '>' => 4,
            '&' => 5,
            '"' | '\'' => 5,
            c => c.len_utf16(),
        })
        .sum();
    escaped
        + tokens
            .iter()
            .map(|(_, class)| tag_cost(*class))
            .sum::<usize>()
}

/// `<a-x>` plus `</a-x>`.
fn tag_cost(class: TokenClass) -> usize {
    9 + 2 * class.tag().len()
}

// ---------------------------------------------------------------------------------------
// Token classes and their style
// ---------------------------------------------------------------------------------------

/// How a token is drawn: what `ArboriumThemeBridge.css` and `github-dark.css` give its tag.
/// `None`/`false` keep the code's own colour and font.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TokenStyle {
    /// `--arb-<tag>-dark`.
    pub color: Option<Color>,
    /// `--arb-<tag>-dark-weight: bold`.
    pub bold: bool,
    /// `--arb-<tag>-dark-style: italic`.
    pub italic: bool,
    /// `--arb-<tag>-dark-decoration: underline`.
    pub underline: bool,
    /// `--arb-<tag>-dark-decoration: line-through`.
    pub strikethrough: bool,
}

impl TokenStyle {
    /// `inner` drawn inside `self`, as CSS nests the original's tags: what `inner` sets wins,
    /// the rest is inherited; text decorations add up.
    #[must_use]
    pub fn nest(self, inner: Self) -> Self {
        Self {
            color: inner.color.or(self.color),
            bold: self.bold || inner.bold,
            italic: self.italic || inner.italic,
            underline: self.underline || inner.underline,
            strikethrough: self.strikethrough || inner.strikethrough,
        }
    }
}

/// `--arb-*-dark` of arborium's `github-dark.css`, the theme the original loads for its
/// dark themes (`ArboriumHighlighting.ts`, `loadArborium`), vendored verbatim.
const GITHUB_DARK_CSS: &str = include_str!("highlight/arborium-github-dark.css");

/// `--arb-*-light` of arborium's `github-light.css`, which the original's
/// `ArboriumThemeBridge.css:418-881` uses under `html.theme-light` (`ArboriumStyles.ts:4`).
/// The npm file is not in this checkout: it is written out from `arborium-theme` 2.18.2's
/// `github_light()` (the theme the npm file is generated from, `themes/github-light.toml`)
/// by the same rule that writes [`GITHUB_DARK_CSS`] from `github_dark()`, which reproduces
/// the vendored dark file byte for byte.
const GITHUB_LIGHT_CSS: &str = include_str!("highlight/arborium-github-light.css");

/// The style of each tag in the dark themes, parsed from [`GITHUB_DARK_CSS`].
static TAG_STYLES: LazyLock<HashMap<&'static str, TokenStyle>> =
    LazyLock::new(|| parse_theme_css(GITHUB_DARK_CSS, "-dark"));

/// The style of each tag in the light theme, parsed from [`GITHUB_LIGHT_CSS`].
static LIGHT_TAG_STYLES: LazyLock<HashMap<&'static str, TokenStyle>> =
    LazyLock::new(|| parse_theme_css(GITHUB_LIGHT_CSS, "-light"));

/// Reads `--arb-<tag><variant>[-weight|-style|-decoration]: <value>;` declarations.
fn parse_theme_css(css: &'static str, variant: &str) -> HashMap<&'static str, TokenStyle> {
    let mut styles: HashMap<&'static str, TokenStyle> = HashMap::new();
    for line in css.lines() {
        let Some((name, value)) = line.trim().split_once(':') else {
            continue;
        };
        let Some(rest) = name.trim().strip_prefix("--arb-") else {
            continue;
        };
        let value = value.trim().trim_end_matches(';').trim();
        let (tag, property) = match rest.split_once(variant) {
            Some((tag, property)) => (tag, property),
            None => continue,
        };
        let style = styles.entry(tag).or_default();
        match (property, value) {
            ("", value) => style.color = parse_hex(value),
            ("-weight", "bold") => style.bold = true,
            ("-style", "italic") => style.italic = true,
            ("-decoration", value) => {
                style.underline = value.contains("underline");
                style.strikethrough = value.contains("line-through");
            }
            _ => {}
        }
    }
    styles
}

/// `#rrggbb`.
fn parse_hex(value: &str) -> Option<Color> {
    let hex = value.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    let channel = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
    Some(Color::from_rgb8(channel(0)?, channel(2)?, channel(4)?))
}

macro_rules! token_classes {
    ($($(#[$doc:meta])* $variant:ident => $tag:literal,)*) => {
        /// A highlighted token's class: one per tag of arborium's HTML (`<a-k>` is
        /// [`TokenClass::Keyword`]), the vocabulary the original's CSS colours.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum TokenClass {
            $($(#[$doc])* $variant,)*
        }

        impl TokenClass {
            /// Every class.
            pub const ALL: [Self; [$(Self::$variant),*].len()] = [$(Self::$variant),*];

            /// The arborium tag: `k` for `<a-k>`.
            #[must_use]
            pub fn tag(self) -> &'static str {
                match self {
                    $(Self::$variant => $tag,)*
                }
            }

            /// The class of an arborium tag.
            #[must_use]
            pub fn from_tag(tag: &str) -> Option<Self> {
                match tag {
                    $($tag => Some(Self::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

token_classes! {
    /// `attribute`.
    Attribute => "at",
    /// `constant`; also the fork's inline-Markdown code spans.
    Constant => "co",
    /// `constant.builtin`, `boolean`.
    ConstantBuiltin => "cb",
    /// `constructor`.
    Constructor => "cr",
    /// `function.builtin`.
    FunctionBuiltin => "fb",
    /// `function`.
    Function => "f",
    /// `function.method`.
    FunctionMethod => "fm",
    /// `keyword`.
    Keyword => "k",
    /// `keyword.conditional`.
    KeywordConditional => "kc",
    /// `keyword.coroutine`.
    KeywordCoroutine => "ko",
    /// `keyword.debug`.
    KeywordDebug => "kd",
    /// `keyword.exception`.
    KeywordException => "ke",
    /// `keyword.function`.
    KeywordFunction => "kf",
    /// `keyword.import`.
    KeywordImport => "ki",
    /// `keyword.operator`.
    KeywordOperator => "kp",
    /// `keyword.repeat`.
    KeywordRepeat => "kr",
    /// `keyword.return`.
    KeywordReturn => "kt",
    /// `keyword.type`.
    KeywordType => "ky",
    /// `operator`.
    Operator => "o",
    /// `property`.
    Property => "pr",
    /// `punctuation`.
    Punctuation => "p",
    /// `punctuation.bracket`.
    PunctuationBracket => "pb",
    /// `punctuation.delimiter`.
    PunctuationDelimiter => "pd",
    /// `punctuation.special`.
    PunctuationSpecial => "ps",
    /// `string`.
    String => "s",
    /// `string.special`.
    StringSpecial => "ss",
    /// `tag`.
    Tag => "tg",
    /// `tag.delimiter`.
    TagDelimiter => "td",
    /// `tag.error`.
    TagError => "te",
    /// `type`.
    Type => "t",
    /// `type.builtin`.
    TypeBuiltin => "tb",
    /// `type.qualifier`.
    TypeQualifier => "tq",
    /// `variable`.
    Variable => "v",
    /// `variable.builtin`.
    VariableBuiltin => "vb",
    /// `variable.parameter`.
    VariableParameter => "vp",
    /// `comment`.
    Comment => "c",
    /// `comment.documentation`.
    CommentDocumentation => "cd",
    /// `macro`.
    Macro => "m",
    /// `label`.
    Label => "l",
    /// `diff.addition`.
    DiffAddition => "da",
    /// `diff.deletion`.
    DiffDeletion => "dd",
    /// `number`, `float`.
    Number => "n",
    /// `text.literal`.
    TextLiteral => "tl",
    /// `text.emphasis`; the fork's inline-Markdown emphasis.
    TextEmphasis => "em",
    /// `text.strong`; the fork's inline-Markdown strong.
    TextStrong => "st",
    /// `text.uri`; the fork's inline-Markdown URLs.
    TextUri => "tu",
    /// `text.reference`; the fork's inline-Markdown link text.
    TextReference => "tr",
    /// `string.escape`.
    StringEscape => "se",
    /// `text.title`: a Markdown heading.
    TextTitle => "tt",
    /// `text.strikethrough`; the fork's inline-Markdown strikethrough.
    TextStrikethrough => "tx",
    /// `spell`.
    Spell => "sp",
    /// `embedded`.
    Embedded => "eb",
    /// `error`.
    Error => "er",
    /// `namespace`.
    Namespace => "ns",
    /// `include`.
    Include => "in",
    /// `storageclass`.
    StorageClass => "sc",
    /// `repeat`.
    Repeat => "rp",
    /// `conditional`.
    Conditional => "cn",
    /// `exception`.
    Exception => "ex",
    /// `preproc`.
    Preproc => "pp",
    /// `character`.
    Character => "ch",
    /// `character.special`.
    CharacterSpecial => "cs",
    /// `variable.member`.
    VariableMember => "vm",
    /// `function.definition`.
    FunctionDefinition => "fd",
    /// `type.definition`.
    TypeDefinition => "tf",
    /// `function.call`.
    FunctionCall => "fc",
    /// `keyword.modifier`.
    KeywordModifier => "km",
    /// `keyword.directive`.
    KeywordDirective => "dr",
    /// `string.regexp`.
    StringRegexp => "rx",
}

impl TokenClass {
    /// How the original draws this class in the theme the view is drawn with
    /// ([`view_theme`](crate::theme::view_theme)): code blocks are built as spans, which
    /// take their colours when the view is built.
    #[must_use]
    pub fn style(self) -> TokenStyle {
        self.style_in(crate::theme::view_theme().id())
    }

    /// How the original draws this class in `theme`: `github-light` in the light theme,
    /// `github-dark` in the others (the bridge's rules are `html.theme-light` or not).
    #[must_use]
    pub fn style_in(self, theme: crate::theme::ThemeId) -> TokenStyle {
        let styles = if theme == crate::theme::ThemeId::Light {
            &LIGHT_TAG_STYLES
        } else {
            &TAG_STYLES
        };
        styles.get(self.tag()).copied().unwrap_or_default()
    }

    /// A keyword of any kind (arborium's `k` family).
    #[must_use]
    pub fn is_keyword(self) -> bool {
        matches!(
            self,
            Self::Keyword
                | Self::KeywordConditional
                | Self::KeywordCoroutine
                | Self::KeywordDebug
                | Self::KeywordException
                | Self::KeywordFunction
                | Self::KeywordImport
                | Self::KeywordOperator
                | Self::KeywordRepeat
                | Self::KeywordReturn
                | Self::KeywordType
                | Self::KeywordModifier
                | Self::KeywordDirective
                | Self::Include
                | Self::StorageClass
                | Self::Repeat
                | Self::Conditional
                | Self::Exception
                | Self::Preproc
        )
    }
}

/// The source cut into runs of one style: each token's style nested inside the tokens
/// listed before it that cover the same text (see [`highlight`]). Text no token covers is
/// a run with the default style. The runs are in order and cover the whole source; tokens
/// outside the source or off char boundaries are ignored.
#[must_use]
pub fn styled_runs(
    source: &str,
    tokens: &[(Range<usize>, TokenClass)],
) -> Vec<(Range<usize>, TokenStyle)> {
    let valid = |range: &Range<usize>| {
        range.start < range.end
            && range.end <= source.len()
            && source.is_char_boundary(range.start)
            && source.is_char_boundary(range.end)
    };
    // Tokens sorted by start, in list order among equal starts.
    let mut by_start: Vec<usize> = (0..tokens.len())
        .filter(|index| valid(&tokens[*index].0))
        .collect();
    by_start.sort_by_key(|index| tokens[*index].0.start);

    let mut bounds: Vec<usize> = Vec::with_capacity(by_start.len() * 2 + 2);
    bounds.extend([0, source.len()]);
    for index in &by_start {
        bounds.extend([tokens[*index].0.start, tokens[*index].0.end]);
    }
    bounds.sort_unstable();
    bounds.dedup();

    // The indices of the tokens covering the current run.
    let mut active: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut runs: Vec<(Range<usize>, TokenStyle)> = Vec::with_capacity(bounds.len());
    for pair in bounds.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        active.retain(|index| tokens[*index].0.end > start);
        while let Some(&index) = by_start.get(next) {
            if tokens[index].0.start > start {
                break;
            }
            active.push(index);
            next += 1;
        }
        active.sort_unstable();
        let style = active.iter().fold(TokenStyle::default(), |outer, index| {
            outer.nest(tokens[*index].1.style())
        });
        match runs.last_mut() {
            Some((last, last_style)) if *last_style == style => last.end = end,
            _ => runs.push((start..end, style)),
        }
    }
    runs
}

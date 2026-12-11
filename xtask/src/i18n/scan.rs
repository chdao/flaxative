//! A small Rust lexer, enough for the i18n commands: it finds string literals, the `msg!` and
//! `tf!` marks, calls of `set_language`, and which code is test code, without a parser
//! dependency.
//!
//! The lexer turns a file into token trees (identifiers, punctuation, string literals with
//! their value, other literals, groups in `()`, `[]` and `{}`); comments, doc comments
//! included, are dropped. [`scan`] then walks the trees:
//!
//! - **Test code** is an item after an attribute naming `test` (`#[test]`, `#[tokio::test]`,
//!   `#[cfg(test)]`, `#[cfg(any(test, feature = "fake"))]`, but not `#[cfg(not(test))]`), and the
//!   whole file after `#![cfg(test)]`. A `#[cfg(test)] mod name;` is reported in
//!   [`FileScan::test_modules`], so that the caller leaves its file out too.
//! - **Not counted**: the arguments of logging, printing, assertion and panic macros, of
//!   `.expect(…)`, of attributes, and of `macro_rules!` bodies.
//! - **Marked**: `msg!("…")`, `msg!(ctx: "…", "…")`, and the literal message of `tf!("…", …)`
//!   and `tf!(ctx: "…", "…", …)`.

/// One token tree.
#[derive(Debug, Clone)]
enum Tok {
    /// An identifier and its line.
    Ident(String, usize),
    Punct(char),
    /// A string literal (`"…"`, `r#"…"#`) and its value, escapes resolved.
    Str {
        value: String,
        line: usize,
    },
    /// Any other literal: a number, a character, a byte or C string, a lifetime.
    Lit,
    Group {
        delim: char,
        toks: Vec<Tok>,
    },
}

/// A string literal and its line (1-based).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Literal {
    pub line: usize,
    pub value: String,
}

/// A message marked with `msg!` or written in `tf!`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marked {
    pub line: usize,
    pub context: Option<String>,
    pub source: String,
}

/// What [`scan`] found in one file.
#[derive(Debug, Default)]
pub struct FileScan {
    /// Text-like string literals of non-test code outside marks, logs, asserts and attributes.
    pub literals: Vec<Literal>,
    /// Messages marked in non-test code.
    pub marked: Vec<Marked>,
    /// Lines that call `set_language`, in any code, tests included.
    pub set_language_calls: Vec<usize>,
    /// Modules declared as test code (`#[cfg(test)] mod name;`), by name.
    pub test_modules: Vec<String>,
    /// `msg!` or `tf!` forms the extractor cannot read, with their line.
    pub errors: Vec<String>,
}

/// Macros whose arguments are never shown as interface text.
const QUIET_MACROS: &[&str] = &[
    // Logging.
    "trace",
    "debug",
    "info",
    "warn",
    "error",
    "log",
    "event",
    "span",
    "trace_span",
    "debug_span",
    "info_span",
    "warn_span",
    "error_span",
    // Printing to a terminal.
    "print",
    "println",
    "eprint",
    "eprintln",
    "dbg",
    // Assertions and panics.
    "assert",
    "assert_eq",
    "assert_ne",
    "assert_matches",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    // Compile-time text.
    "include_str",
    "include_bytes",
    "env",
    "option_env",
    "stringify",
    "compile_error",
    "cfg",
];

/// Scans one file. `Err` when it does not lex (an unclosed string, comment or group).
pub fn scan(source: &str) -> Result<FileScan, String> {
    let toks = lex(source)?;
    let mut out = FileScan::default();
    walk(&toks, Mode::default(), &mut out);
    Ok(out)
}

#[derive(Clone, Copy, Default)]
struct Mode {
    test: bool,
    quiet: bool,
}

fn walk(toks: &[Tok], mode: Mode, out: &mut FileScan) {
    let mut mode = mode;
    let mut i = 0;
    while i < toks.len() {
        match &toks[i] {
            Tok::Punct('#') => {
                let inner = matches!(toks.get(i + 1), Some(Tok::Punct('!')));
                let at = if inner { i + 2 } else { i + 1 };
                if let Some(Tok::Group {
                    delim: '[',
                    toks: attr,
                }) = toks.get(at)
                {
                    if attribute_is_test(attr) {
                        if inner {
                            // `#![cfg(test)]`: the rest of the file or module is test code.
                            mode.test = true;
                            i = at + 1;
                        } else {
                            let end = item_end(toks, at + 1);
                            let item = &toks[at + 1..end];
                            if let Some(name) = out_of_line_module(item) {
                                out.test_modules.push(name);
                            }
                            walk(
                                item,
                                Mode {
                                    test: true,
                                    quiet: true,
                                },
                                out,
                            );
                            i = end;
                        }
                    } else {
                        i = at + 1;
                    }
                    continue;
                }
                i += 1;
            }
            Tok::Ident(name, ident_line) => {
                let bang = matches!(toks.get(i + 1), Some(Tok::Punct('!')));
                if bang && name == "macro_rules" {
                    // `macro_rules! name { … }`
                    if let Some(Tok::Group { toks: body, .. }) = toks.get(i + 3) {
                        walk(
                            body,
                            Mode {
                                quiet: true,
                                ..mode
                            },
                            out,
                        );
                    }
                    i += 4;
                    continue;
                }
                if bang && let Some(Tok::Group { toks: args, .. }) = toks.get(i + 2) {
                    let line = first_line(args);
                    match name.as_str() {
                        "msg" => {
                            if !mode.test {
                                match message_arg(args, true) {
                                    Some((marked, _)) => out.marked.push(marked),
                                    None => out.errors.push(format!(
                                        "line {line}: `msg!` takes a string literal, with an optional `ctx: \"…\",` before it"
                                    )),
                                }
                            }
                        }
                        "tf" => {
                            if !mode.test
                                && let Some((marked, rest)) = message_arg(args, false)
                            {
                                out.marked.push(marked);
                                walk(
                                    &args[rest..],
                                    Mode {
                                        quiet: true,
                                        ..mode
                                    },
                                    out,
                                );
                            } else {
                                walk(
                                    args,
                                    Mode {
                                        quiet: true,
                                        ..mode
                                    },
                                    out,
                                );
                            }
                        }
                        quiet if QUIET_MACROS.contains(&quiet) => {
                            walk(
                                args,
                                Mode {
                                    quiet: true,
                                    ..mode
                                },
                                out,
                            );
                        }
                        _ => walk(args, mode, out),
                    }
                    i += 3;
                    continue;
                }
                if name == "set_language"
                    && matches!(toks.get(i + 1), Some(Tok::Group { delim: '(', .. }))
                    && !matches!(i.checked_sub(1).map(|p| &toks[p]), Some(Tok::Ident(k, _)) if k == "fn")
                {
                    out.set_language_calls.push(*ident_line);
                }
                if name == "expect"
                    && matches!(i.checked_sub(1).map(|p| &toks[p]), Some(Tok::Punct('.')))
                    && let Some(Tok::Group {
                        delim: '(',
                        toks: args,
                    }) = toks.get(i + 1)
                {
                    walk(
                        args,
                        Mode {
                            quiet: true,
                            ..mode
                        },
                        out,
                    );
                    i += 2;
                    continue;
                }
                i += 1;
            }
            Tok::Str { value, line } => {
                if !mode.test && !mode.quiet && text_like(value) {
                    out.literals.push(Literal {
                        line: *line,
                        value: value.clone(),
                    });
                }
                i += 1;
            }
            Tok::Group { toks: inner, .. } => {
                walk(inner, mode, out);
                i += 1;
            }
            Tok::Punct(_) | Tok::Lit => i += 1,
        }
    }
}

/// The line of the first string literal in `toks`, searching groups, or 0.
fn first_line(toks: &[Tok]) -> usize {
    for tok in toks {
        match tok {
            Tok::Str { line, .. } => return *line,
            Tok::Group { toks, .. } => {
                let line = first_line(toks);
                if line != 0 {
                    return line;
                }
            }
            _ => {}
        }
    }
    0
}

/// Whether an attribute's tokens make the next item test code: its path ends in `test`
/// (`test`, `tokio::test`), or it is a `cfg` naming `test` without `not`.
fn attribute_is_test(attr: &[Tok]) -> bool {
    let mut path_end = None;
    for (index, tok) in attr.iter().enumerate() {
        match tok {
            Tok::Ident(..) | Tok::Punct(':') => path_end = Some(index),
            _ => break,
        }
    }
    let Some(end) = path_end else {
        return false;
    };
    if matches!(&attr[end], Tok::Ident(name, _) if name == "test") {
        return true;
    }
    if matches!(&attr[0], Tok::Ident(name, _) if name == "cfg") {
        return names(&attr[1..], "test") && !names(&attr[1..], "not");
    }
    false
}

/// Whether the identifier `name` appears in `toks`, groups included.
fn names(toks: &[Tok], name: &str) -> bool {
    toks.iter().any(|tok| match tok {
        Tok::Ident(ident, _) => ident == name,
        Tok::Group { toks, .. } => names(toks, name),
        _ => false,
    })
}

/// The end (exclusive) of the item starting at `from`: after its first top-level `;` or
/// `{ … }`, further attributes before it included.
fn item_end(toks: &[Tok], from: usize) -> usize {
    let mut i = from;
    while i < toks.len() {
        match &toks[i] {
            Tok::Punct(';') | Tok::Group { delim: '{', .. } => return i + 1,
            _ => i += 1,
        }
    }
    toks.len()
}

/// `name` when `item` is `mod name;` (with attributes and a visibility before it).
fn out_of_line_module(item: &[Tok]) -> Option<String> {
    let mut i = 0;
    loop {
        match item.get(i)? {
            Tok::Punct('#') => {
                i += 1;
                if matches!(item.get(i), Some(Tok::Punct('!'))) {
                    i += 1;
                }
                i += 1;
            }
            Tok::Ident(word, _) if word == "pub" => {
                i += 1;
                if matches!(item.get(i), Some(Tok::Group { delim: '(', .. })) {
                    i += 1;
                }
            }
            Tok::Ident(word, _) if word == "mod" => {
                return match (item.get(i + 1), item.get(i + 2)) {
                    (Some(Tok::Ident(name, _)), Some(Tok::Punct(';'))) => Some(name.clone()),
                    _ => None,
                };
            }
            _ => return None,
        }
    }
}

/// The message of `msg!`'s or `tf!`'s arguments: `"…"` or `ctx: "…", "…"`, and the index of
/// the tokens after it. `whole`: nothing but an optional trailing comma may follow (`msg!`).
fn message_arg(args: &[Tok], whole: bool) -> Option<(Marked, usize)> {
    let (context, at) = match args {
        [
            Tok::Ident(ctx, _),
            Tok::Punct(':'),
            Tok::Str { value, .. },
            Tok::Punct(','),
            ..,
        ] if ctx == "ctx" => (Some(value.clone()), 4),
        _ => (None, 0),
    };
    let Some(Tok::Str { value, line }) = args.get(at) else {
        return None;
    };
    let rest = at + 1;
    if whole {
        match &args[rest..] {
            [] | [Tok::Punct(',')] => {}
            _ => return None,
        }
    } else if !matches!(args.get(rest), None | Some(Tok::Punct(','))) {
        // `tf!("a" .to_owned(), …)`: not a literal message.
        return None;
    }
    Some((
        Marked {
            line: *line,
            context,
            source: value.clone(),
        },
        rest,
    ))
}

/// Whether a string literal looks like text a person reads: two or more words, at least one
/// of them made of letters, or one capitalised word ("Cancel", "Mute."). Placeholders
/// (`{…}`) are ignored and URLs are not text. Keys (`user_id`, `content-type`), paths, MIME
/// types, environment variable names and single lower-case words are not text-like.
pub fn text_like(value: &str) -> bool {
    if value.contains("://") {
        return false;
    }
    let stripped = strip_placeholders(value);
    let tokens: Vec<&str> = stripped.split_whitespace().collect();
    match tokens.as_slice() {
        [] => false,
        [one] => capitalised_word(one),
        many => many.iter().any(|token| word(token)),
    }
}

fn strip_placeholders(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut depth = 0usize;
    for c in value.chars() {
        match c {
            '{' => {
                depth += 1;
                out.push(' ');
            }
            '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// The letters of a token without the punctuation around it, when it is a word: letters with
/// at most an apostrophe or a hyphen inside, two letters or more.
fn word_core(token: &str) -> Option<&str> {
    let core = token
        .trim_start_matches(|c: char| "\"'([<¿¡«“‘".contains(c))
        .trim_end_matches(|c: char| ".,:;!?\"')]>…»”’".contains(c));
    let letters = core.chars().filter(|c| c.is_alphabetic()).count();
    let shaped = !core.is_empty()
        && core
            .chars()
            .all(|c| c.is_alphabetic() || c == '\'' || c == '’' || c == '-')
        && core.starts_with(char::is_alphabetic)
        && core.ends_with(char::is_alphabetic);
    (shaped && letters >= 2).then_some(core)
}

fn word(token: &str) -> bool {
    word_core(token).is_some()
}

fn capitalised_word(token: &str) -> bool {
    let Some(core) = word_core(token) else {
        return false;
    };
    let mut chars = core.chars();
    chars.next().is_some_and(char::is_uppercase) && chars.all(|c| !c.is_uppercase())
}

// --- The lexer ---

struct Lexer {
    chars: Vec<char>,
    at: usize,
    line: usize,
}

fn lex(source: &str) -> Result<Vec<Tok>, String> {
    let mut lexer = Lexer {
        chars: source.chars().collect(),
        at: 0,
        line: 1,
    };
    // A stack of open groups: (delimiter, the line it opened on, its tokens).
    let mut stack: Vec<(char, usize, Vec<Tok>)> = vec![('\0', 1, Vec::new())];
    while let Some(c) = lexer.peek(0) {
        let tok = match c {
            '\n' => {
                lexer.line += 1;
                lexer.at += 1;
                continue;
            }
            c if c.is_whitespace() => {
                lexer.at += 1;
                continue;
            }
            '/' if lexer.peek(1) == Some('/') => {
                while let Some(c) = lexer.peek(0) {
                    if c == '\n' {
                        break;
                    }
                    lexer.at += 1;
                }
                continue;
            }
            '/' if lexer.peek(1) == Some('*') => {
                lexer.block_comment()?;
                continue;
            }
            '(' | '[' | '{' => {
                lexer.at += 1;
                stack.push((c, lexer.line, Vec::new()));
                continue;
            }
            ')' | ']' | '}' => {
                lexer.at += 1;
                let (open, opened, toks) = stack
                    .pop()
                    .filter(|(open, _, _)| *open != '\0')
                    .ok_or_else(|| format!("line {}: `{c}` closes nothing", lexer.line))?;
                let expected = match open {
                    '(' => ')',
                    '[' => ']',
                    _ => '}',
                };
                if c != expected {
                    return Err(format!(
                        "line {}: `{c}` closes the `{open}` of line {opened}",
                        lexer.line
                    ));
                }
                Tok::Group { delim: open, toks }
            }
            '"' => {
                let line = lexer.line;
                lexer.at += 1;
                let value = lexer.string()?;
                Tok::Str { value, line }
            }
            '\'' => lexer.quote()?,
            c if c.is_ascii_digit() => {
                while lexer
                    .peek(0)
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
                    || (lexer.peek(0) == Some('.')
                        && lexer.peek(1).is_some_and(|c| c.is_ascii_digit()))
                {
                    lexer.at += 1;
                }
                Tok::Lit
            }
            c if c.is_alphabetic() || c == '_' => lexer.word()?,
            other => {
                lexer.at += 1;
                Tok::Punct(other)
            }
        };
        stack
            .last_mut()
            .expect("the file's own level is never popped")
            .2
            .push(tok);
    }
    let (open, opened, toks) = stack.pop().expect("the file's own level");
    if open != '\0' {
        return Err(format!("line {opened}: `{open}` is never closed"));
    }
    Ok(toks)
}

impl Lexer {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek(0)?;
        self.at += 1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn block_comment(&mut self) -> Result<(), String> {
        let start = self.line;
        self.at += 2;
        let mut depth = 1;
        while depth > 0 {
            match (self.bump(), self.peek(0)) {
                (Some('/'), Some('*')) => {
                    self.at += 1;
                    depth += 1;
                }
                (Some('*'), Some('/')) => {
                    self.at += 1;
                    depth -= 1;
                }
                (Some(_), _) => {}
                (None, _) => return Err(format!("line {start}: a comment is never closed")),
            }
        }
        Ok(())
    }

    /// The rest of a `"…"` string (the opening quote read), escapes resolved.
    fn string(&mut self) -> Result<String, String> {
        let start = self.line;
        let mut value = String::new();
        loop {
            let c = self
                .bump()
                .ok_or_else(|| format!("line {start}: a string is never closed"))?;
            match c {
                '"' => return Ok(value),
                '\\' => {
                    let escaped = self
                        .bump()
                        .ok_or_else(|| format!("line {start}: a string is never closed"))?;
                    match escaped {
                        'n' => value.push('\n'),
                        'r' => value.push('\r'),
                        't' => value.push('\t'),
                        '0' => value.push('\0'),
                        '\\' | '\'' | '"' => value.push(escaped),
                        'x' => {
                            let hex: String =
                                [self.bump(), self.bump()].into_iter().flatten().collect();
                            let code = u32::from_str_radix(&hex, 16)
                                .map_err(|_| format!("line {}: a bad `\\x` escape", self.line))?;
                            value.extend(char::from_u32(code));
                        }
                        'u' => {
                            let mut hex = String::new();
                            if self.bump() != Some('{') {
                                return Err(format!("line {}: a bad `\\u` escape", self.line));
                            }
                            loop {
                                match self.bump() {
                                    Some('}') => break,
                                    Some('_') => {}
                                    Some(h) => hex.push(h),
                                    None => {
                                        return Err(format!(
                                            "line {start}: a string is never closed"
                                        ));
                                    }
                                }
                            }
                            let code = u32::from_str_radix(&hex, 16)
                                .map_err(|_| format!("line {}: a bad `\\u` escape", self.line))?;
                            value.extend(char::from_u32(code));
                        }
                        '\n' => {
                            // A line continuation: the newline and the next line's indent go.
                            while self.peek(0).is_some_and(char::is_whitespace) {
                                self.bump();
                            }
                        }
                        '\r' if self.peek(0) == Some('\n') => {
                            self.bump();
                            while self.peek(0).is_some_and(char::is_whitespace) {
                                self.bump();
                            }
                        }
                        other => {
                            return Err(format!("line {}: unknown escape `\\{other}`", self.line));
                        }
                    }
                }
                other => value.push(other),
            }
        }
    }

    /// A raw string's rest, from its `#`s (the `r` read).
    fn raw_string(&mut self) -> Result<String, String> {
        let start = self.line;
        let mut hashes = 0;
        while self.peek(0) == Some('#') {
            hashes += 1;
            self.at += 1;
        }
        if self.bump() != Some('"') {
            return Err(format!("line {start}: a bad raw string"));
        }
        let mut value = String::new();
        loop {
            let c = self
                .bump()
                .ok_or_else(|| format!("line {start}: a raw string is never closed"))?;
            if c == '"' && (0..hashes).all(|k| self.peek(k) == Some('#')) {
                self.at += hashes;
                return Ok(value);
            }
            value.push(c);
        }
    }

    /// Whether a raw string starts here (`#`s then `"`, the `r` read).
    fn raw_string_ahead(&self) -> bool {
        let mut k = 0;
        while self.peek(k) == Some('#') {
            k += 1;
        }
        self.peek(k) == Some('"')
    }

    /// A character literal or a lifetime (at `'`).
    fn quote(&mut self) -> Result<Tok, String> {
        let start = self.line;
        self.at += 1;
        if self.peek(0) == Some('\\') {
            self.at += 2;
            while let Some(c) = self.bump() {
                if c == '\'' {
                    return Ok(Tok::Lit);
                }
            }
            return Err(format!("line {start}: a character is never closed"));
        }
        if self.peek(1) == Some('\'') {
            self.at += 2;
            return Ok(Tok::Lit);
        }
        while self
            .peek(0)
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            self.at += 1;
        }
        Ok(Tok::Lit)
    }

    /// An identifier, or a literal with a prefix (`r"…"`, `b"…"`, `br#"…"#`, `c"…"`, `b'x'`).
    fn word(&mut self) -> Result<Tok, String> {
        let line = self.line;
        let c = self.peek(0).expect("a word starts here");
        match (c, self.peek(1)) {
            ('r', Some('#' | '"'))
                if {
                    self.at += 1;
                    let raw = self.raw_string_ahead();
                    self.at -= 1;
                    raw
                } =>
            {
                self.at += 1;
                let value = self.raw_string()?;
                return Ok(Tok::Str { value, line });
            }
            ('r', Some('#')) => {
                // A raw identifier: `r#type`.
                self.at += 2;
            }
            ('b' | 'c', Some('"')) => {
                self.at += 2;
                self.string()?;
                return Ok(Tok::Lit);
            }
            ('b' | 'c', Some('r'))
                if {
                    self.at += 2;
                    let raw = self.raw_string_ahead();
                    self.at -= 2;
                    raw
                } =>
            {
                self.at += 2;
                self.raw_string()?;
                return Ok(Tok::Lit);
            }
            ('b', Some('\'')) => {
                self.at += 1;
                return self.quote();
            }
            _ => {}
        }
        let start = self.at;
        while self
            .peek(0)
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            self.at += 1;
        }
        Ok(Tok::Ident(
            self.chars[start..self.at].iter().collect(),
            line,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_like_literals() {
        for text in [
            "Cancel",
            "Mute.",
            "Add a friend",
            "Welcome back, {name}!",
            "Bearer {}",
            "Don't show again",
            "Écran",
        ] {
            assert!(text_like(text), "{text:?}");
        }
        for text in [
            "",
            "cancel",
            "user_id",
            "OK",
            "Content-Type",
            "application/json; charset=utf-8",
            "https://example.com/a b",
            "{} {}",
            "FLUXER_TEXT_LEDGER",
            "x y",
            "%s %d",
            "12 34",
        ] {
            assert!(!text_like(text), "{text:?}");
        }
    }

    #[test]
    fn marks_literals_and_tests() {
        let source = r##"
//! A doc comment with "Some text here".
const A: &str = msg!("Time format");
const B: &str = msg!(ctx: "keyboard-key-name", "Delete");
/* "Commented out text" /* nested */ "Still out" */
fn f() {
    let s = "Shown to people";
    let r = r#"Raw "quoted" text"#;
    let b = b"Byte string text";
    let c = 'x';
    let l: &'static str = "Another label";
    tracing::info!("Logged text here");
    x.expect("Never shown text");
    let m = tf!("Hello {name}", name = "Arg text");
    let n = tf!(ctx: "greet", "Hi there {0}", 0 = n);
    flaxative_i18n::set_language("fr");
}
#[derive(Debug)]
#[error("An attribute text")]
struct E;
#[cfg(test)]
mod tests {
    const T: &str = msg!("Test only");
    fn g() { let s = "Test text here"; set_language("de"); }
}
#[cfg(test)]
mod more;
#[cfg(not(test))]
fn h() { let s = "Not a test"; }
"##;
        let scan = scan(source).expect("lexes");
        let values: Vec<&str> = scan.literals.iter().map(|l| l.value.as_str()).collect();
        assert_eq!(
            values,
            [
                "Shown to people",
                "Raw \"quoted\" text",
                "Another label",
                "Not a test"
            ]
        );
        let marked: Vec<(Option<&str>, &str)> = scan
            .marked
            .iter()
            .map(|m| (m.context.as_deref(), m.source.as_str()))
            .collect();
        assert_eq!(
            marked,
            [
                (None, "Time format"),
                (Some("keyboard-key-name"), "Delete"),
                (None, "Hello {name}"),
                (Some("greet"), "Hi there {0}"),
            ]
        );
        assert_eq!(scan.set_language_calls.len(), 2);
        assert_eq!(scan.test_modules, ["more"]);
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
    }

    #[test]
    fn unbalanced_files_are_errors() {
        assert!(scan("fn f() {").is_err());
        assert!(scan("let s = \"open").is_err());
        assert!(scan("/* open").is_err());
    }

    #[test]
    fn escapes_are_resolved() {
        let scan =
            scan("const A: &str = msg!(\"Line one\\nline \\\"two\\\" \\u{e9}\\\n      end\");")
                .expect("lexes");
        assert_eq!(scan.marked[0].source, "Line one\nline \"two\" éend");
    }
}

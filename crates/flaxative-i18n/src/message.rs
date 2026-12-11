//! ICU MessageFormat, as much of it as the original's catalogue uses (spec §5.3): the parser,
//! the check of a translation against its source, and the renderer.
//!
//! This file is also compiled into `build.rs` (`#[path]`), which validates every translation
//! with [`parse`] and [`check`], so it uses `std` only. The plural rules and the number
//! formatter come from the caller ([`Env`]); `format.rs` supplies ICU4X's.
//!
//! The grammar:
//! - text, with `{name}` arguments, named (`{count}`) or positional (`{0}`);
//! - `{name, number}`, the number formatted for the locale;
//! - `{name, plural, =0 {…} one {…} other {…}}`: branches `=N` (an exact value, which wins)
//!   and the CLDR categories `zero one two few many other`; `other` is required; inside a
//!   branch `#` is the number, formatted for the locale. `offset` is not supported (unused);
//! - `{name, select, a {…} other {…}}`, `other` required;
//! - numbered tags `<0>…</0>` and `<0/>`, nested freely, standing for a link or an emphasis;
//! - apostrophe quoting as ICU's default mode: `''` is one apostrophe; an apostrophe before
//!   `{`, `}` (or `#` inside a plural branch) starts quoted text, ended by the next lone
//!   apostrophe; any other apostrophe is itself (`don't`, and `L'<0>…</0>`: tags are not ICU
//!   syntax in the original, so an apostrophe does not quote them).
//!
//! A plural need not have a branch for every category of the language: a number whose
//! category has none takes `other`, as in the original (1,206 of its translations, and one of
//! its sources, leave a category out).

use std::collections::BTreeSet;
use std::fmt;

/// A value given to a message's argument.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Arg<'a> {
    /// Inserted as is, in bidi isolates when the text or the language is right to left.
    Text(&'a str),
    Int(i64),
    Float(f64),
}

/// The arguments of a message, by name; a positional argument is named `"0"`, `"1"`, …
pub type Args<'a> = [(&'static str, Arg<'a>)];

/// A rendered message with tags: text, and the parts inside a numbered tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Text(String),
    Tag(u8, Vec<Part>),
}

/// A CLDR plural category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::Zero,
        Category::One,
        Category::Two,
        Category::Few,
        Category::Many,
        Category::Other,
    ];

    /// The keyword a plural branch names it by.
    pub fn keyword(self) -> &'static str {
        match self {
            Category::Zero => "zero",
            Category::One => "one",
            Category::Two => "two",
            Category::Few => "few",
            Category::Many => "many",
            Category::Other => "other",
        }
    }

    fn from_keyword(word: &str) -> Option<Self> {
        Category::ALL.into_iter().find(|c| c.keyword() == word)
    }
}

/// Why a message, or a translation of it, is not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageError {
    /// The text does not parse: what was wrong, and the byte offset where it was found.
    Syntax { at: usize, problem: &'static str },
    /// The translation names an argument the source does not have.
    UnknownArgument(String),
    /// The translation leaves out an argument of the source.
    MissingArgument(String),
    /// The translation has a tag the source does not have.
    ExtraTag(u8),
    /// The translation leaves out a tag of the source.
    MissingTag(u8),
}

impl fmt::Display for MessageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MessageError::Syntax { at, problem } => write!(f, "byte {at}: {problem}"),
            MessageError::UnknownArgument(name) => {
                write!(f, "names `{{{name}}}`, which the source does not have")
            }
            MessageError::MissingArgument(name) => write!(f, "leaves out `{{{name}}}`"),
            MessageError::ExtraTag(n) => write!(f, "has tag <{n}>, which the source does not have"),
            MessageError::MissingTag(n) => write!(f, "leaves out tag <{n}>"),
        }
    }
}

impl std::error::Error for MessageError {}

/// A parsed message.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    nodes: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Text(String),
    /// `{name}`.
    Arg(String),
    /// `{name, number}`.
    Number(String),
    /// `#` inside a plural branch.
    Hash,
    Plural {
        arg: String,
        branches: Vec<(Key, Vec<Node>)>,
    },
    Select {
        arg: String,
        branches: Vec<(String, Vec<Node>)>,
    },
    Tag(u8, Vec<Node>),
}

#[derive(Debug, Clone, PartialEq)]
enum Key {
    Exact(f64),
    Category(Category),
}

/// Parses a message.
pub fn parse(text: &str) -> Result<Message, MessageError> {
    let mut parser = Parser { text, at: 0 };
    let nodes = parser.nodes(End::Message, false)?;
    Ok(Message { nodes })
}

/// Checks a translation against its source: the same arguments and the same tags.
pub fn check(source: &Message, translation: &Message) -> Result<(), MessageError> {
    let (source_args, translation_args) = (source.arguments(), translation.arguments());
    if let Some(name) = translation_args.difference(&source_args).next() {
        return Err(MessageError::UnknownArgument((*name).to_owned()));
    }
    if let Some(name) = source_args.difference(&translation_args).next() {
        return Err(MessageError::MissingArgument((*name).to_owned()));
    }
    let (source_tags, translation_tags) = (source.tags(), translation.tags());
    if let Some(n) = translation_tags.difference(&source_tags).next() {
        return Err(MessageError::ExtraTag(*n));
    }
    if let Some(n) = source_tags.difference(&translation_tags).next() {
        return Err(MessageError::MissingTag(*n));
    }
    Ok(())
}

impl Message {
    /// A message that is `text` itself, with no syntax: what a source that does not parse
    /// shows.
    pub fn literal(text: &str) -> Self {
        Message {
            nodes: vec![Node::Text(text.to_owned())],
        }
    }

    /// The names of the arguments it uses.
    pub fn arguments(&self) -> BTreeSet<&str> {
        let mut names = BTreeSet::new();
        walk(&self.nodes, &mut |node| match node {
            Node::Arg(name) | Node::Number(name) => {
                names.insert(name.as_str());
            }
            Node::Plural { arg, .. } | Node::Select { arg, .. } => {
                names.insert(arg.as_str());
            }
            _ => {}
        });
        names
    }

    /// The numbers of the tags it uses.
    pub fn tags(&self) -> BTreeSet<u8> {
        let mut tags = BTreeSet::new();
        walk(&self.nodes, &mut |node| {
            if let Node::Tag(n, _) = node {
                tags.insert(*n);
            }
        });
        tags
    }

    /// Renders the message with `args`.
    pub fn render(&self, args: &Args<'_>, env: &dyn Env) -> Vec<Part> {
        let mut out = Vec::new();
        render(&self.nodes, args, env, None, &mut out);
        out
    }
}

/// What rendering needs from the locale.
pub trait Env {
    /// The plural category of `n` in the language.
    fn category(&self, n: Arg<'_>) -> Category;
    /// `n` formatted for the locale (`#` and `{n, number}`).
    fn number(&self, n: f64) -> String;
    /// Whether a text argument goes in bidi isolates.
    fn isolate(&self, text: &str) -> bool;
}

/// The text of rendered parts, the tags left out and their content kept.
pub fn flatten(parts: &[Part]) -> String {
    fn push(parts: &[Part], out: &mut String) {
        for part in parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Tag(_, inner) => push(inner, out),
            }
        }
    }
    let mut out = String::new();
    push(parts, &mut out);
    out
}

/// A number as the original writes a plain `{n}`: integers without a decimal point, no
/// grouping.
pub fn plain_number(n: f64) -> String {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15 {
        // Exact: an integer below 2^53.
        #[allow(clippy::cast_possible_truncation)]
        let integer = n as i64;
        integer.to_string()
    } else {
        n.to_string()
    }
}

/// `text` between U+2068 and U+2069, with any bidi control inside it removed, as the
/// original's `isolateBidi` does.
pub fn isolate(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 6);
    out.push('\u{2068}');
    out.extend(text.chars().filter(|c| !is_bidi_control(*c)));
    out.push('\u{2069}');
    out
}

fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Whether `text` holds a right-to-left letter (Hebrew, Arabic and the scripts near them) or a
/// bidi control.
pub fn has_right_to_left(text: &str) -> bool {
    text.chars().any(|c| {
        is_bidi_control(c)
            || matches!(c,
                '\u{0590}'..='\u{08ff}'
                | '\u{fb1d}'..='\u{fdff}'
                | '\u{fe70}'..='\u{feff}'
                | '\u{10800}'..='\u{10fff}'
                | '\u{1e800}'..='\u{1efff}')
            || c == '\u{200f}'
    })
}

fn walk<'a>(nodes: &'a [Node], f: &mut impl FnMut(&'a Node)) {
    for node in nodes {
        f(node);
        match node {
            Node::Plural { branches, .. } => {
                for (_, inner) in branches {
                    walk(inner, f);
                }
            }
            Node::Select { branches, .. } => {
                for (_, inner) in branches {
                    walk(inner, f);
                }
            }
            Node::Tag(_, inner) => walk(inner, f),
            _ => {}
        }
    }
}

fn number_of(arg: Arg<'_>) -> Option<f64> {
    match arg {
        Arg::Int(n) => {
            #[allow(clippy::cast_precision_loss)]
            let n = n as f64;
            Some(n)
        }
        Arg::Float(n) => Some(n),
        Arg::Text(text) => text.trim().parse().ok(),
    }
}

fn find<'a>(args: &Args<'a>, name: &str) -> Option<Arg<'a>> {
    args.iter()
        .find(|(arg, _)| *arg == name)
        .map(|(_, value)| *value)
}

fn push_text(out: &mut Vec<Part>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Part::Text(last)) = out.last_mut() {
        last.push_str(text);
    } else {
        out.push(Part::Text(text.to_owned()));
    }
}

fn render(nodes: &[Node], args: &Args<'_>, env: &dyn Env, hash: Option<f64>, out: &mut Vec<Part>) {
    for node in nodes {
        match node {
            Node::Text(text) => push_text(out, text),
            Node::Arg(name) => match find(args, name) {
                Some(Arg::Text(text)) if env.isolate(text) => push_text(out, &isolate(text)),
                Some(Arg::Text(text)) => push_text(out, text),
                Some(Arg::Int(n)) => push_text(out, &n.to_string()),
                Some(Arg::Float(n)) => push_text(out, &plain_number(n)),
                // A message given fewer arguments than it names shows the placeholder.
                None => push_text(out, &format!("{{{name}}}")),
            },
            Node::Number(name) => match find(args, name) {
                Some(arg) => match number_of(arg) {
                    Some(n) => push_text(out, &env.number(n)),
                    None => {
                        if let Arg::Text(text) = arg {
                            push_text(out, text);
                        }
                    }
                },
                None => push_text(out, &format!("{{{name}}}")),
            },
            Node::Hash => {
                if let Some(n) = hash {
                    push_text(out, &env.number(n));
                }
            }
            Node::Plural { arg, branches } => {
                let value = find(args, arg);
                let number = value.and_then(number_of);
                let category = match (value, number) {
                    (Some(Arg::Text(_)), Some(n)) => {
                        env.category(if n.fract() == 0.0 && n.abs() < 9.0e15 {
                            #[allow(clippy::cast_possible_truncation)]
                            Arg::Int(n as i64)
                        } else {
                            Arg::Float(n)
                        })
                    }
                    (Some(value), Some(_)) => env.category(value),
                    _ => Category::Other,
                };
                let exact =
                    number.and_then(|n| branches.iter().find(|(key, _)| *key == Key::Exact(n)));
                let chosen = exact
                    .or_else(|| {
                        branches
                            .iter()
                            .find(|(key, _)| *key == Key::Category(category))
                    })
                    .or_else(|| {
                        branches
                            .iter()
                            .find(|(key, _)| *key == Key::Category(Category::Other))
                    });
                if let Some((_, inner)) = chosen {
                    render(inner, args, env, number, out);
                }
            }
            Node::Select { arg, branches } => {
                let value = match find(args, arg) {
                    Some(Arg::Text(text)) => text.to_owned(),
                    Some(Arg::Int(n)) => n.to_string(),
                    Some(Arg::Float(n)) => plain_number(n),
                    None => String::new(),
                };
                let chosen = branches
                    .iter()
                    .find(|(key, _)| *key == value)
                    .or_else(|| branches.iter().find(|(key, _)| key == "other"));
                if let Some((_, inner)) = chosen {
                    render(inner, args, env, hash, out);
                }
            }
            Node::Tag(n, inner) => {
                let mut parts = Vec::new();
                render(inner, args, env, hash, &mut parts);
                out.push(Part::Tag(*n, parts));
            }
        }
    }
}

/// Where a run of nodes ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    /// The end of the text.
    Message,
    /// The `}` that closes a branch.
    Branch,
    /// `</n>`.
    Tag(u8),
}

/// How deep branches and tags may nest: deeper is refused, so no text overflows the stack.
const MAX_DEPTH: usize = 32;

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn fail<T>(&self, problem: &'static str) -> Result<T, MessageError> {
        Err(MessageError::Syntax {
            at: self.at,
            problem,
        })
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
    }

    fn nodes(&mut self, end: End, in_plural: bool) -> Result<Vec<Node>, MessageError> {
        self.nodes_at(end, in_plural, 0)
    }

    fn nodes_at(
        &mut self,
        end: End,
        in_plural: bool,
        depth: usize,
    ) -> Result<Vec<Node>, MessageError> {
        if depth > MAX_DEPTH {
            return self.fail("nested too deep");
        }
        let mut nodes = Vec::new();
        let mut text = String::new();
        let flush = |text: &mut String, nodes: &mut Vec<Node>| {
            if !text.is_empty() {
                nodes.push(Node::Text(std::mem::take(text)));
            }
        };
        loop {
            let Some(c) = self.peek() else {
                return match end {
                    End::Message => {
                        flush(&mut text, &mut nodes);
                        Ok(nodes)
                    }
                    End::Branch => self.fail("a branch is not closed with `}`"),
                    End::Tag(_) => self.fail("a tag is not closed"),
                };
            };
            match c {
                '{' => {
                    flush(&mut text, &mut nodes);
                    self.bump();
                    nodes.push(self.argument(in_plural, depth)?);
                }
                '}' => {
                    if end == End::Branch {
                        self.bump();
                        flush(&mut text, &mut nodes);
                        return Ok(nodes);
                    }
                    return self.fail("a `}` that closes nothing");
                }
                '#' if in_plural => {
                    flush(&mut text, &mut nodes);
                    self.bump();
                    nodes.push(Node::Hash);
                }
                '\'' => {
                    self.bump();
                    self.apostrophe(in_plural, &mut text);
                }
                '<' => {
                    if let Some((n, closing, self_closing, len)) = tag_at(self.rest()) {
                        if closing {
                            if end == End::Tag(n) {
                                self.at += len;
                                flush(&mut text, &mut nodes);
                                return Ok(nodes);
                            }
                            return self.fail("a closing tag that does not match");
                        }
                        flush(&mut text, &mut nodes);
                        self.at += len;
                        if self_closing {
                            nodes.push(Node::Tag(n, Vec::new()));
                        } else {
                            let inner = self.nodes_at(End::Tag(n), in_plural, depth + 1)?;
                            nodes.push(Node::Tag(n, inner));
                        }
                    } else {
                        self.bump();
                        text.push('<');
                    }
                }
                other => {
                    self.bump();
                    text.push(other);
                }
            }
        }
    }

    /// After an apostrophe: `''`, quoted text, or the apostrophe itself.
    fn apostrophe(&mut self, in_plural: bool, text: &mut String) {
        match self.peek() {
            Some('\'') => {
                self.bump();
                text.push('\'');
            }
            Some('{' | '}') => self.quoted(text),
            Some('#') if in_plural => self.quoted(text),
            _ => text.push('\''),
        }
    }

    /// Quoted text up to the next lone apostrophe (`''` inside is one), or to the end.
    fn quoted(&mut self, text: &mut String) {
        while let Some(c) = self.bump() {
            if c == '\'' {
                if self.peek() == Some('\'') {
                    self.bump();
                    text.push('\'');
                } else {
                    return;
                }
            } else {
                text.push(c);
            }
        }
    }

    fn name(&mut self) -> Result<String, MessageError> {
        self.skip_space();
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            self.bump();
        }
        if self.at == start {
            return self.fail("an argument without a name");
        }
        let name = self.text[start..self.at].to_owned();
        self.skip_space();
        Ok(name)
    }

    /// After `{`. `in_plural`: inside a plural branch, where a select's branches keep `#`.
    fn argument(&mut self, in_plural: bool, depth: usize) -> Result<Node, MessageError> {
        let name = self.name()?;
        match self.bump() {
            Some('}') => return Ok(Node::Arg(name)),
            Some(',') => {}
            _ => return self.fail("an argument not closed with `}`"),
        }
        let kind = self.name()?;
        match kind.as_str() {
            "number" => match self.bump() {
                Some('}') => Ok(Node::Number(name)),
                _ => self.fail("a number style, which is not supported"),
            },
            "plural" => {
                self.expect_comma()?;
                let mut branches = Vec::new();
                for (key, nodes) in self.branches(true, depth)? {
                    let key = if let Some(value) = key.strip_prefix('=') {
                        match value.parse::<f64>() {
                            Ok(n) if n.is_finite() => Key::Exact(n),
                            _ => return self.fail("an exact plural value that is not a number"),
                        }
                    } else if key == "offset:" || key.starts_with("offset:") {
                        return self.fail("a plural offset, which is not supported");
                    } else {
                        match Category::from_keyword(&key) {
                            Some(category) => Key::Category(category),
                            None => return self.fail("an unknown plural category"),
                        }
                    };
                    branches.push((key, nodes));
                }
                if !branches
                    .iter()
                    .any(|(key, _)| *key == Key::Category(Category::Other))
                {
                    return self.fail("a plural without an `other` branch");
                }
                Ok(Node::Plural {
                    arg: name,
                    branches,
                })
            }
            "select" => {
                self.expect_comma()?;
                let branches = self.branches(in_plural, depth)?;
                if !branches.iter().any(|(key, _)| key == "other") {
                    return self.fail("a select without an `other` branch");
                }
                Ok(Node::Select {
                    arg: name,
                    branches,
                })
            }
            _ => self.fail("an unknown argument type"),
        }
    }

    fn expect_comma(&mut self) -> Result<(), MessageError> {
        self.skip_space();
        if self.bump() == Some(',') {
            Ok(())
        } else {
            self.fail("a `,` expected")
        }
    }

    /// `key {…} key {…} }`, after the type's comma, up to and including the closing `}`.
    fn branches(
        &mut self,
        in_plural: bool,
        depth: usize,
    ) -> Result<Vec<(String, Vec<Node>)>, MessageError> {
        let mut branches = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                Some('}') => {
                    self.bump();
                    if branches.is_empty() {
                        return self.fail("no branches");
                    }
                    return Ok(branches);
                }
                None => return self.fail("branches not closed with `}`"),
                _ => {}
            }
            let start = self.at;
            while self
                .peek()
                .is_some_and(|c| !c.is_whitespace() && c != '{' && c != '}')
            {
                self.bump();
            }
            let key = self.text[start..self.at].to_owned();
            if key.is_empty() {
                return self.fail("a branch without a key");
            }
            self.skip_space();
            if self.bump() != Some('{') {
                return self.fail("a branch key not followed by `{`");
            }
            let nodes = self.nodes_at(End::Branch, in_plural, depth + 1)?;
            branches.push((key, nodes));
        }
    }
}

/// A tag at the start of `text`: its number, whether it closes (`</n>`) or is self-closing
/// (`<n/>`), and its length in bytes.
fn tag_at(text: &str) -> Option<(u8, bool, bool, usize)> {
    let bytes = text.as_bytes();
    let mut i = 1;
    let closing = bytes.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    let digits = i;
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    if i == digits {
        return None;
    }
    let n: u8 = text[digits..i].parse().ok()?;
    let self_closing = !closing && bytes.get(i) == Some(&b'/');
    if self_closing {
        i += 1;
    }
    (bytes.get(i) == Some(&b'>')).then_some((n, closing, self_closing, i + 1))
}

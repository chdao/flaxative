//! Valve's KeyValues text (`libraryfolders.vdf`, `appmanifest_<id>.acf`; spec §8, *spikes
//! §2*): quoted or bare keys and values, `{ }` blocks, the `\\` `\"` `\n` `\t` escapes, `//`
//! comments and `[$WIN32]`-style conditionals (skipped). Keys compare without ASCII case, as
//! Steam compares them. Bounded: at most [`MAX_FILE`] bytes and [`MAX_DEPTH`] levels; any
//! text gives a [`Node`] or a [`VdfError`], never a panic.

use std::fmt;
use std::iter::Peekable;
use std::str::Chars;

/// A text longer than this (in bytes) is not parsed.
pub const MAX_FILE: usize = 1024 * 1024;

/// How deep blocks may nest.
pub const MAX_DEPTH: usize = 32;

/// A KeyValues value: a string, or a block of keyed values in file order. Its `Debug` prints
/// the shape only (a manifest holds a game's name).
#[derive(Clone, PartialEq, Eq)]
pub enum Node {
    Str(String),
    Block(Vec<(String, Node)>),
}

impl fmt::Debug for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Str(_) => f.write_str("Str(..)"),
            Self::Block(items) => write!(f, "Block({} items)", items.len()),
        }
    }
}

impl Node {
    /// The first child named `key`, without ASCII case.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Node> {
        self.items()
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
    }

    /// The string, if this is one.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(text) => Some(text),
            Self::Block(_) => None,
        }
    }

    /// The block's children, in file order (none for a string).
    #[must_use]
    pub fn items(&self) -> &[(String, Node)] {
        match self {
            Self::Block(items) => items,
            Self::Str(_) => &[],
        }
    }
}

/// Why a text is not KeyValues. It quotes nothing of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VdfError {
    #[error("the file is larger than the limit")]
    TooLarge,
    #[error("blocks nest deeper than the limit")]
    TooDeep,
    #[error("a string is not terminated")]
    Unterminated,
    #[error("a block is not closed")]
    Unclosed,
    #[error("a '}}' closes nothing")]
    StrayClose,
    #[error("a block has no key")]
    BlockWithoutKey,
    #[error("a key has no value")]
    KeyWithoutValue,
    #[error("a '/' does not start a comment")]
    StraySlash,
}

/// Parses a KeyValues text into its top-level block.
///
/// # Errors
///
/// When the text is too large, nests too deep or is not KeyValues.
pub fn parse(text: &str) -> Result<Node, VdfError> {
    if text.len() > MAX_FILE {
        return Err(VdfError::TooLarge);
    }
    let mut lexer = Lexer {
        chars: text.chars().peekable(),
    };
    block(&mut lexer, 0).map(Node::Block)
}

enum Token {
    Str(String),
    Open,
    Close,
}

struct Lexer<'a> {
    chars: Peekable<Chars<'a>>,
}

impl Lexer<'_> {
    fn next_token(&mut self) -> Result<Option<Token>, VdfError> {
        loop {
            let Some(&c) = self.chars.peek() else {
                return Ok(None);
            };
            match c {
                c if c.is_whitespace() => {
                    self.chars.next();
                }
                '/' => {
                    self.chars.next();
                    if self.chars.peek() != Some(&'/') {
                        return Err(VdfError::StraySlash);
                    }
                    for c in self.chars.by_ref() {
                        if c == '\n' {
                            break;
                        }
                    }
                }
                '[' => {
                    // A platform conditional after a value: skipped.
                    for c in self.chars.by_ref() {
                        if c == ']' {
                            break;
                        }
                    }
                }
                '{' => {
                    self.chars.next();
                    return Ok(Some(Token::Open));
                }
                '}' => {
                    self.chars.next();
                    return Ok(Some(Token::Close));
                }
                '"' => {
                    self.chars.next();
                    return self.quoted().map(|text| Some(Token::Str(text)));
                }
                _ => {
                    let mut text = String::new();
                    while let Some(&c) = self.chars.peek() {
                        if c.is_whitespace() || matches!(c, '{' | '}' | '"') {
                            break;
                        }
                        text.push(c);
                        self.chars.next();
                    }
                    return Ok(Some(Token::Str(text)));
                }
            }
        }
    }

    /// The rest of a quoted string, its opening quote read.
    fn quoted(&mut self) -> Result<String, VdfError> {
        let mut text = String::new();
        loop {
            match self.chars.next() {
                None => return Err(VdfError::Unterminated),
                Some('"') => return Ok(text),
                Some('\\') => match self.chars.next() {
                    None => return Err(VdfError::Unterminated),
                    Some('n') => text.push('\n'),
                    Some('t') => text.push('\t'),
                    Some(c @ ('\\' | '"')) => text.push(c),
                    Some(c) => {
                        text.push('\\');
                        text.push(c);
                    }
                },
                Some(c) => text.push(c),
            }
        }
    }
}

fn block(lexer: &mut Lexer<'_>, depth: usize) -> Result<Vec<(String, Node)>, VdfError> {
    let mut items = Vec::new();
    loop {
        match lexer.next_token()? {
            None if depth == 0 => return Ok(items),
            None => return Err(VdfError::Unclosed),
            Some(Token::Close) if depth > 0 => return Ok(items),
            Some(Token::Close) => return Err(VdfError::StrayClose),
            Some(Token::Open) => return Err(VdfError::BlockWithoutKey),
            Some(Token::Str(key)) => match lexer.next_token()? {
                Some(Token::Str(value)) => items.push((key, Node::Str(value))),
                Some(Token::Open) => {
                    if depth + 1 > MAX_DEPTH {
                        return Err(VdfError::TooDeep);
                    }
                    items.push((key, Node::Block(block(lexer, depth + 1)?)));
                }
                _ => return Err(VdfError::KeyWithoutValue),
            },
        }
    }
}

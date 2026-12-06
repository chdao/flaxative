//! The source guard of spec §6.2: no code of `flaxative-ui` outside `src/theme/` assumes one
//! palette. It walks `crates/flaxative-ui/src` and fails on a read of the dark token set
//! (`DARK.colors`, `Theme::DARK`) and on a colour literal (`Color::from_rgb*`,
//! `Color::from_rgba*`, `color!`, `Color { r: … }`), printing every place it found.
//!
//! A colour is a token of the theme the view is drawn with, a named constant of
//! `theme::palette` that says why it is the same in every theme, or derived from the
//! current theme (`palette::mix`, an alpha change). Comments and the `#[cfg(test)]` module at
//! the end of a file are not read. An exception is a line of [`EXCEPTIONS`] and carries its
//! reason; an exception that no longer matches fails too, so the list cannot go stale.

use std::fs;
use std::path::{Path, PathBuf};

/// `(file under src/, text the flagged line contains, why it is allowed)`.
const EXCEPTIONS: &[(&str, &str, &str)] = &[
    (
        "offscreen.rs",
        "Theme::DARK",
        "the offscreen renderer starts on the account's default theme, Dark, as iced's \
         Base::default does; set_theme changes it",
    ),
    (
        "widgets/rich_text/highlight.rs",
        "Color::from_rgb8(channel(0)?, channel(2)?, channel(4)?)",
        "parses the #rrggbb values of the vendored arborium theme table, which is data \
         read from the original's syntax theme, not a colour picked here",
    ),
];

/// What the guard looks for, and what it is.
const NEEDLES: &[(&str, &str)] = &[
    ("DARK.colors", "a read of the dark token set"),
    ("Theme::DARK", "the dark theme named outside the theme"),
    ("from_rgb", "a colour literal"),
    ("color!(", "a colour literal"),
    ("Color{r:", "a colour literal"),
];

/// Whether `code` (spaces removed) has `needle` where it means what [`NEEDLES`] says: a
/// `Color { r: … }` is a literal only when its red channel is a number (`r: fg.r * …`
/// composites two colours).
fn has(code: &str, needle: &str) -> bool {
    if needle != "Color{r:" {
        return code.contains(needle);
    }
    code.match_indices(needle).any(|(at, _)| {
        code[at + needle.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit() || c == '.')
    })
}

fn src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// `line` without its `//` comment (a `//` inside a string literal is rare enough in view
/// code; a false hit there shows up in the list and is fixed by hand) and without spaces.
fn code_of(line: &str) -> String {
    let mut code = String::new();
    let mut in_string = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => in_string = !in_string,
            '\\' if in_string => {
                code.push(c);
                if let Some(next) = chars.next() {
                    code.push(next);
                }
                continue;
            }
            '/' if !in_string && chars.peek() == Some(&'/') => break,
            _ => {}
        }
        if !c.is_whitespace() {
            code.push(c);
        }
    }
    code
}

/// `(line number, line, what)` of every flagged line of `source`. A needle split over two
/// lines by rustfmt (`DARK` at the end of one, `.colors` at the start of the next) counts.
fn hits(source: &str) -> Vec<(usize, String, &'static str)> {
    let lines: Vec<&str> = source.lines().collect();
    let mut found = Vec::new();
    let mut previous = String::new();
    for (index, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("#[cfg(test)]")
            && lines
                .get(index + 1)
                .is_some_and(|next| next.trim_start().starts_with("mod tests"))
        {
            break;
        }
        // An image handle built from pixels is not a colour.
        let code = code_of(line).replace("Handle::from_rgba", "Handle::");
        let joined = format!("{previous}{code}");
        for (needle, what) in NEEDLES {
            let here = has(&code, needle);
            let split =
                !here && has(&joined, needle) && !has(&previous, needle) && !code.is_empty();
            if here || split {
                found.push((index + 1, line.trim().to_owned(), *what));
            }
        }
        if !code.is_empty() {
            previous = code;
        }
    }
    found
}

#[test]
fn no_code_outside_the_theme_names_a_fixed_palette() {
    let root = src();
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    let theme_dir = root.join("theme");
    let mut flagged = Vec::new();
    let mut used = vec![false; EXCEPTIONS.len()];
    for path in files.iter().filter(|path| !path.starts_with(&theme_dir)) {
        let relative = path
            .strip_prefix(&root)
            .expect("under src")
            .to_string_lossy()
            .replace('\\', "/");
        let source =
            fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        for (number, line, what) in hits(&source) {
            let exception = EXCEPTIONS
                .iter()
                .position(|(file, text, _)| *file == relative && line.contains(text));
            match exception {
                Some(index) => used[index] = true,
                None => flagged.push(format!("src/{relative}:{number}: {what}: {line}")),
            }
        }
    }
    let stale: Vec<String> = EXCEPTIONS
        .iter()
        .zip(&used)
        .filter(|(_, used)| !**used)
        .map(|((file, text, _), _)| format!("src/{file}: {text}"))
        .collect();
    for line in &flagged {
        eprintln!("{line}");
    }
    assert!(
        flagged.is_empty(),
        "{} places outside src/theme/ assume a palette (listed above); use a token of the \
         theme the view is drawn with, a named constant of theme::palette, or a colour \
         derived from the theme",
        flagged.len()
    );
    assert!(stale.is_empty(), "exceptions that match nothing: {stale:?}");
}

#[test]
fn every_exception_says_why() {
    for (file, text, why) in EXCEPTIONS {
        assert!(
            why.split_whitespace().count() >= 4,
            "the exception {file}: {text} needs a reason"
        );
    }
}

#[test]
fn the_guard_sees_what_it_should() {
    let source = "\
let a = DARK.colors.text_primary;
let b = Color::from_rgb8(1, 2, 3); // a literal
// let c = Color::from_rgb(0.0, 0.0, 0.0);
let d = crate::theme::DARK
    .colors
    .background_primary;
let e = \"// not a comment\"; let f = color!(0xffffff);
let g = Theme::DARK;
let h = Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
let i = Color { a: 0.5, ..theme.colors().text_primary };
let j = Handle::from_rgba(w, h, pixels);
let k = Color {
    r: fg.r * fg.a,
#[cfg(test)]
mod tests {
    const X: Color = Color::from_rgb(1.0, 1.0, 1.0);
}
";
    let lines: Vec<usize> = hits(source).into_iter().map(|(n, _, _)| n).collect();
    assert_eq!(lines, vec![1, 2, 5, 7, 8, 9]);
}

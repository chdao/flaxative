//! Code-block syntax highlighting (Text chat 9): which language a fence names, which tokens
//! the grammar finds, the fork's inline-Markdown highlighting and the colours of each token
//! class. Ranges and classes are tested instead of pixels.

use std::ops::Range;

use flaxative_ui::widgets::rich_text::highlight::{
    MAX_CODE_HIGHLIGHT_SOURCE_LENGTH, TokenClass, highlight, highlight_cached, resolve_language,
    styled_runs,
};

type Tokens = Vec<(Range<usize>, TokenClass)>;

/// The class of the token that covers exactly `text` (its first occurrence in `source`).
fn class_of(tokens: &Tokens, source: &str, text: &str) -> Option<TokenClass> {
    let start = source.find(text).expect("the text is in the source");
    let range = start..start + text.len();
    tokens
        .iter()
        .find(|(token, _)| *token == range)
        .map(|(_, class)| *class)
}

/// Every class whose token covers the byte at `at`.
fn classes_at(tokens: &Tokens, at: usize) -> Vec<TokenClass> {
    tokens
        .iter()
        .filter(|(range, _)| range.contains(&at))
        .map(|(_, class)| *class)
        .collect()
}

#[test]
fn rust_keywords_and_strings_classified() {
    let source = "fn main() {\n    let greeting = \"hello\";\n    // a comment\n}\n";
    let tokens = highlight("rust", source).expect("rust is highlighted");

    let keyword = class_of(&tokens, source, "fn").expect("`fn` is a token");
    assert!(keyword.is_keyword(), "`fn` is {keyword:?}");
    let keyword = class_of(&tokens, source, "let").expect("`let` is a token");
    assert!(keyword.is_keyword(), "`let` is {keyword:?}");
    assert_eq!(
        class_of(&tokens, source, "\"hello\""),
        Some(TokenClass::String)
    );
    assert_eq!(
        class_of(&tokens, source, "// a comment"),
        Some(TokenClass::Comment)
    );

    // Grammar tokens are sorted, do not overlap, and stay inside the source on char
    // boundaries.
    for pair in tokens.windows(2) {
        assert!(pair[0].0.end <= pair[1].0.start, "{pair:?}");
    }
    for (range, _) in &tokens {
        assert!(range.start < range.end && range.end <= source.len());
        assert!(source.is_char_boundary(range.start) && source.is_char_boundary(range.end));
    }
}

#[test]
fn aliases_map_like_original() {
    // `LANGUAGE_ALIAS_MAP` of `ArboriumHighlighting.ts`, for languages this build has.
    for (alias, canonical) in [
        ("rs", "rust"),
        ("py", "python"),
        ("py3", "python"),
        ("python3", "python"),
        ("js", "javascript"),
        ("mjs", "javascript"),
        ("node", "javascript"),
        ("sh", "bash"),
        ("shell", "bash"),
        ("ksh", "bash"),
        ("yml", "yaml"),
        ("ansible", "yaml"),
        ("md", "markdown"),
        ("h", "cpp"),
        ("c++", "cpp"),
        ("hpp", "cpp"),
        ("cs", "c-sharp"),
        ("c#", "c-sharp"),
        ("rb", "ruby"),
        ("svg", "xml"),
        ("plist", "xml"),
        ("htm", "html"),
        ("xhtml", "html"),
        ("patch", "diff"),
        ("postgres", "sql"),
        ("jsonc", "json"),
        // Canonical names map to themselves.
        ("rust", "rust"),
        ("c-sharp", "c-sharp"),
        ("go", "go"),
        ("lua", "lua"),
        ("php", "php"),
        ("java", "java"),
        ("css", "css"),
        ("c", "c"),
    ] {
        assert_eq!(resolve_language(alias), Some(canonical), "alias {alias}");
    }
    // In the original's map, but this build has no grammar for the language they name.
    for alias in ["clj", "hs", "ex", "tf"] {
        assert_eq!(resolve_language(alias), None, "alias {alias}");
    }
    // The first word of the fence, case-insensitive (`getLanguageToken`).
    assert_eq!(resolve_language("  Rust  ignore"), Some("rust"));
    assert_eq!(resolve_language("PY"), Some("python"));

    let source = "def f(x):\n    return 'x'\n";
    assert_eq!(highlight("py", source), highlight("python", source));
    assert!(highlight("py", source).is_some());
}

#[test]
fn unknown_language_is_plain() {
    let source = "SELECT 1;";
    for language in [
        "",
        "   ",
        "auto",
        "text",
        "txt",
        "plain",
        "plaintext",
        "log",
        "klingon",
        // In the original's map, but this build has no Clojure grammar.
        "clj",
    ] {
        assert_eq!(highlight(language, source), None, "language {language:?}");
    }
    // Longer than `MAX_HIGHLIGHT_LANGUAGE_LENGTH` (128).
    assert_eq!(highlight(&"s".repeat(129), source), None);
    // An empty source has nothing to colour.
    assert_eq!(highlight("rust", ""), None);
}

#[test]
fn oversized_source_is_plain() {
    // `source.length >= MAX_CODE_HIGHLIGHT_SOURCE_LENGTH`, in UTF-16 code units as in JS.
    let comment = |len: usize| format!("// {}", "a".repeat(len - 3));
    assert_eq!(
        highlight("rust", &comment(MAX_CODE_HIGHLIGHT_SOURCE_LENGTH)),
        None
    );
    assert!(highlight("rust", &comment(MAX_CODE_HIGHLIGHT_SOURCE_LENGTH - 1)).is_some());

    // Under the source limit but dense with tokens: the original's HTML would pass
    // `MAX_CODE_HIGHLIGHT_OUTPUT_LENGTH` (200 000), so it stays plain too.
    let dense = "let x = 1;\n".repeat(4_000);
    assert_eq!(highlight("rust", &dense), None);
    assert!(highlight("rust", &"let x = 1;\n".repeat(100)).is_some());

    // Each `é` is one UTF-16 unit but two bytes: under the limit in units.
    let accented = "é".repeat(MAX_CODE_HIGHLIGHT_SOURCE_LENGTH - 4);
    assert!(accented.len() >= MAX_CODE_HIGHLIGHT_SOURCE_LENGTH);
    assert!(highlight("rust", &format!("// {accented}")).is_some());
    // Each `😀` is two UTF-16 units: over the limit.
    let emoji = "😀".repeat(MAX_CODE_HIGHLIGHT_SOURCE_LENGTH / 2);
    assert_eq!(highlight("rust", &format!("// {emoji}")), None);
}

#[test]
fn markdown_inline_highlight() {
    let source = "# Title with *em*\n\nSome **bold** and *it* and ~~gone~~ and `code`.\n\
                  A [link](https://example.com) and https://fluxer.app here.\n\n\
                  ```rust\nlet **not** = 1;\n```\n";
    let tokens = highlight("md", source).expect("markdown is highlighted");

    assert_eq!(
        class_of(&tokens, source, "**bold**"),
        Some(TokenClass::TextStrong)
    );
    assert_eq!(
        class_of(&tokens, source, "*it*"),
        Some(TokenClass::TextEmphasis)
    );
    assert_eq!(
        class_of(&tokens, source, "~~gone~~"),
        Some(TokenClass::TextStrikethrough)
    );
    // `CODE_TAG` is `a-co`, the constant class.
    assert_eq!(
        class_of(&tokens, source, "`code`"),
        Some(TokenClass::Constant)
    );
    assert_eq!(
        class_of(&tokens, source, "link"),
        Some(TokenClass::TextReference)
    );
    assert_eq!(
        class_of(&tokens, source, "https://example.com"),
        Some(TokenClass::TextUri)
    );
    assert_eq!(
        class_of(&tokens, source, "https://fluxer.app"),
        Some(TokenClass::TextUri)
    );

    // Emphasis inside the heading nests in the heading's token.
    let em = source.find("*em*").expect("em") + 1;
    let at_em = classes_at(&tokens, em);
    assert!(at_em.contains(&TokenClass::TextTitle), "{at_em:?}");
    assert_eq!(at_em.last(), Some(&TokenClass::TextEmphasis), "{at_em:?}");

    // Nothing inside the fence is Markdown.
    let fenced = source.find("**not**").expect("fenced") + 2;
    let at_fenced = classes_at(&tokens, fenced);
    assert!(
        !at_fenced.contains(&TokenClass::TextStrong),
        "{at_fenced:?}"
    );

    // Other languages get no inline-Markdown tokens.
    let rust = highlight("rust", "// **not bold**\n").expect("rust");
    assert!(
        rust.iter()
            .all(|(_, class)| *class != TokenClass::TextStrong)
    );
}

#[test]
fn token_styles_match_the_originals_github_dark_css() {
    // `@arborium/arborium@2.18.2/dist/themes/github-dark.css`, which
    // `ArboriumThemeBridge.css` reads through `--arb-*-dark`.
    let rgb = |hex: u32| {
        iced::Color::from_rgb8(
            ((hex >> 16) & 0xff) as u8,
            ((hex >> 8) & 0xff) as u8,
            (hex & 0xff) as u8,
        )
    };
    for (class, color) in [
        (TokenClass::Keyword, 0xff7b72),
        (TokenClass::KeywordFunction, 0xff7b72),
        (TokenClass::String, 0xa5d6ff),
        (TokenClass::StringSpecial, 0xff7b72),
        (TokenClass::Comment, 0x8b949e),
        (TokenClass::Function, 0xd2a8ff),
        (TokenClass::Type, 0xffa657),
        (TokenClass::TypeBuiltin, 0xffa657),
        (TokenClass::Constant, 0x79c0ff),
        (TokenClass::ConstantBuiltin, 0x79c0ff),
        (TokenClass::Number, 0x79c0ff),
        (TokenClass::Punctuation, 0xe6edf3),
        (TokenClass::PunctuationSpecial, 0x79c0ff),
        (TokenClass::Tag, 0x7ee787),
        (TokenClass::VariableParameter, 0xffa657),
        (TokenClass::TextUri, 0x58a6ff),
        (TokenClass::TextTitle, 0xd2a8ff),
        (TokenClass::Character, 0xa5d6ff),
    ] {
        assert_eq!(class.style().color, Some(rgb(color)), "{class:?}");
    }
    // No `--arb-*-dark` colour: the code's own colour shows through.
    for class in [
        TokenClass::Constructor,
        TokenClass::DiffAddition,
        TokenClass::Namespace,
        TokenClass::TextStrong,
        TokenClass::TextEmphasis,
    ] {
        assert_eq!(class.style().color, None, "{class:?}");
    }
    assert!(TokenClass::TextStrong.style().bold);
    assert!(TokenClass::TextTitle.style().bold);
    assert!(TokenClass::TextEmphasis.style().italic);
    assert!(TokenClass::TextUri.style().underline);
    assert!(TokenClass::TextStrikethrough.style().strikethrough);
    assert!(!TokenClass::Keyword.style().bold);

    // Every class has the tag the original's CSS selects (`a-<tag>`).
    for class in TokenClass::ALL {
        assert_eq!(TokenClass::from_tag(class.tag()), Some(class));
    }
    assert_eq!(TokenClass::from_tag("k"), Some(TokenClass::Keyword));
    assert_eq!(TokenClass::from_tag("zz"), None);
}

#[test]
fn styled_runs_nest_inline_markdown_inside_the_heading() {
    let source = "# A *b* c\nplain";
    let tokens = highlight("markdown", source).expect("markdown");
    let runs = styled_runs(source, &tokens);

    // The runs cover the source, in order.
    assert_eq!(runs.first().map(|(range, _)| range.start), Some(0));
    assert_eq!(runs.last().map(|(range, _)| range.end), Some(source.len()));
    for pair in runs.windows(2) {
        assert_eq!(pair[0].0.end, pair[1].0.start);
        assert_ne!(pair[0].1, pair[1].1, "neighbouring runs of one style merge");
    }

    let style_at = |at: usize| {
        runs.iter()
            .find(|(range, _)| range.contains(&at))
            .map(|(_, style)| *style)
            .expect("a run")
    };
    // `b`: the heading's colour and weight, the emphasis's italic.
    let b = style_at(source.find('b').expect("b"));
    let title = TokenClass::TextTitle.style();
    assert_eq!(b.color, title.color);
    assert!(b.bold && b.italic);
    // `plain`: no token.
    let plain = style_at(source.find("plain").expect("plain"));
    assert_eq!(plain, Default::default());
}

#[test]
fn cached_highlight_is_the_same_result() {
    let source = "fn cached() {}\n";
    let first = highlight_cached("rust", source).expect("rust");
    let second = highlight_cached("rust", source).expect("rust");
    assert!(std::sync::Arc::ptr_eq(&first, &second));
    assert_eq!(Some(first.as_ref().clone()), highlight("rust", source));
    assert!(highlight_cached("klingon", source).is_none());
}

#[test]
fn malformed_input_never_panics() {
    for language in [
        "rust",
        "md",
        "html",
        "json",
        "bash",
        "tsx",
        "diff",
        "typescript",
        "toml",
        "kotlin",
        "nix",
        "dockerfile",
        "ini",
        "powershell",
        "swift",
        "zig",
    ] {
        for source in [
            "\u{0}",
            "\"",
            "<<<>>>&&&",
            "*_~`[](<",
            "**a *b** c*",
            "[a](b",
            "````\n```\n",
            "é😀\u{200d}🏳️‍🌈",
            "\r\n\r\n",
            "#",
        ] {
            let _ = highlight(language, source);
        }
    }
}

/// The plan's thirty languages (Text chat 9), by canonical (arborium) name: every one has a
/// grammar since Daily use 10 (#293).
const PLAN_LANGUAGES: [&str; 30] = [
    "bash",
    "c",
    "cpp",
    "c-sharp",
    "css",
    "diff",
    "dockerfile",
    "go",
    "html",
    "ini",
    "java",
    "javascript",
    "json",
    "kotlin",
    "lua",
    "markdown",
    "nix",
    "php",
    "powershell",
    "python",
    "ruby",
    "rust",
    "sql",
    "swift",
    "toml",
    "tsx",
    "typescript",
    "xml",
    "yaml",
    "zig",
];

/// `LANGUAGE_ALIAS_MAP` of `fork:fluxer_app/src/features/code_highlighting/utils/
/// ArboriumHighlighting.ts:16-132`, copied entry for entry.
const ORIGINAL_ALIAS_MAP: [(&str, &str); 115] = [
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

/// Each language Daily use 10 adds, a block of it, and a word of the block the grammar must
/// class as a keyword.
const ADDED_LANGUAGES: [(&str, &str, &str); 10] = [
    (
        "typescript",
        "interface Point { x: number }\nexport const origin: Point = { x: 0 };\n",
        "interface",
    ),
    (
        "tsx",
        "export function Hello(): JSX.Element {\n  return <div className=\"hi\">hello</div>;\n}\n",
        "return",
    ),
    (
        "toml",
        "[package]\nname = \"fluxer\"\nversion = \"0.1.0\"\n\n[dependencies]\nserde = true\n",
        "true",
    ),
    (
        "kotlin",
        "fun main() {\n    val greeting = \"hello\"\n    println(greeting)\n}\n",
        "fun",
    ),
    (
        "nix",
        "let\n  pkgs = import <nixpkgs> { };\nin\npkgs.hello\n",
        "let",
    ),
    (
        "dockerfile",
        "FROM rust:1.90 AS build\nRUN cargo build --release\n",
        "FROM",
    ),
    ("ini", "; settings\n[server]\nport = 8080\n", "server"),
    (
        "powershell",
        "function Get-Greeting {\n    if ($true) { return \"hello\" }\n}\n",
        "function",
    ),
    (
        "swift",
        "func greet(name: String) -> String {\n    return \"Hello, \\(name)\"\n}\n",
        "func",
    ),
    (
        "zig",
        "const std = @import(\"std\");\npub fn main() void {\n    return;\n}\n",
        "const",
    ),
];

#[test]
fn each_added_language_classifies_a_keyword() {
    for (language, source, keyword) in ADDED_LANGUAGES {
        assert_eq!(resolve_language(language), Some(language), "{language}");
        let tokens = highlight(language, source)
            .unwrap_or_else(|| panic!("{language} is highlighted, not plain"));
        let start = source.find(keyword).expect("the keyword is in the source");
        let classes = classes_at(&tokens, start);
        // INI has no keywords: its section name is a type, as tree-sitter-ini's
        // `(section_name (text) @type)` draws it. TOML's `true` is a built-in constant.
        let ok = if language == "ini" {
            classes == [TokenClass::Type]
        } else {
            classes
                .iter()
                .any(|class| class.is_keyword() || *class == TokenClass::ConstantBuiltin)
        };
        assert!(ok, "{language}: `{keyword}` is {classes:?}");
    }
    // Every language of the plan's list has a grammar now; none stays plain.
    for language in PLAN_LANGUAGES {
        assert_eq!(resolve_language(language), Some(language), "{language}");
    }
}

#[test]
fn alias_table_matches_original() {
    for (alias, canonical) in ORIGINAL_ALIAS_MAP {
        let expected = PLAN_LANGUAGES.contains(&canonical).then_some(canonical);
        assert_eq!(
            resolve_language(alias),
            expected,
            "alias {alias} → {canonical}"
        );
        // Case does not matter (`toLowerCase`).
        assert_eq!(
            resolve_language(&alias.to_uppercase()),
            expected,
            "alias {alias} upper-cased"
        );
    }
    for (alias, canonical) in [
        ("ts", "typescript"),
        ("cts", "typescript"),
        ("mts", "typescript"),
        ("kt", "kotlin"),
        ("kts", "kotlin"),
        ("ps1", "powershell"),
        ("psm1", "powershell"),
        ("psd1", "powershell"),
        ("pwsh", "powershell"),
        ("conf", "ini"),
        ("config", "ini"),
        ("cfg", "ini"),
        ("docker", "dockerfile"),
        ("psql", "sql"),
    ] {
        assert_eq!(resolve_language(alias), Some(canonical), "alias {alias}");
    }
    let source = "const x: number = 1;\n";
    assert_eq!(highlight("ts", source), highlight("typescript", source));
    assert!(highlight("mts", source).is_some());
}

#[test]
fn jsx_maps_to_tsx() {
    assert_eq!(resolve_language("jsx"), Some("tsx"));
    assert_eq!(resolve_language("JSX"), Some("tsx"));
    let source = "const el = <Button onClick={go}>Go</Button>;\n";
    let jsx = highlight("jsx", source).expect("jsx is highlighted");
    assert_eq!(Some(jsx.clone()), highlight("tsx", source));
    // The element's name is drawn as a tag (or a type, for a component), not left plain.
    let at = source.find("Button").expect("tag");
    assert!(
        !classes_at(&jsx, at).is_empty(),
        "`Button` has no class in {jsx:?}"
    );
    let keyword = class_of(&jsx, source, "const").expect("`const` is a token");
    assert!(keyword.is_keyword(), "`const` is {keyword:?}");
}

#[test]
fn info_string_first_token_only() {
    // `getLanguageToken`: the info string trimmed, its first white-space-separated token,
    // lower-cased.
    assert_eq!(resolve_language("ts"), Some("typescript"));
    assert_eq!(
        resolve_language("  TypeScript  title=\"a.ts\""),
        Some("typescript")
    );
    assert_eq!(resolve_language("toml\tCargo.toml"), Some("toml"));
    assert_eq!(resolve_language("KOTLIN build.gradle.kts"), Some("kotlin"));
    assert_eq!(resolve_language("nix\nflake"), Some("nix"));
    // Only the first token: a second one is never tried.
    assert_eq!(resolve_language("klingon typescript"), None);
    assert_eq!(resolve_language("text zig"), None);
    // `MAX_HIGHLIGHT_LANGUAGE_LENGTH` (128) counts UTF-16 units: 64 two-unit characters
    // are at the limit, 65 over it (both unknown, so the answer is plain either way, but
    // a 129-unit token must not reach the alias map).
    assert_eq!(resolve_language(&"😀".repeat(64)), None);
    assert_eq!(resolve_language(&format!("ts{}", "x".repeat(127))), None);
    assert_eq!(
        highlight("ts title", "let a = 1;\n"),
        highlight("typescript", "let a = 1;\n")
    );
}

#[test]
fn the_light_theme_highlights_with_github_light() {
    use flaxative_ui::theme::ThemeId;
    let rgb = |value: u32| {
        let [_, r, g, b] = value.to_be_bytes();
        iced::Color::from_rgb8(r, g, b)
    };
    // `themes/github-light.toml` of arborium-theme 2.18.2: red, purple, darkblue, comment.
    for (class, color) in [
        (TokenClass::Keyword, 0xcf222e),
        (TokenClass::Function, 0x8250df),
        (TokenClass::String, 0x0a3069),
        (TokenClass::Comment, 0x6e7781),
        (TokenClass::Type, 0x953800),
        (TokenClass::TextUri, 0x0969da),
    ] {
        assert_eq!(
            class.style_in(ThemeId::Light).color,
            Some(rgb(color)),
            "{class:?}"
        );
    }
    assert!(TokenClass::TextTitle.style_in(ThemeId::Light).bold);
    // The other themes keep github-dark (the bridge's rules are `html.theme-light` or not).
    for theme in [ThemeId::Dark, ThemeId::DarkLegacy, ThemeId::Coal] {
        assert_eq!(
            TokenClass::Keyword.style_in(theme).color,
            Some(rgb(0xff7b72))
        );
    }
}

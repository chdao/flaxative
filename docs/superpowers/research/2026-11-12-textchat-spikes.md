# Text chat spikes

Findings of the spike tasks of the text chat plan
(`docs/superpowers/plans/2026-11-12-textchat.md`), one section per spike task, cited by the
plan and later tasks as *spikes §n*. Each section says what was measured, on what, with which
commands, and what later tasks should build on. §1 (inline-flow text and emoji images) belongs
to Text chat 8, §2 (code-block syntax highlighting) to Text chat 9.

## 1. Inline-flow text and emoji images (Text chat 8, #258)

Machine: AMD Ryzen 9 9950X (16 cores / 32 threads), CachyOS, Rust 1.98.1, release profile of
the workspace. Code: `crates/fluxer-ui/src/widgets/inline_flow.rs` (the widget),
`crates/fluxer-ui/src/widgets/emoji.rs` (emoji images and the parser's emoji context),
`crates/fluxer-ui/src/widgets/rich_text/mod.rs` (which paragraphs use the flow).

### 1.1 Result: the inline flow is fast enough; no fallback

iced 0.14 has no inline images in text. `InlineFlow` lays a paragraph out itself: text runs
are cut into words (break after white space, around CJK characters, a word wider than the line
is cut where it overflows), each word is measured with iced's own `Paragraph`
(`Paragraph::with_text(..).min_bounds().width`, cosmic-text shaping), and words and fixed boxes
are placed on lines. Boxes sit on the baseline with their bottom `baseline_shift` under it
(`vertical-align: -0.4em`), a line grows to hold them, every line has the text's strut. Word
widths are kept for the paragraph's life and the placement per width (`LayoutCache`), so a
resize only re-places words. Each line's run of text is then drawn as one iced paragraph.

Measured by `spike_layout_cost` in `crates/fluxer-ui/tests/inline_flow.rs`:

```sh
cargo test --release -p fluxer-ui --test inline_flow spike -- --ignored --nocapture
```

120 messages each, the `basic` scenario's texts (`fluxer-devserver`'s `DEFAULT_CONTENTS`, which
its 120 messages of #general cycle through) as they are and with emoji appended, a CJK line
and an emoji-only (jumbo) message; widths 600 then 420 px; bundled fonts loaded. "iced
paragraph" is what `rich_text` costs today: the whole message shaped once as one paragraph.

| Messages | Flow, first layout (median / p99) | Flow, new width | iced paragraph |
| --- | --- | --- | --- |
| plain (`basic`) | 12.1 µs / 59.1 µs | 0.8 µs / 1.5 µs | 8.5 µs / 16.2 µs |
| `basic` + ` 🎉 :thumbsup: <:blob:7>` | 15.3 µs / 24.9 µs | 1.2 µs / 2.3 µs | 32.2 µs / 76.6 µs |
| CJK (one line, 25 characters, 1 emoji) | 103.9 µs / 145.9 µs | 1.6 µs / 4.2 µs | 55.7 µs / 84.6 µs |
| emoji only (`🎉 😄 👍🏽 ❤️`, jumbo) | 1.4 µs / 1.7 µs | 0.34 µs / 0.43 µs | 29.8 µs / 45.2 µs |

The 120 messages cost under 2 ms in total for the first layout (16 ms for 120 CJK lines, where
every character is a word) and about 0.2 ms after a resize. That is well inside a frame, and
the first layout happens once per message, so the plan's fallback (images only for jumbo
messages and emoji-only lines) is not needed. With emoji, the flow is even cheaper than one
iced paragraph: the system emoji font's fallback is what makes iced's shaping slow there.

### 1.2 Behaviour

- **Which paragraphs use the flow:** only those with an emoji to draw as an image, when the
  caller has images (`RenderCtx::emoji`). Everything else is drawn by iced's `rich_text`
  exactly as before, so screens without emoji are pixel for pixel unchanged.
- **RTL:** the flow places words left to right, which is wrong for Hebrew or Arabic. A
  paragraph with any right-to-left character is drawn by iced's `rich_text` (cosmic-text
  handles bidi there) with the emoji as the system font's glyphs. Proper bidi in the flow is a
  follow-up if it is ever wanted. (Done in #295: the flow orders right-to-left words itself,
  `inline_flow::reorder_bidi`.)
- **CJK:** breaks between characters, like the browser; cosmic-text shapes each character
  alone, which loses nothing for CJK (no ligatures) and is the 100 µs above.
- **Measurement vs drawing:** a line's text is drawn as one paragraph while its width was
  summed from words and spaces measured alone; kerning across a space can differ by a fraction
  of a pixel, which no test or screenshot showed.
- **Before an image loads:** a Unicode emoji is the system font's glyph in its box (the box
  has the image's size, so nothing moves when the SVG arrives); a custom emoji leaves its box
  empty.
- **Not supported:** text selection (iced's `rich_text` has none either).

### 1.3 What later tasks build on

- `fluxer_ui::widgets::emoji::{EmojiRef, EmojiImages, view, url, wanted, parser_context}`:
  reactions (Text chat 24), the composer (25) and the pickers (27) draw emoji with `view` and
  request `wanted`. `EmojiImages` carries the images, the endpoints and the animation clock.
- `fluxer_ui::widgets::inline_flow::{InlineFlow, Run, Pill}` for any other text with inline
  boxes (the composer's preview, reply previews).
- `rich_text::wanted(&nodes, &endpoints)` / `wanted_animated` list a message's emoji URLs;
  `screens::main::media::wanted` requests those of the open channel.
- `fluxer_core::media_urls::{custom_emoji, sticker, twemoji}` build the URLs.

## 2. Code-block syntax highlighting (Text chat 9, #259)

Machine: AMD Ryzen 9 9950X (16 cores / 32 threads), CachyOS, Rust 1.98.1.

### 2.1 `arborium` is over the size limit: the fallback `syntect` is used

The plan's grammar set (bash, c, cpp, c-sharp, css, diff, dockerfile, go, html, ini, java,
javascript, json, kotlin, lua, markdown, php, python, ruby, rust, sql, swift, toml, tsx,
typescript, xml, yaml, zig, powershell, nix) with `arborium` 2.18.2 (the version the original
pins for `@arborium/*`), measured on a stand-alone binary that highlights one string in each
language, built with the workspace's release profile (`codegen-units = 1`, thin LTO,
`strip = "debuginfo"`):

| Binary | Size | Cold release build |
| --- | --- | --- |
| `fn main` printing a string (baseline) | 0.43 MB | — |
| + `arborium`, 30 `lang-*` features | 46.2 MB (**+45.7 MB**) | 17 s |
| + `syntect` 5.3 (`default-syntaxes`, `parsing`, `regex-fancy`), parsing one string | 3.0 MB (**+2.6 MB**) | 15 s |

Of arborium's 45.7 MB, 41.7 MB is `.rodata`: the grammars' parse tables. Static archive sizes
per grammar: `sql` 9.8 MB, `kotlin` 5.5, `cpp` 5.5, `c-sharp` 5.1, `swift` 3.4, `ruby` 2.1,
`rust` 2.1, `tsx` 1.5, `typescript` 1.5, `bash` 1.4, `php` 1.1, `powershell` 1.0, the others
under 1 MB each. Dropping the five largest still leaves ~16 MB, so no subset of the plan's list
that keeps the common languages fits the plan's 15 MB budget. `arborium` passes `cargo deny`
(MIT OR Apache-2.0; grammars MIT/Apache/Unlicense).

So, per the plan, `fluxer-ui` uses `syntect`. Not with `default-fancy`: that feature set brings
`yaml-rust` (RUSTSEC-2024-0320, unmaintained) for loading YAML syntaxes, which nothing here
does. `syntect` itself needs `bincode` 1.3.3 for its compiled syntax dumps, flagged unmaintained
(RUSTSEC-2025-0141, no vulnerability); `deny.toml` ignores that one advisory with the reason.

### 2.2 What the fallback costs

- Languages: syntect's default syntaxes have 20 of the 30 (bash, c, cpp, c-sharp, css, diff, go,
  html, java, javascript, json, lua, markdown, php, python, ruby, rust, sql, xml, yaml).
  Dockerfile, ini, kotlin, nix, powershell, swift, toml, tsx, typescript and zig blocks stay
  plain. Adding them means loading extra `.sublime-syntax` files (follow-up #293).
- Token classes: Sublime syntaxes produce TextMate scopes, not tree-sitter captures. They are
  mapped to arborium's tags (`SCOPE_RULE_TABLE` in `widgets/rich_text/highlight.rs`), so the
  colours are still the original's (`github-dark.css` through `ArboriumThemeBridge.css`). Where
  the scopes cannot tell two captures apart the result differs from the original: Sublime marks
  both `let` and `i32` as `storage.type` (a word list picks keyword or built-in type), and
  identifiers tree-sitter calls `type` or `constructor` (`Duration` in a path) are often
  unscoped and stay in the code's colour.
- Markdown: the original adds the fork's inline tags (`MarkdownInlineHighlight.ts`) because
  arborium's Markdown grammar only covers blocks. The port runs the same way here; syntect's own
  inline Markdown scopes are ignored so the inline result is the fork's.
- Speed (release build, UI thread, once per block thanks to the cache): loading the syntax set
  11 ms on first use, a 30-line Rust block 1.5 ms, 49 000 characters of Rust 50 ms, a 47 kB
  Markdown document 124 ms. Blocks near the 50 000-unit limit are a visible hitch the first time
  they are drawn; the original highlights in a worker.

### 2.3 How it was measured

Stand-alone crates outside the workspace (one with `arborium` behind a feature, one with
`syntect`), `cargo build --release` with the profile above, `ls -l` and `size -A` on the
binaries, `find target -name 'libtree_sitter_*.a'` for the per-grammar sizes. Speed: a
throw-away test calling `highlight` in a `--release` build of `fluxer-ui` (not committed).

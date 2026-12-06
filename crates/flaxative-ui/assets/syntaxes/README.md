# Vendored code-block grammars

Sublime syntaxes for the ten languages of the original's highlighting list that syntect's
default syntaxes lack (Daily use 10, #293). `crates/flaxative-ui/build.rs` links every
`*.sublime-syntax` file of this folder with syntect's defaults into one syntax dump at build
time; `widgets::rich_text::highlight` reads that dump on first use and maps each canonical
language name to a syntax by its `name:` (`SUPPORTED`). A grammar that fails to load fails the
build.

Each file is copied unchanged from the source below except where a change is listed. The
licence texts are in `LICENSES/`. Files taken from `bat` were converted by the bat project from
the upstream `.tmLanguage` named in the row; they carry the upstream grammar's licence, and
bat's own (MIT) notice is in `LICENSES/bat.txt`.

| File | Canonical name | Source | Licence |
| --- | --- | --- | --- |
| `TypeScript.sublime-syntax` | `typescript` | [bat] `assets/syntaxes/02_Extra/TypeScript.sublime-syntax` at `v0.25.0`, converted from [Microsoft/TypeScript-Sublime-Plugin] `TypeScript.tmLanguage` at `ba45efd058df5111837e30fb9598cfc8cbd51095` | Apache-2.0, `LICENSES/TypeScript-Sublime-Plugin.txt` |
| `TypeScriptReact.sublime-syntax` | `tsx` | [bat] `assets/syntaxes/02_Extra/TypsecriptReact.sublime-syntax` (sic) at `v0.25.0`, converted from [Microsoft/TypeScript-Sublime-Plugin] `TypeScriptReact.tmLanguage` at `ba45efd…`; renamed to fix the spelling | Apache-2.0, `LICENSES/TypeScript-Sublime-Plugin.txt` |
| `TOML.sublime-syntax` | `toml` | [jasonwilliams/sublime_toml_highlighting] `TOML.sublime-syntax` at `f5a57e8bff694a4e6c52a491dae579aabc7427cf` (bat's submodule at `v0.25.0`) | MIT, `LICENSES/sublime_toml_highlighting.txt` |
| `Kotlin.sublime-syntax` | `kotlin` | [guille/sublime-kotlin] `Kotlin.sublime-syntax` at `8c44d40c94610bd2cbe8a9d6b9c33cf478e6cabb` (bat ships only a `.tmLanguage` for Kotlin, which syntect cannot read) | Unlicense, `LICENSES/sublime-kotlin.txt` |
| `Nix.sublime-syntax` | `nix` | [bat] `assets/syntaxes/02_Extra/Nix.sublime-syntax` at `v0.25.0`, converted from [wmertens/sublime-nix] `nix.tmLanguage` at `9032bd613746b9c135223fd6f26a5fa555f18946` | MIT, `LICENSES/sublime-nix.txt` |
| `Dockerfile.sublime-syntax` | `dockerfile` | [asbjornenge/Docker.tmbundle] `Syntaxes/Dockerfile.sublime-syntax` at `0f6b7bc87acf684f7b0790fd480731ffb4615b87` (bat's submodule at `v0.25.0`) | MIT, `LICENSES/Docker.tmbundle.txt` |
| `INI.sublime-syntax` | `ini` | [jwortmann/ini-syntax] `INI.sublime-syntax` at `ebfb6d3618e2b3c3ba547e3dbbe01280f548af99` (bat's INI grammar derives from a repository with no licence, so it is not used) | Apache-2.0, `LICENSES/ini-syntax.txt` |
| `PowerShell.sublime-syntax` | `powershell` | [bat] `assets/syntaxes/02_Extra/PowerShell.sublime-syntax` at `v0.25.0`, converted from [PowerShell/EditorSyntax] `PowerShellSyntax.tmLanguage` at `c0372a1d2df136ca6b3d1a9f7b85031dedf117f9`. **Changed:** line 356, the `` `u{…} `` escape, `0?\g<1>{1,5}` → `0?[0-9a-fA-F]{1,5}`: the same match without the Oniguruma subroutine call, which `fancy-regex` does not implement | MIT, `LICENSES/EditorSyntax.txt` |
| `Swift.sublime-syntax` | `swift` | [bat] `assets/syntaxes/02_Extra/Swift.sublime-syntax` at `v0.25.0`, converted from [quiqueg/Swift-Sublime-Package] `Syntaxes/Swift.tmLanguage` at `fef17119ceef28a3c4b8cf72268d6192b595365d` | MIT, `LICENSES/Swift-Sublime-Package.txt` |
| `Zig.sublime-syntax` | `zig` | [ziglang/sublime-zig-language] `Syntaxes/Zig.sublime-syntax` at `1a4a38445fec495817625bafbeb01e79c44abcba` (bat's submodule at `v0.25.0`) | MIT, `LICENSES/sublime-zig-language.txt` |

To update a grammar, replace its file with the new upstream version, keep the change listed
above, update its row, and run `cargo test -p flaxative-ui --test highlight`.

[bat]: https://github.com/sharkdp/bat
[Microsoft/TypeScript-Sublime-Plugin]: https://github.com/Microsoft/TypeScript-Sublime-Plugin
[jasonwilliams/sublime_toml_highlighting]: https://github.com/jasonwilliams/sublime_toml_highlighting
[guille/sublime-kotlin]: https://github.com/guille/sublime-kotlin
[wmertens/sublime-nix]: https://github.com/wmertens/sublime-nix
[asbjornenge/Docker.tmbundle]: https://github.com/asbjornenge/Docker.tmbundle
[jwortmann/ini-syntax]: https://github.com/jwortmann/ini-syntax
[PowerShell/EditorSyntax]: https://github.com/PowerShell/EditorSyntax
[quiqueg/Swift-Sublime-Package]: https://github.com/quiqueg/Swift-Sublime-Package
[ziglang/sublime-zig-language]: https://github.com/ziglang/sublime-zig-language

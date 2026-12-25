# Blood for OpenIDEA

[![ci](https://github.com/distortriver/openidea-blood/actions/workflows/ci.yml/badge.svg)](https://github.com/distortriver/openidea-blood/actions/workflows/ci.yml)
[![Blood 0.0.22](https://img.shields.io/badge/Blood-0.0.22-dc1f3a)](https://blood-lang.org)
[![OpenIDEA 0.1.57+](https://img.shields.io/badge/OpenIDEA-0.1.57%2B-dc1f3a)](https://openidea.sh)
[![license](https://img.shields.io/badge/license-MIT-dc1f3a)](LICENSE)

[Blood](https://blood-lang.org) language support for [OpenIDEA](https://openidea.sh).

- **Highlighting that reads the code.** Most Blood keywords are contextual: `from`, `all` or `layer` can be a name too. The plugin colours them as keywords only where Blood does, also inside `"${…}"`. Checked against the official grammar on every `.blood` file of the Blood repository.
- **Structure and folding.** Structs with fields, enums with variants, services, layers, traits, tests; blocks and runs of comments fold.
- **Run from the gutter.** A button next to every `test`, `prop` and `fn main`. Results come as a test tree, a double click on a failure goes to its line, and **Rerun Failed Tests** works. `main` in a file outside any package runs as a script.
- **Run configurations** for `blood run`, `test`, `check` and `lint` when `package.blood` or `workspace.blood` is at the project root.
- **The language server.** Errors as you type, hover, go to definition and workspace symbols come from `blood lsp`.
- **File icons** for sources, tests and manifests, light and dark.
- **Snippets** (`main`, `test`, `prop`, `lets`, `ifs`, `matcho` and more), a **New › Blood File** template and scratch files.

## Install

Download the file ending in `-unsigned.oiplugin` from [Releases](https://github.com/distortriver/openidea-blood/releases/latest). In OpenIDEA open **Settings › Plugins**, then the gear menu, **Install Plugin from Package File…**. OpenIDEA warns that the file is not signed and shows the permissions: select `process:blood` there, it is off by default.

The other file is signed for OpenIDEA's marketplace. OpenIDEA refuses it until the marketplace lists the plugin.

The server, runs and tests need that permission and `blood` on your `PATH`. Without them highlighting, structure, folding, icons and snippets still work.

OpenIDEA approves the exact `blood` file it found. If you install Blood after the plugin, or update it, clear `process:blood` in **Settings › Plugins › Blood** and select it again.

The plugin is one WebAssembly file for every system OpenIDEA runs on. Blood 0.0.22 itself comes for Windows and Linux x86-64, Linux ARM64 and macOS on Apple silicon.

## Limits

- OpenIDEA offers a plugin's run configurations only for a package at the project root. For a package in a subfolder the gutter button offers to open it as a project of its own.
- One syntax error can bring more errors in other files: until the file parses, `blood lsp` knows none of its names ([anomalyco/blood#4806](https://github.com/anomalyco/blood/issues/4806)).
- Completion, rename and formatting are not there yet, because `blood lsp` 0.0.22 has none of them.
- A test whose name is computed (`"case $n"`) has no button: its full name is known only when it runs. `blood test` runs it as usual.

## Development

You need Rust with the `wasm32-wasip2` target.

```sh
cargo test
cargo build --release --target wasm32-wasip2
mkdir -p dist && cp target/wasm32-wasip2/release/openidea_plugin_blood.wasm dist/plugin.wasm
```

Then **Settings › Plugins**, gear menu, **Install Plugin from Disk…** and pick this folder.

To check the lexer on real code, point `BLOOD_CORPUS` at a clone of [Blood](https://github.com/anomalyco/blood):

```sh
BLOOD_CORPUS=../blood cargo test --release --test corpus -- --nocapture
```

| File | What it does |
| --- | --- |
| [src/lexer.rs](src/lexer.rs) | Text to tokens |
| [src/highlight.rs](src/highlight.rs) | Keyword or name, and which kind of name |
| [src/outline.rs](src/outline.rs) | Structure, folds, what the gutter can run |
| [src/test_output.rs](src/test_output.rs) | `blood test` output to the test tree |

## License

[MIT](LICENSE)

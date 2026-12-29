# CLAUDE.md

Guidance for Claude Code when working in this repository.

Pyroxene Frames is a documentation tool for DITA, DocBook, MkDocs and Markdown, in Rust. It's an engine
(`crates/frames-core`), a command line (`crates/frames-cli`, the `frames` program) and a first small window
(`crates/frames-app` and `ui/`). `DESIGN.md` has the reasons, `FEATURES.md` the plan, and `UI.md` how the window should
look and work. The window is Tauri 2 (not 3, which is in alpha) with React and CodeMirror 6; the rules for it are in
`DESIGN.md`.

Its sibling is Pyroxene (<https://github.com/asgardehs/pyroxene>, on Adam's computer in
`../pyroxene-public`), whose conventions apply here too.

## Rules that can't be broken

- **Never write a file out from what was read.** A change is a list of `files::Edit`. A reader that finds something editable
  keeps its byte range.
- **No format of our own** where the project's format has a place for it.
- **Say what isn't supported.** When a reader meets something it doesn't handle, it reports `Severity::NotYet`. Leaving
  something out without a word is a bug.
- **Never replace or delete a file that isn't ours.** Moves refuse a taken name, and `site.rs` removes only what's in its list.
- **Nothing goes online.**
- **Clean room:** nothing from Documentation Monster, Flare, FrameMaker or Oxygen but their public pages.

## Commands

```sh
cargo test
cargo clippy --all-targets -- -D warnings     # zero warnings; fix them rather than silence them
cargo run -- check samples/dita
FRAMES_CORPUS=~/projects cargo test --release --test corpus -- --ignored --nocapture   # real projects, unchanged by it
```

Run the corpus test after changing `xml.rs`, `reference.rs`, `relocate.rs` or how a format finds references. After changing
`relaxng.rs` or `schemas.rs`, run `tests/schemas.rs` in the same way: it compares Frames with Jing, and its first lines say
what it needs.

The window needs Node, and on Linux WebKitGTK's development files (Fedora: `webkit2gtk4.1-devel librsvg2-devel`; Debian and
Ubuntu: `libwebkit2gtk-4.1-dev librsvg2-dev`). Plain `cargo` commands leave it out. Its page has to be built first:

```sh
cd ui && npm ci --ignore-scripts && npm run build && cd ..     # again after every change in ui/
cargo run -p frames-app -- samples/dita
cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings
```

## Layout of the window

- `crates/frames-app`: `main.rs` has the window, its commands and what it may open. `engine.rs` holds the project on a thread
  of its own, and the texts being edited. `measure.rs` is only in a build with `--features measure`.
- `ui/`: React and CodeMirror. `sync.ts` sends what's typed to the engine; `Preview.tsx` shows the page in a frame without
  scripts. It never works out anything about a format: that's in `frames-core`.
- Tauri stays on version 2, and a new npm package needs a reason, as a crate does.

## Layout of `frames-core`

- `files.rs`: reading files, with unsaved or planned changes laid over the disk. Readers never use `std::fs` themselves.
- `xml.rs`: the parser. It keeps every byte's place, and gives a tree for broken files too.
- `yaml.rs`: YAML with places, for `mkdocs.yml`.
- `reference.rs`: `Reference`, a place in a file that names another, and how to write a new one. A new way of writing one
  is a `Written` variant.
- `editor.rs`: a file being edited in a window: the editor's places against the file's bytes, line ends, and saving.
- `completion.rs`: what to offer while someone types XML.
- `doc.rs`: the blocks every format becomes, to be shown. Never a source to save from.
- `project.rs`: `Project`: the tree, pages, anchors and problems, and the checks that are the same for every format.
- `formats/`: `mod.rs` works out the format. `mkdocs.rs` and `plain.rs` use `markdown.rs`; `dita.rs` and `docbook.rs` use
  `xmlfile.rs` (entities, XInclude, references, CALS tables, and the `Render` trait). `schemas.rs` picks the schema for a
  file, checks it, and answers what can go at a place (`allowed_at`).
- `relaxng.rs`: the RELAX NG validator. It knows nothing of DITA or DocBook.
- `../schemas/`: the schemas as OASIS and the W3C publish them. **Never edit one:** their licences don't allow it. `build.rs`
  puts them in the program.
- `relocate.rs`: `frames mv`. A new kind of reference has to be found by the format's `references` function, or a move will
  miss it.
- `site.rs`, `site.css`: the website. The colours are Pyroxene's Dagr and Nótt.

Paths are absolute inside the engine (`project::absolute`); `frames-cli` makes them short again.

## Working with Adam

- Ask before committing or pushing; `.claude/settings.json` makes sure of it. One branch and pull request per item, which
  Adam merges.
- A pull request's description follows the template for its kind in `.github/PULL_REQUEST_TEMPLATE/` (`bug.md`,
  `feature.md`, `chore.md`, `docs.md`), or else the general one, `.github/pull_request_template.md`.
- A bug fix comes with a test that fails without it.
- Check, don't assume: a claim about a format is checked against its specification or its own program (DITA-OT, `mkdocs`).
- Tick a finished item in `FEATURES.md`, and update `DESIGN.md` when a decision changes, in the same change.

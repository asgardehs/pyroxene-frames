# Pyroxene Frames design notes

*Why* Frames is built the way it is. [CLAUDE.md](CLAUDE.md) says how the code is laid out, [FEATURES.md](FEATURES.md)
what's planned. When a decision here changes, update this file in the same change.

## What it is

An application for writing documentation in several formats: DITA, DocBook, MkDocs and plain Markdown. It started as a
clean-room take on Documentation Monster, and goes further: what Documentation Monster, MadCap Flare,
FrameMaker and Oxygen XML do between them, as open source.

It keeps to the three principles of [Asgard EHS](https://asgardehs.github.io/):
- **Local-first.** Nothing goes online. A schema or an image on the web is never fetched.
- **Single binary.** DITA doesn't need Java and the DITA Open Toolkit, and MkDocs doesn't need Python. That's why Frames
  has readers of its own for all four. The window is one program too, but it draws with the system's own webview
  (see 2026-12-29).
- **Graceful degradation.** Frames works without other tools, and a project works without Frames. What Frames doesn't
  support is reported, never dropped quietly.

## Decided on 2026-12-28

**The files are the project; there is no Frames format to move into.** The files belong to the person who wrote them, and
no vendor lock-in is a core belief of this project. So the tree lives where each format keeps it: the `.ditamap`,
`mkdocs.yml`, or the DocBook book itself. This replaces the single project file of the first plan. Only plain
Markdown has no tree of its own, so an optional `frames.toml` can hold it.

*Considered:* one project file for every format (existing projects would have to be imported, and the map kept in step),
and converting everything into one format (whatever that format can't say would be lost).

**The specifications decide.** Each format is read as its specification says, and where there's a reference program, its
behaviour is the test: MkDocs for MkDocs, the DITA Open Toolkit for DITA.

**The source editor comes first, the visual one later.** The first window edits tags, with completion from the schema,
validation and a preview. A view like Oxygen's Author mode or FrameMaker's is still a goal. What it needs is prepared for:
a tree that knows the place of every part, and edits that are replacements of text.

**The engine and command line come before the window,** to prove four formats fit one design while it's cheap to change.

**A repository of its own.** The engine needs almost nothing from Pyroxene. When the window starts, the parts both need
(Git, spelling, Typst publishing) move out of Pyroxene into shared crates, one at a time.

## Decided on 2026-12-29: the window

**Tauri 2, with React and CodeMirror 6, on the Rust engine.** Pyroxene draws its own window with egui, and stays that way.
Frames is a different application, and what it's meant to become suits a webview better:
- **The visual editor.** egui has no rich text editor, so writing DITA without seeing the tags would have to be built from
  nothing. [ProseMirror](https://prosemirror.net), by the author of CodeMirror, is made for documents with a schema. It's the
  likely base, and is chosen when that work starts.
- **The source editor.** CodeMirror already has completion popups, error markers, folding and undo.
- **The preview** is the page that `frames build` makes, so there's no second renderer to keep in step.

*Considered:* egui, as in Pyroxene. It's lighter, all Rust, and could have shared Pyroxene's editor and preview. The visual
editor weighed more.

**What it costs, and what we do about it:**
- **A webview has to be there.** Windows 11 and macOS come with one. On Linux, WebKitGTK 4.1 has to be installed, or come
  along in an AppImage of 70 MB or more. The command line needs none of it.
- **Three browser engines.** Linux is the one to watch: Tauri's documentation describes windows that stay blank, mostly with
  NVIDIA cards. So the first step is a small window that opens a sample, with completion and a live preview, where startup,
  memory and typing in a large file are measured on Linux and Windows.
- **npm packages,** which bring others with them. Each one we add ourselves needs a reason, as a crate does.

**Rules for the window:**
- **Rust does the work.** Reading, checking, "what can go here?", links and saving are in `frames-core`. The front end shows
  things and sends edits. CodeMirror's own XML completion isn't enough: it takes a list of elements, not a schema's rules.
- **The editor's text is never saved as the file.** CodeMirror joins lines with `\n` whatever the file had, so saving its text
  would change every line of a Windows file. Its changes are sent as `Edit`s to the text Rust holds. It counts UTF-16 units
  and a line break as one, and the engine counts bytes, so one tested piece of code converts between them. The same goes for
  the visual editor.
- **Nothing goes online there either.** The content security policy allows only what's inside the program and the open
  project, so a remote image or script in a document isn't loaded. On Windows, the installer carries WebView2 with it:
  by default Tauri's downloads it if it's missing.
- **The preview is untrusted.** It shows documents that anyone may have written, so it can't run scripts or call Rust.

### The small window, measured

Built on 2026-12-29 to find out whether Tauri works for Frames (`crates/frames-app` and `ui/`). It does. On Linux, with
Fedora 45 with WebKitGTK 2.54, a Ryzen 7 5800X and an AMD graphics card, in a KDE Wayland session without a screen:

| | Sample | DITA-OT's guide, 231 pages | One topic of 0.7 MB | One topic of 3.7 MB |
|---|---|---|---|---|
| Start, until the text is there | 0.6 s | 0.7 s | 0.5 s | 0.9 s |
| Memory, after typing | 270 MB | 340 MB | 390 MB | 900 MB |
| A key, until it's on the screen: the middle one | 16 ms | 5 ms | 6 ms | 14 ms |
| The slowest of 120 keys | 22 ms | 20 ms | 20 ms | 876 ms |
| "What can go here?" | 1 ms | 1 ms | 39 ms | 190 ms |
| Checking the whole project again | 1 ms | 63 ms | 21 ms | 122 ms |

On Windows 11 with WebView2 159, in a virtual machine on the same computer, with 8 cores and no graphics card:

| | Sample | DITA-OT's guide, 231 pages | One topic of 0.7 MB | One topic of 3.7 MB |
|---|---|---|---|---|
| Start, once Windows has seen the files | 0.5 s | 0.8 s | 0.6 s | 1.2 s |
| Memory, after typing | 190 MB | 230 MB | 480 MB | 1,630 MB |
| A key, until it's on the screen: the middle one | 15 ms | 16 ms | 16 ms | 16 ms |
| The slowest of 120 keys | 21 ms | 28 ms | 46 ms | 137 ms |
| "What can go here?" | 2 ms | 2 ms | 59 ms | 288 ms |
| Checking the whole project again | 2 ms | 130 ms | 39 ms | 222 ms |

The very first start took 3.9 s, while WebView2 made its profile. Memory is counted differently there (what's private to
each process), so the two tables compare only roughly.

- **Typing keeps up,** in everything but a topic of several megabytes. There, a key can have to wait while the new preview
  is put in: the preview and the editor share a thread in the webview.
- **The window wasn't blank,** on X11 or on Wayland. NVIDIA cards weren't tried.
- **Nothing went online** on Windows: the window and WebView2 made no connection while that was watched, with a project open.
- **Not measured yet:** macOS. `cargo run --release -p frames-app --features measure` does it, with a page that
  was built with `npx vite build --mode measure`.

What it taught us:
- **The engine has a thread of its own.** It shares what it read with `Rc`, so it can't move between threads. Requests wait
  their turn, which also keeps typing and checking in order.
- **Every change says which version of the text it's for,** and how long the text is after it. If the two don't agree, nothing
  more is accepted, rather than saving something nobody typed.
- **The preview's frame has `allow-same-origin`,** so that a new version can be put in without losing the scroll position.
  That's safe only because scripts are off in it. Never add `allow-scripts` beside it.
- **WebKit doesn't tell the window about clicks in a frame without scripts.** So Rust sees where a link goes, stops it, and
  tells the window (`on_navigation` in `main.rs`).

## Decided on 2026-12-29: how it looks and publishes

[UI.md](UI.md) has the design. Two choices in it shape the engine:

**The PDF comes from Typst, as a library in the program.** It typesets a book, which printing the web page doesn't. It was
tried first: 563 pages take 2.6 s, and 0.9 s after a change, so the page beside the source can be made by it too. The cost
is memory, up to 3.1 GB while someone types. [UI.md](UI.md#publishing) has the figures and what wasn't tried. *Considered:*
Apache FOP, as in the DITA Open Toolkit, which needs Java, and printing from the webview, which would give another result on
each system.

**Publishing never stops at a mistake in a document.** A part that can't be made is replaced by something that says so, and
it's listed. That's why the engine gives a tree for broken files too.

## How it's built, and why

**An edit replaces bytes; files are never written out from a model.** Most tools read a file into objects and write it
again from those. Then a renamed topic also reorders attributes, changes quotes and loses comments, and the Git diff is
full of lines nobody touched. Here every reader keeps the place of what it finds, and a change is a list of `Edit`s: these
bytes become this text. Whatever Frames doesn't understand, it can't damage.

**An XML parser of our own** (`xml.rs`). The Rust ones either stop at the first mistake or don't keep places, entity
references and CDATA. An editor needs all of that, and it needs a tree for a file that's half typed. The risk of writing
one is getting it wrong, so it's tested three ways: every file has to come out as it went in, `roxmltree` has to agree
on what's well-formed, and cutting a file off anywhere mustn't stop it.

**One document model, one way only** (`doc.rs`). Every format is turned into the same blocks to be shown and published,
so there's one HTML writer, and later one Typst writer and one preview. DITA and DocBook say more than that model holds,
so nothing is ever saved from it.

**Every reference looks the same** (`reference.rs`). A `conref`, an `xi:include`, a Markdown link and a `nav` entry are all
"these bytes name that file". Checking links and moving files are each written once.

**A move is checked before anything is written** (`relocate.rs`). `Files` lays the change over the disk, everything is
read again as it would be, and each reference has to lead where it did. If one doesn't, nothing is changed. It looks
through a folder and not only the open project, because two maps can share a topic. What can't be updated for certain,
such as a name in a comment or a plugin's settings, is listed for a person to look at.

**`Files` is also how the window will work.** An editor's unsaved text goes over the file, so links are checked against
what's on the screen.

**pulldown-cmark reads all Markdown,** as in Pyroxene. MkDocs itself uses Python-Markdown, which differs in small ways.
The extensions that put an indented block under a line (`!!! note`) are taken out first, because CommonMark would take the
block for code. Heading ids follow Python-Markdown's own rules, because links depend on them.

**The website needs no server and no script.** Links name `index.html` in full, so it works opened from a folder.

**Files are untrusted.** They can come from anyone. Entities that multiply, files that include themselves and nesting
without end all stop with a message. Frames deletes only files it made, which it keeps a list of in `.frames-site`.

**A RELAX NG validator of our own** (`relaxng.rs`). DITA 1.3's reference schemas and DocBook 5's are in RELAX NG. Checking
is half of what an editor needs. The other half is "what can go here?", and it's the same question asked earlier. The
validator works by derivatives, James Clark's published method: after each element there's a pattern that says what may
come next, so both answers come from one place.

*Considered:* the `relax-ng` crate, the best of a few young ones. It says what's wrong, but it can't be asked what's allowed.

**The schemas are in the program, exactly as published** (`schemas/`). OASIS's licence doesn't let them be changed, and
unchanged files are easy to replace. They add 4 MB to the program. A file is checked against the document type it names. One
that names another, such as a specialization or DITA 2.0, isn't checked, and `frames check` says so. DocBook adds rules in
Schematron, hundreds in only a few shapes: the common shapes are followed, and the rest are reported where they count.

**A document is checked as it reads, not as it's stored.** Entities and included files are in place, so a chapter in its own
file is checked where the book puts it. When a part is missing, that's reported once, and not also as an unfinished chapter.

## Clean room

Frames is built only from Documentation Monster's public website and documentation, and what any user of it sees. Nobody
decompiles it, reads its installed files or copies its code, and Frames doesn't use its project format or its template
syntax. The same goes for Flare, FrameMaker and Oxygen. DITA, DocBook and MkDocs are open, and
are implemented from their specifications and documentation.

## What was checked, on 2026-12-28

Against real projects: the DITA Open Toolkit's documentation, both DocBook guides, MkDocs' and mdBook's own documentation.
- 3,549 XML files came out of the parser byte for byte as they went in. 2,242 of them could be compared with `roxmltree`
  (it doesn't know entities from other files), and it agreed on which are well-formed.
- 198 moves of files and folders were tried without carrying them out. 195 left every link leading where it did, and 3
  were refused with a reason: an `mkdocs.yml` and its pages have to move together.
- The DITA guide was published by Frames and by DITA-OT 4.4.2. On the 217 pages both make, Frames had 98.8% of
  DITA-OT's words, and all of them on at least half the pages. The rest is what's listed as unsupported.
- MkDocs 1.6 and Frames gave the same addresses, order and heading ids for a project made to try the odd cases.
- After Frames renamed files in the samples, DITA-OT and `mkdocs build --strict` built them without a message, and DocBook
  5.1's schema accepted the book.

`tests/corpus.rs` repeats the first two on any folder of projects.

For the schemas, on 2026-12-29:
- James Clark's test suite for RELAX NG: right in all 554 of the verdicts that Frames has an answer to. Six of its schemas
  use what the built-in ones don't (`xml:base`, `QName`, `double`), and Frames says it can't read them.
- Jing, the validator in the DITA Open Toolkit: the same verdict on about 48,700 files, which were real DITA and DocBook ones
  and copies damaged at random. More than half were invalid.
- Every topic and map in the DITA guide follows its schema. The reference guide of DocBook xslTNG doesn't: it uses elements
  that DocBook doesn't have. Jing finds the same.

`tests/schemas.rs` repeats the first two, and says what it needs.

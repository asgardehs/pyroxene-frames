<img src="branding/pyroxene-frames-logo-dark-text-pyroxene-frames-logo-transparent.png" alt= "" width="512">

**An open source tool for writing documentation in DITA, DocBook, MkDocs and plain Markdown, which works on your files
as they are.**

It's the companion of [Pyroxene](https://github.com/asgardehs/pyroxene), for manuals instead of notes. The aim is one
application that does what people now use Documentation Monster, MadCap Flare, FrameMaker and Oxygen XML for.

**Where it is now:** the engine, a command line, and a first small window to try out: a source editor that knows the
schema, with a live preview. [FEATURES.md](FEATURES.md) has the plan.

## Your files are the project

Frames has no project format to import into. It opens a `.ditamap`, a DocBook book or an `mkdocs.yml`, and changes that
same file. Oxygen, the DITA Open Toolkit or `mkdocs` can open it before, after and instead. If you stop using Frames,
there's nothing to export.

When it changes a file, it replaces only the characters the change is about. Your comments, indents, line ends, entities
and the order of attributes stay as you left them.

## What it does

```sh
frames tree samples/dita                  # the topics, as a tree
frames check samples/dita                 # broken links, missing files, and what the schema doesn't allow
frames build samples/dita -o site         # a website, which opens straight from the folder
frames mv old.dita new.dita --dry-run     # what renaming a file or folder would change
frames mv old.dita new.dita               # does it, and updates every link to it
```

`samples/` has the same small manual in all four formats.

| Format | The tree comes from | Also read |
| --- | --- | --- |
| DITA 1.3 | the map or bookmap, and the maps in it | keys, conref and conkeyref, Markdown topics |
| DocBook 5, and 4 where it's the same | the book's own chapters and sections | XInclude, entities, CALS and HTML tables |
| MkDocs | `nav` in `mkdocs.yml`, or the folders | admonitions, details, tabs, attribute lists |
| Markdown | `frames.toml` if there is one, or the folders | GitHub's tables, task lists, footnotes and alerts |

**What it can't do yet, it says.** `frames check` lists what a project uses that Frames doesn't support, such as DITAVAL
filtering or an MkDocs plugin, so you know when what you see isn't the whole of it.

**It knows the schemas.** DITA 1.3 and DocBook 5.0 to 5.2 are built in, so a misplaced element or a wrong attribute is found
with its line, and without Java or a download. DocBook 4 and your own specializations aren't checked against a schema yet.

The `frames` command is one program. It needs no Java, Python or network.

## Build it

You need [Rust](https://rustup.rs) 1.92 or newer.

```sh
cargo build --release      # makes target/release/frames
cargo test
```

The window also needs [Node](https://nodejs.org), and on Linux WebKitGTK's development files (Fedora: `webkit2gtk4.1-devel
librsvg2-devel`; Debian and Ubuntu: `libwebkit2gtk-4.1-dev librsvg2-dev`):

```sh
cd ui && npm ci --ignore-scripts && npm run build && cd ..
cargo run --release -p frames-app -- samples/dita
```

[DESIGN.md](DESIGN.md) says why it's built the way it is, and [CLAUDE.md](CLAUDE.md) how the code is laid out.
[CONTRIBUTING.md](CONTRIBUTING.md) says how to report a bug or send in a change, and [SECURITY.md](SECURITY.md) how to
report a security problem.

## Licence

Free software under the [GNU General Public License, version 3 or later](LICENSE), with an exception for what Frames
writes into the documents you publish ([LICENSING.md](LICENSING.md)).

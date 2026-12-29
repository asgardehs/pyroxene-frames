# Pyroxene Frames feature list

The order is a proposal until Adam settles it.

## Done

- [x] Opening DITA, DocBook, MkDocs and Markdown projects as one kind of tree
- [x] Checking links, images, ids, keys and well-formedness, with the line and column
- [x] Moving and renaming files and folders, with every link to them
- [x] Publishing a website
- [x] Checking DITA 1.3 and DocBook 5 against their schemas

## 1. Following the specifications all the way

Goes first, because the source editor's completion needs the same thing.

- [x] **Validation and completion from the schemas.** A RELAX NG validator, with the DITA 1.3 and DocBook 5 schemas built in,
  that also answers "what can go here?"
- [ ] The rest of DocBook's Schematron rules, about ten of them. They're reported where they'd count.
- [ ] **A DTD reader** that feeds the same validator. First of these, because the next three need it:
  - [ ] DocBook 4, whose official schema is a DTD
  - [ ] XDITA, the XML form of Lightweight DITA. DITA-OT has only DTDs for it.
  - [ ] DITA specializations written as DTDs
- [ ] Other schemas of a project's own, in RELAX NG: DITA specializations and DocBook extensions
- [ ] **DITA 2.0, as a preview** until OASIS approves it (Beta 03 is from July 2026). The validator reads the draft schemas
  already. Left: recognising the files, building in the schemas if their licence allows it, comparing with Jing, and
  reading what 2.0 changed. A new draft should be easy to swap in.
- [ ] **The rest of Lightweight DITA, as a preview** too, since it's still a working draft: MDITA (Markdown), then HDITA,
  which needs an HTML reader
- [ ] **DITA:** DITAVAL filtering, relationship tables, key scopes, conref ranges and `conaction`, `copy-to` and `chunk`,
  part of a file in a `coderef`
- [ ] **DocBook:** assemblies, `olink`, profiling, laid-out synopses
- [ ] **MkDocs:** `pymdownx.snippets` and `INHERIT`. Plugins are Python programs and stay out; the common ones could
  be done one by one.
- [ ] Files in UTF-16, which XML allows

## 2. Changing the tree

- [ ] Add, reorder, nest, retitle and remove topics in the map, `nav` or `frames.toml`
- [ ] Rename an id or a key, with everything that uses it
- [ ] New topics from templates
- [ ] A new project in each format

## 3. The window

Tauri 2, React and CodeMirror 6. [DESIGN.md](DESIGN.md#decided-on-2026-12-29-the-window) says why, and the rules for it.

- [x] **A small window first:** open a project, edit it with completion and a live preview. Measured on Linux
  and Windows: [DESIGN.md](DESIGN.md#the-small-window-measured) has the figures.
- [x] Positions and changes between CodeMirror and the engine, tested with CRLF, mixed line ends and emoji
- [x] **The design of the window,** in [UI.md](UI.md). The rest of this list follows it.
- [ ] The frame of the window: contents, tabs, source, page and the bottom line, with Pyroxene's shortcuts
- [ ] Above the source: *Where you are*, and *What can go here* as buttons
- [ ] Searching the elements by what they're for, putting one around the selection, and changing one into another
- [ ] *Element*: the attributes as a form
- [ ] Opening where you left off, and unsaved text that survives a crash
- [ ] Changing the contents: new, move and rename (section 2 has the engine's part)
- [ ] The files that no map mentions, below the contents
- [ ] Move the shared parts out of Pyroxene into crates: Git and spelling
- [ ] Problems as you type, and going to the place. Going to a chapter in a DocBook file with more than one is still missing.
- [ ] Noticing that another program changed an open file. So far saving is refused then, so nothing is lost.
- [ ] A very long topic (several MB) in the preview without a pause
- [ ] A real icon, instead of the placeholder
- [ ] The licences of the crates and npm packages in the program, before it's given to anyone
- [ ] Notes from a Pyroxene folder (how is still open, see below)

## 4. Publishing

[UI.md](UI.md#publishing) has the promise: if the files can be read, you get your manual.

- [ ] *Publish* in the window: goes ahead with mistakes in it, and lists them afterwards
- [ ] The old output stays until the new one is complete. Today `frames build` removes the old files first.
- [ ] **PDF through Typst,** built into the program: contents, page headers, page numbers with links, an index, and tags for
  screen readers. The page beside the source is made by it too, without taking gigabytes of memory.
- [ ] Filtering with a DITAVAL file, chosen beside the page
- [ ] The DITA Open Toolkit's project files, for what to publish and how
- [ ] Publishing real manuals of hundreds of topics before each release, as a test
- [ ] Search on the website
- [ ] Your own templates for the website
- [ ] Conditions, variables and several outputs from one source, as in Flare

## 5. The visual editor

- [ ] Writing DITA and DocBook without seeing the tags, as in FrameMaker or Oxygen's Author mode. ProseMirror is
  the likely base.

## 6. Between formats

- [ ] Converting a project from one format to another. This can lose things, so it makes a copy and lists what it lost.

## Later

API reference from OpenAPI, .NET or SQL; translation with XLIFF; reviewing and change tracking; AI through ACP, as planned
for Pyroxene.

## To check

- [ ] Windows and macOS. Everything so far ran on Linux only. CI runs the tests on all three, from the first push.
- [ ] HTML inside a Markdown file: its images are published, but its links aren't checked, and `mv` lists them instead of
  changing them.

## Open questions

- **`frames.toml` or `SUMMARY.md` for plain Markdown?** mdBook and GitBook keep the tree in a `SUMMARY.md`: a Markdown list of
  links that people can read and other tools open. That may suit "no lock-in" better than a file only Frames knows.
- **Notes from Pyroxene:** copied in as new topics, linked so that a topic can be refreshed when its note changes, or shown
  alongside to read and quote from.

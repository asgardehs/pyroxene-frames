# The design of the window

> Decided on 2026-12-29. What's in the window today was made for measuring, and isn't this design. When a choice here
> changes, change it here in the same pull request.

[DESIGN.md](DESIGN.md) says why the window is built with Tauri, and the rules for its code. This file says how it should
look and work.

## Who it's for

First, technical writers who already know DITA or DocBook. They know what a map, a topic and a `conref` are, so the
window uses those words, and shows the source. People who come from Word need the visual editor, which comes later. It
gets a place here, so that nothing has to move for it.

## What it has to do better

These come from using other tools for real work. They're one writer's experience, not a test of those tools.

**1. Everyday work is in plain sight.** Learning Oxygen took more time finding the basics in its menus, and
reading about them on its website, than writing. So:
- What people do every day has a button with a word on it, where the work is. The list is [below](#everyday-work).
- No basic task needs a manual. When it can go wrong, the window says what will happen before it does it.
- A menu or a shortcut is a second way to something, never the only one.
- What isn't there yet isn't shown. There are no grey buttons for later.

**2. Publishing can be relied on.** With FrameMaker, a project never once failed to build. That's the measure.
[Publishing](#publishing) says what it means here.

**3. Paper is an output of its own.** Documentation Monster was the best for writing Markdown topics, but its PDF
came from its web page. Ours is typeset as a book: page numbers in the contents, "see page 12", and tables that
repeat their heading on the next page.

**4. Your files are in plain sight too.** The window always says which file you're in, whether it's saved, and which
other files a change will touch. Nothing about a project is kept only by the window.

## The main screen

```
┌──────────────────────────────────────────────────────────────────────────────────────────────────┐
│ Watering guide ▾    [ Go to a topic, or do something  Ctrl+P ]        [Save] [Check] [Publish ▾] │
├──────────────────────┬──────────────────────────────────────────────┬────────────────────────────┤
│ CONTENTS     [+ New] │ Fitting the pump ×  │  Setting the timer • × │ [Page] [Element]           │
│                      │ ──────────────────────────────────────────── │ Web | PDF                  │
│ How it works         │ task › taskbody › steps                      │                            │
│ ▾ Setting up         │ [Step] [Step section] [More…]                │ Fitting the pump           │
│   Fitting the pump   │ ──────────────────────────────────────────── │                            │
│   Setting the timer  │ 12   <steps>                                 │ 1. Fill the tank.          │
│                      │ 13     <step>                                │ 2. Close the lid.          │
│ NOT IN THE CONTENTS  │ 14       <cmd>Fill the tank.</cmd>           │                            │
│   old-notes.dita     │ 15     </step>                               │ ┌──────────────┐           │
│                      │ 16     |                                     │ │   picture    │           │
│                      │ 17   </steps>                                │ └──────────────┘           │
├──────────────────────┴──────────────────────────────────────────────┴────────────────────────────┤
│ ● 2 problems   ○ 1 not supported yet                           tasks/fit-pump.dita   16:5   main │
└──────────────────────────────────────────────────────────────────────────────────────────────────┘
```

**Contents, on the left.** The manual as its readers will see it, in order. Topics are dragged here, or moved with the
keyboard. Below it are the files that no map mentions, so that they aren't forgotten.

**The source, in the middle,** with tabs. Above it are two lines that make this more than a text editor:
- **Where you are:** the elements around the cursor. A click on one selects it.
- **What can go here:** the elements that the schema allows at the cursor, as buttons that are always there, with the
  common ones first and the rest under *More…*. It's the same answer that completion gives, but nobody has to know that
  completion exists.

*More…* opens a list to search, by name or by what an element is for: "bullet" finds DocBook's `itemizedlist`. The
descriptions are the schema's own. DocBook 5.2 has one for every element, DITA 1.3 for about two in three, and the others
are found by name. `Ctrl+Space` opens the same list without the mouse.

For Markdown, the second line has headings, lists, links, tables and notes instead.

**The page, on the right.** It's what will be published, as a web page or as PDF pages, and it follows the cursor.
- **What you see is what you get.** The PDF pages are typeset by the same code that publishes them. So a table that's too
  wide shows while you write, not after *Publish*.
- **For one reader or another:** a DITAVAL file is chosen beside *Web | PDF*. The page then shows the filtered manual,
  and *Publish* starts with the same choice.
- **Its other side is *Element*:** the attributes of the element you're in, as a form, with the allowed values to choose
  from.

**The bottom line.** Problems are counted there, and open as a list above it. *Not supported yet* is counted apart,
because the project isn't at fault. Then the file, the place in it, and the Git branch.

The left and right sides can be hidden and resized. In a narrow window, the page goes behind a button first. That's all
there is to arrange: nothing floats, and there are no layouts to save or to get lost in.

## Starting and stopping

- **Frames opens where you left off:** the project, the tabs, and the place in each.
- **Unsaved text survives a crash,** by [Pyroxene's rules](https://github.com/asgardehs/pyroxene/blob/main/DESIGN.md). The
  copy is kept in Frames' own data folder, and offered at the next start. The file itself changes only when you save.
- **Closing with unsaved text** lists the files, with a tick at each one to save.
- **The first screen** has recent projects, *Open* and *New*, and nothing to read or to sign in to.

## Everyday work

Each has a visible button, a way by keyboard, and no more than one dialog.

| What | Where | What the window says or shows |
|---|---|---|
| Open a project | The first screen, or the project's name | Recent projects. A folder with more than one map lets you choose. |
| Go to a topic | The contents, or `Ctrl+P` and part of its title | |
| Add an element | *What can go here*, or type `<` | What the element is for, in the schema's words |
| Put an element around the selection, or change one into another | *Around* and *Change*, beside *What can go here* | Only what the schema allows there |
| Set an attribute | *Element* | Which ones are needed |
| Add a topic | *New* in the contents | Its type, title and file name, and the map that gets the entry |
| Move a topic in the manual | Drag it, or `Alt+Shift` with an arrow key | The map that changes. `Ctrl+Z` takes it back. |
| Link to a topic, or reuse a part | *Link* and *Reuse*, under *What can go here* | A search through titles and ids; it writes the `xref`, key or `conref` |
| Rename or move a file | `F2`, or the menu on a topic | Every file with a link to it, before anything changes |
| Fix a problem | A click on it, or `F8` for the next one | The place, and what could go there |
| Publish | *Publish* | See below |

## Publishing

**The promise: if the files can be read, you get your manual.** One mistake never leaves you with nothing.

- **Before:** *Check* lists what readers would run into, such as a link to nowhere. It's the list that's there while you
  write, so publishing holds no surprises.
- **During:** a mistake costs only its own spot. A missing picture becomes a box with its name, and a broken link
  becomes plain text. Everything else is as it should be.
- **After:** the window says what was made, opens it, and lists every spot that isn't as it should be. A click goes
  there.
- **What you had stays** until the new one is complete. A build that's stopped halfway leaves the old one alone. (Not so
  yet: `frames build` removes the old files first.)
- **The same files give the same result,** on every computer, with no network and nothing else to install.
- **We prove it.** Every change to Frames publishes the sample projects, and real manuals of hundreds of topics before a
  release.

*Publish* goes ahead when there are errors, and doesn't ask first. For those who want the opposite, such as a build
server, *Stop if there's a problem* is one choice. The command line has its exit code already.

**Nothing has to be updated first.** The contents, the lists of figures and tables, the index, and every number and "see
page 12" come from the topics each time. There's no *Update* button, and nothing that can be out of date.

**Every output is in the *Publish* list.** Nobody edits a settings file to get one.

**Where the choices are kept,** such as the paper size or the DITAVAL file: in the project, in a format that exists. For
DITA that's the DITA Open Toolkit's [project file](https://www.dita-ot.org/dev/topics/using-project-files.html), so the
same deliverables can be made with the toolkit too. For the other formats we look for something as open before making
anything up.

**The PDF** is made by [Typst](https://typst.app), which can be built into the program. It writes PDFs with [tags for
screen readers](https://typst.app/docs/reference/pdf/), and can check them against the PDF/UA-1 standard. The first
version has a title page, contents with page numbers, the chapter in the page header, numbered figures and tables, page
numbers with links, and an index from `indexterm`.

Typst was tried on 2026-12-29 (version 0.15.1, the command, on Linux), with made-up manuals that had contents, chapter
names in the page headers, numbered tables over several pages, page numbers with links, and an index of one level:

| | 351 pages | 563 pages |
|---|---|---|
| The whole PDF | 1.9 s | 2.6 s |
| Again, after a change | 0.5 s | 0.9 s |
| Memory for the whole PDF | 1.0 GB | 1.6 GB |
| Memory after ten changes or more, where it levels off | 2.2 GB | 3.1 GB |

So the pages can follow what's typed after a short pause, and memory is the cost. Until that's brought down, a long manual
shows only the chapter you're in while you type, and all of it when you ask. The memory is given back when the PDF side is
closed. Not tried yet: pictures, an index with more than one level, real DITA, and Typst inside the program.

## Keyboard

What Pyroxene has too, has the same keys:

| | |
|---|---|
| `Ctrl+P` / `Ctrl+Shift+P` | Go to a topic / do something, by name |
| `Ctrl+S`, `Alt+Shift+S`, `Ctrl+W`, `Ctrl+Tab` | Save, save all, close the tab, next tab |
| `Ctrl+F`, `Ctrl+H`, `F3`, `Ctrl+Shift+F` | Find, replace, find next, search the project |
| `F2`, `F12`, `Ctrl+Shift+B` | Rename, show or hide the page, show or hide the contents |
| `Ctrl+K` | Link |

The list of things to do shows the shortcut beside each one, so the shortcuts are learned by using it.

New in Frames: `Ctrl+Space` for what can go here, `F8` for the next problem, and `F6` to go from one part of the window
to the next. On a Mac, `Cmd` takes the place of `Ctrl`.

## Look

The colours and type are Pyroxene's, and the layout is Frames' own.

- **Colours:** [Nótt and Dagr](https://asgardehs.github.io/docs/theme/), dark or light as the system is set, or as you
  choose. The published website and the preview have them already.
- **Type:** the system's own font for the window, and its monospaced one for the source, so no font is bundled.
- **Not from Pyroxene:** its rounded islands on a backdrop. Here, the parts meet at a thin line, because three of them
  need the width.
- **Colour is never the only sign.** An error has a shape and a word as well. Text has a contrast of at least 4.5 to 1.
- **Buttons have words.** An icon can stand beside a word, or alone where it's as common as `×`, and then it has a
  tooltip and a name for screen readers.
- **Everything works without a mouse,** and nothing moves for decoration.

## Words

The window uses the word of the project's own format, and one word for each thing.

| Say | For | Not |
|---|---|---|
| Contents | the tree of the manual | Navigator, outline, TOC |
| Topic, map (DITA); chapter, section, book (DocBook); page (Markdown) | what's in it | Document, node, asset |
| Page | the published result, beside the source | Preview, output, rendering |
| Problem | an error or a warning | Issue, diagnostic, validation failure |
| Publish | making the website or the PDF | Build, transform, generate |

`frames build` stays the name of the command, because that's what MkDocs and others call it.

## Room for later

- **The visual editor** takes the place of the source, with a switch between *Source* and *Visual* above it. *Where you
  are*, *What can go here* and *Element* work the same for both.
- **Notes from Pyroxene** can be a third side of the right part.

## How we know it works

Someone who writes DITA, but never saw Frames, does these without help or a manual:
1. Open a project and find a topic by its title.
2. Add a step with a note to a task.
3. Add a topic, and move it to another chapter.
4. Link to it from another topic.
5. Find a broken link and mend it.
6. Publish a PDF.

Where they stop to search, the design is wrong, not the person.

## The order to build it in

1. The frame of the window: contents, tabs, source, page, and the bottom line
2. *Where you are*, *What can go here* and *Element*
3. Changing the contents: new, move, rename
4. *Publish*: the website, by the promise above
5. The PDF

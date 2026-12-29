# Contributing to Pyroxene Frames

Thank you for helping. A clear bug report is worth as much as code. Frames is looked after by one person in
their own time, so an answer can take a while.

Everyone here follows the [code of conduct](https://asgardehs.github.io/code-of-conduct/).

## Report a bug

First look through the open issues, and at what [FEATURES.md](FEATURES.md) says is still missing. Then open an issue with:

- what you did, what you expected, and what happened instead
- Frames' version (`frames --version`) and your system
- a small project that shows the problem, and its format. Issues are public, so take out anything private.

**A security problem isn't for an issue.** [SECURITY.md](SECURITY.md) says how to report it privately.

## Suggest a feature

[FEATURES.md](FEATURES.md) says what's planned, and [DESIGN.md](DESIGN.md) what Frames is for: writing
documentation in open formats, in files that stay yours. If your idea fits, open an issue that says what you're
trying to get done, not only what you'd add.

## Change the code

**Ask first about anything bigger than a small fix.** Open an issue before you start, so you don't spend an
evening on something that won't go in.

You need [Rust](https://rustup.rs) 1.92 or newer. The window needs more: [README.md](README.md#build-it) says what.

```sh
cargo run -- check samples/dita              # build and start it
cargo test                                   # all the tests
cargo clippy --all-targets -- -D warnings    # has to finish without a warning
```

[CLAUDE.md](CLAUDE.md) explains how the code is laid out and which rules can't be broken, and
[DESIGN.md](DESIGN.md) says why. They're worth reading before a first change. CLAUDE.md also has a slower test,
which tries real projects.

A pull request's description starts from a template. GitHub fills in the general one by itself. For a bug fix, a
feature, upkeep or documents there's [a closer one](.github/PULL_REQUEST_TEMPLATE): add
`?expand=1&template=bug.md` (or `feature.md`, `chore.md`, `docs.md`) to the end of the address of the page where
you write it.

What a pull request needs:

- **One thing per pull request**, on a branch from an up-to-date `main`.
- **Why the change is made, and how you checked it**, in the description. Add a picture if it changes how a
  published page looks.
- **A test.** For a bug, one that fails without your fix.
- **Its source**, if it's about a format: the part of the specification, or what the format's own program does.
- **Clean room.** Nothing from the program, files or code of Documentation Monster, Flare, FrameMaker or Oxygen.
  Only their public pages, and what a user sees.
- **No warnings** from clippy, and passing tests.
- **A reason for every new crate.** Think twice before adding one, and say in the description why it's needed.

**Using AI is fine.** Much of Frames was written with it. You answer for what you send in, though: read it,
understand it, run it, and say in the description that you used it.

## Licence

What you contribute is under Frames' own licence: the GNU General Public License, version 3 or later, with
the exception for published documents in [LICENSING.md](LICENSING.md). You keep the copyright to your work. Only
send in what you wrote yourself or are allowed to share this way, and say where anything else comes from.

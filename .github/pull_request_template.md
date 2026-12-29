<!--
This is the general template. There's a closer one for most changes. To use it, add this to the end of the
address of the page you're on, before you write anything:

  a bug fix           ?expand=1&template=bug.md
  a new feature       ?expand=1&template=feature.md
  upkeep, no change   ?expand=1&template=chore.md
  documents           ?expand=1&template=docs.md

Text between these arrows isn't shown, so you can leave it. CONTRIBUTING.md says what a pull request needs.
-->

**Why**

<!-- What problem does this solve, and for whom? If there's an issue for it: "Fixes #" and its number. -->

**What changed**

<!-- What's different now, in a few sentences. Add a picture if a published page looks different. -->

**How it was checked**

<!-- What you ran or tried, on which system, and what you saw. Say what you didn't check, too. -->

**Before it's merged**

- [ ] It's about one thing
- [ ] `cargo test` passes, and `cargo clippy --all-targets -- -D warnings` has no warnings
- [ ] If AI helped, the description says so, and I've read, understood and run what it wrote

# To do next

Faults to fix before new work. The plan for everything else is in [FEATURES.md](FEATURES.md). An item goes away in the pull
request that fixes it.

## `frames build` can lose the website you had

**Where:** `build` in `crates/frames-core/src/site.rs`.

It removes the old website's files first, and then writes the new ones. [UI.md](UI.md#publishing) promises that what you had
stays until the new one is complete.

- [ ] **A build that fails or is stopped halfway leaves a broken website.** To see it: build `samples/dita`, make
  `images/system.svg` unreadable (`chmod 000`), and build again. It stops with "Permission denied" (exit code 2). The old
  picture is gone, and the pages that show it are already the new ones.
- [ ] **A build can replace a file that isn't ours.** To see it: build a website, put a file of your own in its folder, and add
  a page to the project that gets the same name. The next build overwrites your file without a word. That breaks a rule in
  [CLAUDE.md](CLAUDE.md#rules-that-cant-be-broken).

**The fix:**

1. Make every page and copy every file into a temporary folder beside the website. If anything fails, remove only that folder.
2. Before touching the website, refuse if a new name is taken by a file that isn't in `.frames-site`.
3. Put the new files in place, each by a rename, and only then remove the old ones that are no longer needed.
4. While that happens, `.frames-site` lists the old and the new files, so that a build stopped at any point can be repeated.

**Tests, each failing without the fix:** a picture that can't be read leaves the old website as it was, byte for byte; a file
of someone else's with a name we want is refused and unchanged; a page that's gone from the project is gone from the website;
and a build works after one that was stopped halfway.

**With it:** tick "The old output stays until the new one is complete" in `FEATURES.md`, and take the "Not so yet" out of
`UI.md`.

# emi

A CLI TUI for reading and writing markdown files, in the family of [olly] and
[molly] and named after a human. By default emi renders a markdown file the way
[Ekphos](https://github.com/hanebox/ekphos) does - rich terminal rendering of
headings, emphasis, lists, blockquotes, code, tables and task lists - and a
view/edit toggle drops into the raw source for writing.

**Status: milestone 3 - files and navigation.** `emi a.md b.md` opens several files
at once. Reading starts with the milestone 1 renderer and the milestone 2 aids
(soft wrap `z`, horizontal pan `h`/`l`, outline `o`, heading jumps `[`/`]`,
in-file search `/`, frontmatter collapse `f`, stats `S`, diagnostics `D`).
Milestone 3 added navigation: a tab bar over a multi-buffer workspace (`Tab` /
`Shift-Tab` / `1`-`9` to switch, `x` to close), Vim-style splits (`Ctrl-W` then
`s`/`v` to split, `w`/`p` to move, `q` to close, `=` to equalize, `+`/`-`/`>`/`<`
to resize) with a status line per window, a file browser (`Ctrl-B`) and a fuzzy
file picker (`Ctrl-P`) over the markdown tree rooted at the first file's
directory. Links resolve: `L` lists them, `Enter` follows in place, `v`/`s` follow
into a split, and a missing target offers to create the file. External URLs are
copied with OSC 52 - emi never launches a browser. `Ctrl-F` searches the tree
and opens a hit at its line; `R` replaces across the session's open files with a
per-occurrence tick and a confirmation before anything is written; `D` now also
reports broken internal links. Rendering and the overlays are locked by golden
screens in `tests/golden`; `make test` (fmt check, clippy with `-D warnings`,
tests) is green. The decided feature set and the full plan are in
[`ROADMAP.md`](ROADMAP.md); `HANDOFF.md` is the briefing for the next agent.

Run it with `cargo run -- README.md`, quit with `q`.

[olly]: https://github.com/locodarwin/olly
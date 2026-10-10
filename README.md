# emi

A CLI TUI for reading and writing markdown files, in the family of [olly] and
[molly] and named after a human. By default emi renders a markdown file the way
[Ekphos](https://github.com/hanebox/ekphos) does - rich terminal rendering of
headings, emphasis, lists, blockquotes, code, tables and task lists - and a
view/edit toggle drops into the raw source for writing.

**Status: milestone 2 - GFM and reading aids.** `emi file.md` opens the file in a
full-screen reader. Rendering covers the milestone 1 baseline plus the GFM
remainder (strikethrough, task lists, aligned tables, autolinks) and a leading
YAML frontmatter block. Reading aids: word-boundary soft wrap (`z` to toggle),
horizontal pan for fixed rows like code and tables (`h`/`l`), a heading outline
panel (`o`), previous/next heading jumps (`[`/`]`), in-file search (`/`), a
frontmatter collapse toggle (`f`), reading stats (`S`) and a diagnostics overlay
(`D`) for unclosed fences and malformed tables. Rendering is locked by golden
screens in `tests/golden` across four terminal sizes plus wrap, scroll, search,
outline and overlay cases; `make test` (fmt check, clippy with `-D warnings`,
tests) is green. The decided feature set and the full plan are in
[`ROADMAP.md`](ROADMAP.md); `HANDOFF.md` is the briefing for the next agent.

Run it with `cargo run -- README.md`, quit with `q`.

[olly]: https://github.com/locodarwin/olly
# emi

A CLI TUI for reading and writing markdown files, in the family of [olly] and
[molly] and named after a human. By default emi renders a markdown file the way
[Ekphos](https://github.com/hanebox/ekphos) does - rich terminal rendering of
headings, emphasis, lists, blockquotes, code, tables and task lists - and a
view/edit toggle drops into the raw source for writing.

**Status: milestone 1 - read a file: parse, render, scroll.** `emi file.md`
opens the file in a full-screen reader: the baseline markdown block set
(headings, paragraphs, emphasis, lists, code, blockquotes, rules, inline code,
links, images) renders with semantic styling, and j/k, arrows, PgUp/PgDn and
Home/End scroll it under a status line. Rendering is locked by 26 golden screens
in `tests/golden` across four terminal sizes, plus 15 unit tests; `make test`
(fmt check, clippy with `-D warnings`, tests) is green. What remains is milestone
2 onward: soft wrap, tables, outline, search, frontmatter, stats. The decided
feature set and the full plan are in [`ROADMAP.md`](ROADMAP.md); `HANDOFF.md` is
the briefing for the next agent.

Run it with `cargo run -- README.md`, quit with `q`.

[olly]: https://github.com/locodarwin/olly
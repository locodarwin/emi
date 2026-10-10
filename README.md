# emi

A CLI TUI for reading and writing markdown files, in the family of [olly] and
[molly] and named after a human. By default emi renders a markdown file the way
[Ekphos](https://github.com/hanebox/ekphos) does - rich terminal rendering of
headings, emphasis, lists, blockquotes, code, tables and task lists - and a
view/edit toggle drops into the raw source for writing.

**Status: milestone 0 - repository and skeleton.** The crate builds, `make
test` (fmt check, clippy with `-D warnings`, unit tests) is green, and
`emi --version` prints. Nothing reads a file yet; that is milestone 1. The
decided feature set and the full plan are in [`ROADMAP.md`](ROADMAP.md);
`HANDOFF.md` is the briefing for the next agent.

[olly]: https://github.com/locodarwin/olly
# emi - roadmap and plan

Milestones completed: **1** (repository skeleton; read a file: parse, render,
scroll). Next: Milestone 2 - reading conveniences.

This file is self-contained: the whole plan lives here so a repo agent needs no
vault access. The decision session that produced it is logged in the River
vault under `10-projects/code/emi.md`.

## Decided feature set

Settled by Shawn on 2026-10-09, one decision at a time. "In" means the feature
is in scope; a few items carry a rider.

- **Editing model** - edit the raw source in-UI via a view/edit toggle; rendered reading is the default mode.
- **Heading outline / TOC** - H1-H6 outline panel; selecting a heading jumps the view to it.
- **In-file search** - incremental, live highlight of every match, Enter cycles, `/` opens the prompt; regex later.
- **Cross-file search** - full-text over a directory of markdown files, results by file and line, hit opens at the match.
- **Multiple files** - both tabs and splits.
- **File browser** - directory tree over markdown files plus a fuzzy file picker (Ctrl-P style).
- **Internal links** - relative `.md` links and `[[wikilinks]]` resolve and follow across the tree; a missing target offers to create the file. No graph view.
- **External URLs** - copy the URL to the clipboard only; never launch a browser.
- **Task lists** - `- [ ]` renders as checkable boxes; Space toggles and writes the source back.
- **Tables** - aligned GFM pipe-table rendering; horizontal scroll when a table overflows.
- **Code highlighting** - fenced and indented code, syntax-highlighted; curated language set in v1 (set TBD with Shawn), more later.
- **Soft wrap** - word-boundary wrap to the pane width, per-view toggle; code and tables scroll horizontally instead.
- **Themes and config** - two or three built-in themes plus a config file for keybindings and defaults; colors resolve against the terminal palette.
- **Keybindings** - both vim-modal and modeless (CUA) keymaps, selectable in config; vim is the default.
- **Undo/redo** - per-buffer linear history within a session, surviving view/edit toggles.
- **Session persistence** - session file records open files, layout, and cursor positions; no-arg `emi` restores it; explicit save/clear commands.
- **Frontmatter** - leading `---` YAML is detected and rendered as a distinct collapsible metadata block, editable in source mode.
- **Images** - placeholder only in v1: alt text plus a reveal-path key; inline preview via terminal graphics revisited later.
- **Math** - TeX (`$...$`, `$$...$$`) rendered as readable styled text; no external renderer.
- **Footnotes** - definitions at the document end with bidirectional jump between reference and definition.
- **Mouse** - wheel scroll, clicking links/checkboxes/tabs, dragging split borders; keyboard remains fully sufficient.
- **Export** - standalone HTML in v1 and PDF via an external tool.
- **Diagnostics** - structural only: broken internal links, unclosed code fences, invalid tables, with a jumpable problem list. Spellcheck deferred.
- **Clipboard** - system clipboard in edit mode: paste, copy selection, copy the document.
- **Callouts** - Obsidian-style `> [!type]` blockquotes render as distinct callout blocks.
- **Embeds** - `![[note]]` and `![[note#heading]]` transclude inline, recursively, with a depth cap and a cycle guard.
- **Command palette** - fuzzy palette over every action plus a `:` command line (`:w`, `:q`, `:split file.md`).
- **Save model** - explicit, vim-style; edits stay in the buffer until an explicit save; modified indicator; quit-with-unsaved-changes prompt; checkbox toggles auto-write.
- **Reading stats** - word and character counts plus estimated reading time.
- **Copy rendered output** - command copies the rendered view as ANSI or plain text for pasting elsewhere.
- **Find and replace all** - across the session's open files, with per-occurrence preview and confirmation.

Declined in the same session: git integration (not wanted), reading from stdin
(not wanted), inline image preview (deferred), spellcheck (deferred), graph
view (out of scope).

## Architecture

Planned shape, mirrors what Molly proved out.

- **Core vs UI split.** `core` holds the document model, parsing, heading index, search, link resolution, diagnostics, and edit history as pure code with no terminal dependency, unit-testable headless. `ui` is a thin ratatui layer that renders core state and dispatches input. This is what makes golden-screen and pty-style tests possible.
- **Parser.** comrak (0.56, `default-features = false`): GFM plus footnotes, tables, task lists, strikethrough, alerts/callouts, wiki links and math out of the box, and source positions on every node. Chosen over pulldown-cmark during Milestone 1 because it hands us a tree with offsets instead of an event stream to rebuild.
- **Semantic roles, not colors.** The renderer resolves roles (heading level, emphasis, code, link, blockquote, callout, table, metadata) through a theme to 16/256/truecolor based on terminal detection.
- **Buffer, view, session.** A buffer is a file, a view is a pane onto one, a session is open files plus layout plus cursor positions. Tabs and splits live on the same window tree, one view per leaf, status line per window, tab bar per screen.
- **Editing.** Raw source editing over the same buffer the renderer reads, with two keymaps, per-buffer undo, and an explicit save model.

## Conventions

Binding once the repo landed; they are in force now.

- Mechanism commit lands separately from the visible-change commit.
- Measure rather than guess; no estimates in comments.
- Every new UI element gets a golden screen at a few terminal sizes via ratatui's `TestBackend`, plus a narrow one.
- `cargo clippy -- -D warnings` and `cargo fmt --check` are part of the test gate (`make test`).
- Tests green between commits; commits go to main, no PRs, Shawn approves.
- Standing instruction from Shawn: land the series and report each piece as it goes green, and commit and push when green.
- Git identity is configured nowhere on the machine; commit with `git -c user.name=shawn -c user.email=locodarwin@gmail.com commit`.

## Gotchas

Anticipated, not yet paid-for: nothing has cost emi an hour because nothing
exists yet. Recorded for the first builders, from Ekphos and Molly experience.

- Escape/Alt disambiguation in raw key input is a whole problem by itself; read modifiers before dispatch.
- Restore the terminal (raw mode, mouse reporting, alternate screen) on exit and on signals, not just on the clean path.
- Column math is not byte math: wide characters and combining marks break naive widths.
- Soft wrap interacts with search and diagnostics, whose line numbers should refer to stored bytes rather than display rows.
- SGR 1006 mouse hit-testing and bracketed paste in edit mode are separate from normal key handling; a keystroke can be a paste.
- Checkbox auto-write has to interact correctly with the explicit-save undo model, or an auto-written toggle becomes an undo surprise.

## Development plan

Order is dependency order; a milestone is done when every task listed under it
is green.

### Standing gates (apply to every milestone)

- `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` all green at the end of the milestone and between commits.
- `README.md` reflects the current state; `ROADMAP.md` records what changed and why.
- `HANDOFF.md` is rewritten at the end of each milestone so the next agent can resume from it, listing order, settled decisions and gotchas.
- Commit to `main`, no PRs, Shawn approves each milestone's final state.

### Milestone 0 - Repo and skeleton (DONE, 2026-10-09)

Repository at ~/Projects/emi, crate `emi` (Rust, edition 2024, zero
dependencies), a stub binary with `--version`, a unit-tested argument resolver,
`make test` wired to fmt check + clippy `-D warnings` + `cargo test`, README and
this roadmap seeded, MIT license, CI workflow. Verified green from a clean
build; committed to main.

1. git init + crate skeleton. **DONE**
2. Makefile `test` target. **DONE**
3. Stub unit test and `--version` flag. **DONE**
4. Commit the tree. **DONE**

### Milestone 1 - Read a file: parse, render, scroll (DONE, 2026-10-09)

`emi file.md` opens the file in a full-screen reader: a status line at the
bottom, semantic-role rendering of the baseline block set, and scroll keys
(j/k, arrows, PgUp/PgDn, Home/End, q). comrak was chosen as the parser (see
Open items) and pinned dependencies.

1. **DONE** `core/md`: parse with comrak into a document model - `rows` of role-tagged spans with a source-line map back to the file, plus the heading index.
2. **DONE** Heading index built during parse; each entry keeps level, text, source line, and display row index.
3. **DONE** `ui/render`: roles map to styles through a default theme; golden-screen harness on ratatui's `TestBackend` (26 snapshots under `tests/golden`).
4. **DONE** Minimal app shell: one view, status line, quit, j/k/arrows/PgUp/PgDn/Home/End, resize handling.
5. **DONE** Golden fixtures and tests for the baseline block set at three sizes plus a narrow one (80x30, 60x20, 40x12, 24x10); scrolled-viewport snapshots for code and headings.
6. **Done when:** met - verified live at 80x24 with a pty: renders, scrolls, status line live, quits on `q`; unit and golden tests green.

### Milestone 2 - Reading conveniences

1. Soft wrap: word-boundary wrapper on the display model, per-view toggle; code and tables excluded and horizontally scrollable instead.
2. Tables: aligned pipe-table rendering with column widths and horizontal scroll (depends on the wrap model).
3. Outline: outline view listing the heading index; selecting jumps the view; `]]` / `[[` keys step between headings.
4. In-file search: incremental prompt with live highlight of every match and Enter to cycle; matches on stored bytes.
5. Frontmatter: parse the leading YAML block and render it as a collapsible metadata block.
6. Reading stats: word and character counts and reading time via a command.
7. Early diagnostics: unclosed code fences, invalid tables, and any parser errors, surfaced in a jumpable problem list. Broken-link checking needs the file tree, so it lands in Milestone 3.
8. GFM remainder (strikethrough and whatever comrak gives for free) covered by fixtures.
9. **Done when:** every task has green tests and golden screens; emi is comfortably readable for a long document.

### Milestone 3 - Files, navigation, links, cross-file search

1. Buffer list and tab bar; open, switch and close multiple files.
2. Splits: window tree with one view per leaf, resize, focus moves with the view; status line per window, tab bar per screen.
3. File browser: directory tree of the starting directory filtered to markdown, plus the fuzzy file picker.
4. Link resolution: relative `.md` paths and `[[wikilinks]]` resolve against the tree; follow in the same view or a new tab/split; missing targets offer to create the file.
5. External URLs: a copy-to-clipboard command; nothing ever launches a browser.
6. Cross-file search: scan the tree, list hits by file and line, Enter opens at the match.
7. Find and replace all across session files, with a preview and confirmation per occurrence.
8. Diagnostics gain broken-link checking now that the tree exists.
9. **Done when:** multi-file navigation, link following and cross-file search all work and are golden- and unit-tested.

### Milestone 4 - Writing

1. View/edit toggle over the same buffer; the rendered view always derives from the current source.
2. Vim-modal keymap (normal, insert, visual with core motions) and modeless CUA keymap; keymap selectable in config, vim default.
3. Undo/redo per buffer, surviving the toggle.
4. Save model: explicit save (`:w`, Ctrl-S), modified indicator, quit-with-unsaved-changes prompt; checkbox toggles auto-write.
5. Clipboard: system paste and copy in edit mode; the copy-rendered-output command (ANSI and plain).
6. Task-list toggle with Space in the rendered view, writing back through the save model.
7. **Done when:** a file can be created, edited under both keymaps, undone, saved and re-read; the write path is pty-tested end to end.

### Milestone 5 - Config, themes, command palette, session

1. Config file in the platform config directory (TOML is the proposal): keymap, theme, wrap default, tab width, tree start directory.
2. Themes: the role-to-color resolution with terminal color depth detection; ship a Catppuccin-style default, a light theme and a minimal theme.
3. Command palette over a command table (every action one record), plus the `:` command line.
4. Keymap remapping through the config.
5. Session persistence: session file with open files, layout and cursors; no-arg `emi` restores; save/clear commands.
6. **Done when:** two sessions can be different, settings change behavior, and every command is reachable from the palette and documented.

### Milestone 6 - Extended rendering

1. Callouts: `> [!type]` blockquotes render as distinct blocks.
2. Embeds: `![[note]]` and `![[note#heading]]` transclude inline with a depth cap and a cycle guard.
3. Footnote navigation: bidirectional jump between reference and definition.
4. Math: `$...$` and `$$...$$` as styled text.
5. Image placeholders: alt text plus a reveal-path key (inline preview stays deferred).
6. Code syntax highlighting: a table-driven lexer for a curated set (proposal: Rust, C/C++, Python, TypeScript/JavaScript, JSON, YAML, TOML, shell, Go; confirm with Shawn before locking).
7. Export: standalone HTML with embedded styles, and PDF via an external tool (backend is an open item).
8. **Done when:** each construct has fixtures and golden screens, and exports produce valid files.

### Milestone 7 - Polish, mouse, hardening, docs

1. Mouse: wheel scroll, click links/checkboxes/tabs, drag split borders, SGR 1006.
2. Large files: lazy parse or re-lex watermark so a hundred-thousand-row file stays responsive; a damage-pass over premature rendering.
3. Correctness passes: wide characters and combining marks, CRLF files, non-UTF-8 error path, resizing from tiny sizes, terminal restoration on exit and signals.
4. Docs: real `MANUAL.md`, finished `README.md`, `ROADMAP.md` current, `HANDOFF.md` ready for the next builder.
5. Release profile and a `cargo install` path that works from a clean machine.
6. **Done when:** the manual matches the binary, the test gate is green from a clean build, and a fresh `cargo install` runs.

## Open items

- Parser: **comrak, settled during Milestone 1.** comrak 0.56.0 with `default-features = false` (the default features drag in a CLI, syntect-onig — a C regex build — and bon; none needed). Its AST has source positions on every node plus alerts/callouts, wiki links and math nodes that later milestones use. ratatui pinned to the 0.29 series for its stable, classic API; the 0.30 rewrite (no_std core, Termina) is a future upgrade item.
- Config format (TOML proposed), session file location, PDF export backend, and the v1 syntax-highlighting language set need human confirmation at the milestone that uses them.
- Risk callout, flagged not buried: tabs and splits plus two keymaps is an ambitious first build; if the pair proves heavy, splits can follow tabs in a later milestone without changing the rest.
- No remote yet; "push when green" applies the day a remote exists.
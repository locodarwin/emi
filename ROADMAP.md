# emi - roadmap and plan

Milestones completed: **1** (repository skeleton; read a file: parse, render,
scroll), **2** (reading conveniences: soft wrap, tables, outline, in-file
search, frontmatter, stats, early diagnostics, GFM remainder), **3** (files
and navigation: tabs, splits, file browser, fuzzy picker, link resolution,
external-URL copy, cross-file search, replace all, broken-link diagnostics) and
**4** (writing: view/edit toggle, vim and modeless keymaps, undo/redo, the save
model, clipboard, task-list toggle).
Next: Milestone 5 - config, themes, command palette, session.

This file is self-contained: the whole plan lives here so a repo agent needs no
vault access. The decision session that produced it is logged in the River
vault under `10-projects/code/emi.md`.

## Decided feature set

Settled by Shawn on 2026-10-09, one decision at a time. "In" means the feature
is in scope; a few items carry a rider.

- **Editing model** - edit the raw source in-UI via a view/edit toggle; rendered reading is the default mode. **Milestone 9:** the editor itself has no modes.
- **Heading outline / TOC** - H1-H6 outline panel; selecting a heading jumps the view to it. **Milestone 18:** a top-level list sits two columns in. **Milestone 19:** a heading is bold in a colour the prose never uses, level one underlined; the `#` marks milestone 18 put on the page came off at Shawn's word.
- **In-file search** - incremental, live highlight of every match, Enter cycles, `/` opens the prompt; regex later. **Milestone 8:** the query is a regular expression.
- **Cross-file search** - full-text over a directory of markdown files, results by file and line, hit opens at the match.
- **Multiple files** - both tabs and splits.
- **File browser** - directory tree over markdown files plus a fuzzy file picker (Ctrl-P style).
- **Internal links** - relative `.md` links and `[[wikilinks]]` resolve and follow across the tree; a missing target offers to create the file. No graph view.
- **External URLs** - copy the URL to the clipboard only; never launch a browser.
- **Task lists** - `- [ ]` renders as checkable boxes; Space toggles and writes the source back.
- **Tables** - aligned GFM pipe-table rendering; horizontal scroll when a table overflows.
- **Code highlighting** - fenced and indented code, syntax-highlighted; curated language set in v1 (AutoIt, C, C++, C#, Python, Markdown), more later.
- **Soft wrap** - word-boundary wrap to the pane width, per-view toggle; code and tables scroll horizontally instead.
- **Themes and config** - two or three built-in themes plus a config file for keybindings and defaults; colors resolve against the terminal palette.
- **Keybindings** - both vim-modal and modeless (CUA) keymaps, selectable in config; vim is the default. **Reversed in milestone 9:** one keymap, chords and cursor keys, no modes.
- **Undo/redo** - per-buffer linear history within a session, surviving view/edit toggles.
- **Session persistence** - session file records open files, layout, and cursor positions; no-arg `emi` restores it; explicit save/clear commands.
- **Frontmatter** - leading `---` YAML is detected and rendered as a distinct collapsible metadata block, editable in source mode.
- **Images** - placeholder only in v1: alt text plus a reveal-path key; inline preview via terminal graphics revisited later. **Revisited in milestone 8:** drawn inline over the kitty graphics protocol.
- **Math** - TeX (`$...$`, `$$...$$`) rendered as readable styled text; no external renderer.
- **Footnotes** - definitions at the document end with bidirectional jump between reference and definition.
- **Mouse** - wheel scroll, clicking links/checkboxes/tabs, dragging split borders; keyboard remains fully sufficient. **Milestone 10:** a drag, a double-click and a triple-click select in the editor. **Milestone 14:** the overlays take clicks and the wheel, a drag past the edge keeps scrolling, a drag after a double- or triple-click grows by words or lines.
- **Export** - standalone HTML in v1, and PDF by handing that HTML to a converter found on `PATH`.
- ~~**Diagnostics** - structural only: broken internal links, unclosed code fences, invalid tables, with a jumpable problem list. Spellcheck deferred. **Milestone 8:** spelling joins the list, through hunspell or aspell.~~ **Removed in milestone 12** at Shawn's ask, spelling with it.
- **Clipboard** - system clipboard in edit mode: paste, copy selection, copy the document.
- **Callouts** - Obsidian-style `> [!type]` blockquotes render as distinct callout blocks.
- **Embeds** - `![[note]]` and `![[note#heading]]` transclude inline, recursively, with a depth cap and a cycle guard.
- ~~**Command palette** - fuzzy palette over every action plus a `:` command line (`:w`, `:q`, `:split file.md`).~~ **Milestone 12:** the palette is gone at Shawn's ask; the `:` line stays and every command has a key.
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
- **Layout is its own layer (added Milestone 2).** `core/layout` turns the parsed rows into per-width display rows: it applies word-boundary soft wrap, marks rows that must not wrap (code, tables, rules, frontmatter) so `ui` pans them horizontally, and keeps a map from each display row back to its source line for the status line and diagnostics. `ui` and `app` talk to the layout, not to the raw document rows.
- **Parser.** comrak (0.56, `default-features = false`): GFM plus footnotes, tables, task lists, strikethrough, alerts/callouts, wiki links and math out of the box, and source positions on every node. Chosen over pulldown-cmark during Milestone 1 because it hands us a tree with offsets instead of an event stream to rebuild.
- **Semantic roles, not colors.** The renderer resolves roles (heading level, emphasis, code, link, blockquote, callout, table, metadata) through a theme to 16/256/truecolor based on terminal detection.
- **Buffer, view, session.** A buffer is a file, a view is a pane onto one, a session is open files plus layout plus cursor positions. Tabs and splits live on the same window tree, one view per leaf, one status bar and one tab bar per screen. **Milestone 21:** no boxes; each window has a title strip, a divider stands between two side by side, and the tab bar shows only while a tab has no window.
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
- Soft wrap interacts with search and diagnostics, whose line numbers should refer to stored bytes rather than display rows. Addressed in Milestone 2: search matches are computed per layout row and kept as char offsets within that row, and diagnostics scan the source text directly, so both report source lines.
- Column math is not byte math: wide characters and combining marks break naive widths.
- SGR 1006 mouse hit-testing and bracketed paste in edit mode are separate from normal key handling; a keystroke can be a paste.
- Checkbox auto-write has to interact correctly with the explicit-save undo model, or an auto-written toggle becomes an undo surprise.

## Development plan

Order is dependency order; a milestone is done when every task listed under it
is green.

### Standing gates (apply to every milestone)

- `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` all green at the end of the milestone and between commits.
- `tests/corpus.rs` (ignored by default; `EMI_CORPUS=<dir> cargo test --release --test corpus -- --ignored`) runs every pure stage over a directory of real markdown files. Run it over everything on the machine before declaring a milestone done; the 5040 files found on 2026-10-11 turned up a lexer panic the goldens could not.
- `README.md` reflects the current state; `ROADMAP.md` records what changed and why.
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

### Milestone 2 - Reading conveniences (DONE, 2026-10-10)

`core/layout` owns the per-width display model (word-boundary soft wrap plus a
logical-row map back to source lines); `ui` paints a `Layout` rather than raw
document rows, and `app` rebuilds it on resize or toggle. Rendering gained the
GFM remainder and frontmatter.

1. **DONE** Soft wrap: word-boundary wrapper on the display model, per-view toggle (`z`); code, tables, rules and frontmatter are marked `fixed`, never wrapped, and pan horizontally (`h`/`l`). Wrap default on.
2. **DONE** Tables: aligned pipe tables (per-column alignment, header divider) with column widths, marked fixed and horizontally scrollable.
3. **DONE** Outline: `o` opens a heading-index panel, Enter jumps to the heading and closes, `o`/Esc close; `[` / `]` step between headings (the plan's `]]` / `[[` was simplified to single keys when implemented).
4. **DONE** In-file search: `/` opens an incremental prompt, every match is highlighted live, Enter cycles, Esc closes; matches are computed over the layout row text (stored char offsets) and mapped through the layout.
5. **DONE** Frontmatter: comrak's `front_matter_delimiter = "---"` renders the leading YAML as a distinct metadata block; `f` collapses it to a one-line summary.
6. **DONE** Reading stats: `S` shows a word/character/line count and estimated reading time (200 wpm).
7. **DONE** Early diagnostics: `D` opens a jumpable problem list for unclosed code fences and table cell-count mismatches. comrak has no error channel, so these are heuristic and all `Severity::Warning`; parser-error and broken-link checking need the tree and stay in Milestone 3.
8. **DONE** GFM remainder: strikethrough, task lists (`- [ ]`/`- [x]` render as boxes, non-interactive until Milestone 4) and autolinks, with fixtures.
9. **Done when:** met - every task has green unit and golden tests; emi reads a long document comfortably. Global gate green (46 unit + 8 golden tests).
   - Documented caveat: a document whose first line is exactly `---` is parsed as frontmatter, so the thematic-break fixture uses `***`; a mid-file `---` still renders as a rule.

### Milestone 3 - Files, navigation, links, cross-file search

1. **DONE** Buffer list and tab bar; open, switch and close multiple files.
2. **DONE** Splits: window tree with one view per leaf, resize, focus moves with the view; status line per window, tab bar per screen.
3. **DONE** File browser: directory tree of the starting directory filtered to markdown, plus the fuzzy file picker.
4. **DONE** Link resolution: relative `.md` paths and `[[wikilinks]]` resolve against the tree; follow in the same view or a new tab/split; missing targets offer to create the file.
5. **DONE** External URLs: a copy-to-clipboard command; nothing ever launches a browser.
6. **DONE** Cross-file search: scan the tree, list hits by file and line, Enter opens at the match.
7. **DONE** Find and replace all across session files, with a preview and confirmation per occurrence.
8. **DONE** Diagnostics gain broken-link checking now that the tree exists.
9. **Done when:** multi-file navigation, link following and cross-file search all work and are golden- and unit-tested.

Keys added in Milestone 3:

| Key | Action |
| --- | --- |
| `Tab` / `Shift-Tab` / `1`-`9` | next / previous / select view |
| `x` | close the focused view |
| `Ctrl-W` `s` / `v` / `w` / `p` / `q` / `o` / `=` / `+` `-` / `>` `<` | split stacked / side-by-side, focus next / previous / close / keep-only / equalize, resize height / width |
| `Ctrl-B` / `Ctrl-P` | file browser / fuzzy file picker |
| `L` | link list; `Enter` follow in place, `v`/`s` follow into a split, `y` copy the target, `Esc` close |
| `Ctrl-F` | cross-file search; type to filter, arrows move, `Enter` opens at the line |
| `R` | find and replace all across open files; `Tab` cycles find/replace/list, `Space` ticks, `a` toggles all, `Enter` confirms |
| `D` | diagnostics, now including broken internal links |

The tree root is the directory of the first file opened; a config key can
override it later. Replace is literal and case-sensitive, only ever touches
files already open in the session, and writes only after an explicit
confirmation that names the occurrence and file count.

### Milestone 4 - Writing (DONE, 2026-10-10)

A file can be created, edited under either keymap, undone, saved and re-read;
the write path is pty-tested end to end.

1. **DONE** View/edit toggle over the same buffer; the rendered view always
   derives from the buffer's current text, never from disk.
2. **DONE** Vim-modal keymap (normal, insert, visual; core motions, operators,
   counts) and modeless CUA keymap; selectable by `--keymap` / `EMI_KEYMAP`,
   vim default.
3. **DONE** Undo/redo per buffer, bounded at 500 steps, surviving the toggle.
4. **DONE** Save model: explicit save (`Ctrl-S`, `:w`, `:wall`), modified
   indicator on both status lines, quit-with-unsaved-changes prompt naming the
   files, checkbox auto-write.
5. **DONE** Clipboard: copy and paste in the editor, and copy-rendered-output as
   ANSI or plain text.
6. **DONE** Task-list toggle with Space in the rendered view, writing back
   through the save model.

Keys added in Milestone 4:

| Key | Action |
| --- | --- |
| `i` `a` `I` `A` `o` `O` | enter insert mode (at or after the cursor, line start, line end, open line below/above) |
| `v` / `V` | visual / visual-line selection |
| `h j k l`, `0` `$`, `w b e`, `gg` `G` | motions |
| `d`/`c` + motion, `dd`, `cc`, `cw`, `x`, counted `x` | operators |
| `y` + motion, `yy` | yank; `p` / `P` paste after / before the cursor |
| `u` / `Ctrl-R` | undo / redo |
| `Ctrl-S`, `:` then `w` / `wall` | explicit save |
| `:q` / `:q!` | quit asking about changes / quit regardless |
| `:copy plain` / `:copy ansi` / `:copy source` | copy the rendered view or the raw source |
| `Space` (reader) | tick the first task checkbox in view; writes the file |
| `Ctrl-U` / `Ctrl-C` / `Ctrl-V` (modeless) | undo / copy / paste |

Milestone 4 changed two settled decisions, both recorded here because the
plan's wording no longer matches the code:

- **The keymap is a flag, not a config file.** Task 2 asked for "selectable in
  config", but the config format was still an open question then, so `--keymap`
  plus `EMI_KEYMAP` covered the same ground with no premature format decision.
  The format is settled since - TOML, `~/.config/emi/` - so milestone 5's file
  becomes another source for the same value.
- **The editor is not "Normal mode".** The plan's view/edit toggle implied the
  reader and normal mode were one state. They are not: `Mode::Reading` is the
  rendered document, and `Normal`/`Insert`/`Visual` are modes over the source.

Paste is the one place emi runs an external program, and the only exception to
"never shells out": no escape sequence returns clipboard *contents*. The reader
is a fixed table of known clipboard programs, run directly rather than through
a shell. Copying remains entirely in-band over OSC 52.

### Milestone 5 - Config, themes, command palette, session (DONE, 2026-10-10)

Config format **decided 2026-10-10**: TOML, at `$XDG_CONFIG_HOME/emi/config.toml`
falling back to `~/.config/emi/config.toml`, the same path on every platform.
The deciding factor was task 4, not the scalar settings: keymap remapping wants
nested tables (`[keys.normal]`), which a flat key-value format would have made
awkward. The session file is TOML too, and lives beside the config as
`session.toml`; XDG would put state under `~/.local/state`, but one directory on
one platform is simpler than two rules.

Precedence is settled: `--keymap` flag > `EMI_KEYMAP` > config file > built-in
default. The flag has to win or it is not a flag. A missing config file is not
an error - emi uses its defaults.

1. **DONE** Config file at that path: keymap, theme, wrap default, tab width,
   tree start directory. Unknown keys are an error naming the file and key, not
   a silent default; a missing file is fine.
2. **DONE** Themes: the role-to-color resolution with terminal color depth
   detection; a Catppuccin-style default, a light theme and a minimal theme
   that carries structure on weight instead of color.
3. **DONE** Command palette over a command table - 51 records, each with a
   name, a description and its key - plus the `:` command line. `F1` or
   `Ctrl-Shift-P` opens the palette; `F1` exists because not every terminal
   can send the chord, and a feature reachable only through a chord some
   terminals lack is not reachable.
4. **DONE** Keymap remapping through the config, `[keys.normal]` and
   `[keys.insert]`, each entry a key and a command *name* from the table.
5. **DONE** Session persistence: `session.toml` with the open files, the window
   layout and every view's cursor, scroll and wrap; no-arg `emi` restores it;
   `:save-session` and `:clear-session`.
6. **DONE** Two sessions can be different, settings change behavior, and every
   command is in the palette and in `CONFIG_EXAMPLES.md`.

Session shape, settled while building task 5: the window tree is **not** stored
as a tree. Each visible window is recorded as its rectangle, in fractions of
the screen, and `Window::from_leaves` works the shape back out of the
rectangles on restore. Fractions because a session saved on a wide terminal
has to reopen sensibly on a narrow one; rectangles rather than the tree because
the depth-first leaf order plus each leaf's place is all the shape there is,
and a serialized tree would have pinned the split ratios to a screen size that
no longer applies.

Three things found and fixed on review of task 5 before it was committed, all
of the same kind - code that existed and was tested in isolation but was not
reached, or was reached wrongly, from the path a user takes:

- **The restore was never wired in.** `restore_session` was written and unit
  tested, but startup only read the session's *file list* and opened it like a
  command line, so a no-arg `emi` came back with one window, no splits and
  every cursor at line 1. `main` now applies the session over the workspace
  and names any file that has gone missing on the status line.
- **Focus came back to the wrong pane.** The restore matched the saved active
  view by its *file*, so with two views on one file - the case splits exist for
  - it always landed on the first of them. It maps saved view to restored view
  instead, the same mapping the windows already used.
- **`:save-session` measured the wrong screen.** It passed the focused
  window's content rows as the screen height, which scaled every stored
  fraction by however far that one pane fell short of the screen.

A fourth, found by reading CI instead of the local suite: **`Theme::default()`
called `detect_depth()`**, so task 2's own test resolved RGB colors on a
terminal reporting truecolor and indexed ones on a terminal reporting eight,
and `make test` was green locally while CI had been red since task 2 landed.
`Default` is the dark theme at `Depth::TrueColor` now; detection stays at
startup, where it was already explicit and once.

And two in task 4's committed keybinding code, found the same way:

- **An uppercase key could not be bound.** `Key::parse` lowercased the whole
  name before reading it, so `Z = "stats"` bound lowercase `z` and quietly
  stole the wrap toggle. The reader binds `S`, `D`, `L`, `R` and `G` alongside
  their lowercase counterparts, so half the keymap was unreachable by the
  feature that exists to remap it. Case is now significant for a single
  character and still ignored for the words, and `shift-j` is accepted as
  another spelling of `J`.
- **An unknown command name was accepted.** `Bindings`' own documentation said
  a name that matches nothing is a parse error; nothing checked it, so such a
  binding loaded cleanly and did nothing when pressed. The check needs the
  command table, which lives above `core`, so `config::unknown_command` takes
  the list of names and `main` supplies it.

### Milestone 6 - Extended rendering

**Complete, and approved by Shawn on 2026-10-11.**

1. **DONE** Callouts: `> [!type]` blockquotes render as distinct blocks - a
   tinted bar and a bold title row, the body left as ordinary prose. comrak's
   `alerts` extension parses them, so the type is case-insensitive and
   `> [!WARNING] Read this first` overrides the title; a type comrak does not
   know stays an ordinary blockquote showing the author's text as written.
   The bar is `▌` rather than an icon, because a glyph that says "warning"
   lives in the ranges terminals disagree about the width of and
   wide-character column math is milestone 7's. Ten palette slots, five
   kinds by bar and title, in all three themes.
2. **DONE** Embeds: a paragraph holding nothing but `![[note]]` transcludes
   that file behind a ┊ gutter, `![[note#Heading]]` takes one section (the
   heading and everything under it, up to the next heading at that level or
   above). comrak does not parse the syntax at all, so emi matches it itself,
   and only on a paragraph of its own: a document transcluded into the middle
   of a sentence is not a thing a document can mean. Four levels deep,
   guarded against a file embedding itself directly or around a loop. Every
   embedded row claims the directive's source line, because those rows are
   not in this file and that is the only line in it they can honestly point
   at. A failure says so on the page; a directive that rendered as nothing
   would look like a hole in the document.
3. **DONE** Footnote navigation: `F` jumps between a reference and its
   definition, in both directions, from the first footnote at or below the
   top of the pane.
4. **DONE** Math: `$x$` inline, `$$...$$` on its own fixed rows so a formula
   pans rather than wrapping into a different formula.
5. **DONE** Image placeholders: `M` walks the images, puts each placeholder
   at the top of the pane and names its target. Inline preview stays
   deferred.
6. **DONE** Code syntax highlighting: a table-driven lexer. The v1 set was **settled 2026-10-10** - AutoIt (`.au3`), C, C++, C#, Python, Markdown - and **grew on 2026-10-11** by Rust, shell, JSON, TOML and YAML, which is eleven languages and the same one scanner. Each is a table rather than code, which is what made the second five an afternoon rather than a milestone. Five token roles - keyword, string, comment, number, meta - and everything else in a block keeps `CodeBlock`, so a block that fails to highlight degrades to the plain look rather than to nonsense. A fence naming a language emi does not know keeps that plain look too; guessing would paint Go's `func` as an identifier and leave its backtick raw string running to the end of the block. Rust was the example here until it joined the set, and it is the reason the scanner grew a character literal that holds exactly one character: a lifetime shares the quote, and an unterminated literal would have painted the rest of the file as a string.
   Two things went differently from the plan. Markdown is lexed by its own line lexer and **not** by comrak: what a markdown fence shows is source, and comrak hands back an AST whose inline text is already unescaped and reordered, so painting the source from it would mean mapping every span back to a column it no longer records. A line lexer is exact, and it is the only one of the six that paints with markdown's own roles. Under one rule: an inline construct paints whole, delimiters included, and so does a heading line, while a block gutter - a bullet, a number, a quote bar, a task box - paints only its marker and leaves its text to be lexed.
   A fence inside the markdown fence is **not** highlighted as whatever it names. Its own fence lines paint as meta and its content stays plain code, because the reader is being shown a markdown document and lexing its example as C would leave no way to see where the example stops and the document resumes.
7. **DONE** Export: standalone HTML with embedded styles, and PDF by handing that HTML to a converter, **settled 2026-10-10**. `:export-html` writes `notes.html` beside `notes.md`, overwriting it the way every other markdown-to-HTML tool does and naming it in the status line. `:export-pdf` writes the same HTML to a temp file and runs the first converter it finds on `PATH`; with none installed it keeps the HTML as `notes.html` and names the four it looked for. `export.pdf_command` replaces the probe with a template taking `{html}` and `{pdf}`, and a configured command that is missing is an error rather than a reason to fall back: setting it was the act of choosing. No new Rust dependency.
   Three decisions the plan did not settle. **The export re-parses**, which `render_out` deliberately does not: an exported file goes to someone else, and a reader of it wants `<h1>`, `<ul>` and `<a href>` rather than a transcript of a terminal screen. Rows of styled spans would have been a screenshot in HTML's clothing. The cost is that a quirk of the reading is not necessarily a quirk of the export, so both read the same comrak options, every construct has an export test, and a code block is painted by the milestone 6 lexer through comrak's own highlighter hook rather than by anything second.
   **An embed expands**, seamlessly and with no gutter: the reader transcludes the note, so an export showing the directive would be a different document, and a gutter saying "this came from elsewhere" is only useful to someone who can go and look. A failure comes out as the same bracketed text the reader shows.
   **The page carries the theme being read in,** so a dark theme exports a dark page. Switching silently to the light palette would be the friendlier PDF and the more surprising program; `theme = "light"` is one line and is the answer for paper. **Confirmed by Shawn on 2026-10-11:** export what is on screen, and no hidden rule to learn.
   typst was in the settled probe order and is gone from it: it compiles its own markup and cannot read HTML at all, so probing for it would only ever have found a tool that could not do the job. The order is weasyprint, a headless chromium under any of its packaged names, wkhtmltopdf, then pandoc, which is last because it is the one converter that throws the embedded stylesheet away and re-typesets through LaTeX.
8. **DONE.** Each construct has fixtures and golden screens, and the exports produce valid files: the HTML is tag-balanced and standalone under test, and the PDF path is tested through a stand-in converter rather than against whatever happens to be installed on the machine running the suite.

### Milestone 7 - Polish, mouse, hardening, docs

**Complete, and approved by Shawn on 2026-10-11.** The last milestone in the
plan; what follows it is a conversation, and the open items below are its
agenda.

1. Mouse: wheel scroll, click links/checkboxes/tabs, drag split borders, SGR
   1006. **Started 2026-10-11.** Done: capture (crossterm's turns on SGR 1006
   among the older encodings, which is what carries a column past 223), the
   wheel scrolling whatever the pointer is over without taking the focus, a
   click focusing a window, and a click on the tab bar selecting that tab.
   `mouse = false` in the config turns the whole thing off, because while emi
   holds the mouse the terminal's own click-and-drag selection is emi's
   instead - Shift-drag still gets it back in most terminals, and `:copy` and
   `y` never needed the mouse.
   A click on a link follows it and a click on a checkbox ticks that one -
   the one clicked, where `Space` has to take the first in view because the
   reader has no cursor to mean "this one". A click on prose does nothing but
   move the focus, deliberately: there is nothing a heading or a word of
   prose can do, and inventing something would be a surprise.
   A click in the editor puts the cursor where it landed, through
   `edit::char_at_column` - the inverse of the `display_column` the caret is
   painted with, so either half of a wide character and anywhere inside a tab
   land on that character.
   **Done 2026-10-11.** A press on a split's border takes hold of it and the
   pointer carries it, clamped the same way `Ctrl-W <` is, so a drag cannot
   squeeze a pane to a sliver.
   It needed a border to drag, and emi drew none: two side-by-side panes were
   adjacent, so prose filling both widths read as one document
   (`...well past theits pane and keeps...`). **Settled by Shawn 2026-10-11:**
   a `\u{2502}` column between them, which is what vim, tmux and helix all
   draw. It costs a column, and only appears where both panes keep at least
   two columns afterwards - at three columns a border takes the column a
   nested split needed, which the window tree's own invariant test caught.
   Stacked panes get nothing: each one ends in its own status line, which
   separates them more firmly than a rule would. An overlay swallows the mouse entirely for now; clicking an
   outline entry or a picker row to choose it is the obvious next thing after
   the document itself.
2. Large files: lazy parse or re-lex watermark so a hundred-thousand-row
   file stays responsive; a damage-pass over premature rendering. **Done
   2026-10-11, by measuring first.** Release build, a 48,000-line, 1.9MB
   file: render 39ms, layout 59ms, and 52ms for every character typed in the
   editor. And a case the task did not name that was four times worse - a
   two-thousand-line note with a thousand wikilinks, half to nothing, in a
   tree of three hundred files, at 197ms a character, because the
   broken-link pass walked the tree once per missing link.
   Two fixes, each its own commit. `links::Tree` scans the tree once, lazily,
   for every link resolved against it: 197ms to 5.8ms. And the damage pass
   the task asked for, as a `stale` flag on the buffer: an edit no longer
   renders anything, because the editor paints the source, and the rendered
   document is rebuilt when something is about to read it - a reader view on
   the next frame, an overlay, a copy, an export, or `Esc` back to the
   reader. 52ms to 7.5ms a character, and what is left is the source
   layout, which the editor is painting and cannot wait for.
   The lazy parse and the re-lex watermark were not needed and are not
   built. A hundred-thousand-row file renders in about 80ms when it is
   wanted, which is once on open and once on leaving the editor; making
   that incremental would be a second markdown parser, since comrak has no
   incremental mode, for a wait a reader meets twice.
3. Correctness passes: wide characters and combining marks, CRLF files,
   non-UTF-8 error path, resizing from tiny sizes, terminal restoration on
   exit and signals. **Mostly done 2026-10-11**, in three commits. What the
   sweep found: a CJK document showed one character and stopped, a selection
   over wide or tabbed text sat beside the text it covered, a panic left the
   terminal in raw mode on the alternate screen, and emi panicked outright on
   a terminal reporting no columns. What it found already correct: CRLF
   reading, the non-UTF-8 error path (a message naming the file, exit 1), and
   every size from 1x1 up.
   **Signals settled 2026-10-11:** `signal-hook`, which costs no new crates
   because crossterm already depends on the same version for its own event
   reading. SIGHUP, SIGINT, SIGQUIT and SIGTERM restore the terminal and exit
   with the conventional 128 plus the signal number. The restoring happens on
   a thread rather than in the handler, where writing an escape sequence
   allocates and `tcsetattr` would take a mutex the main thread may be
   holding. Ctrl-C was never affected: raw mode turns off `ISIG`, so the
   terminal delivers it as a key.
   Still open under this task: **a ZWJ emoji sequence** still takes
   one cell per emoji rather than one per cluster, which needs grapheme
   segmentation rather than character widths; terminals disagree about these
   so thoroughly that matching any particular one is a choice rather than a
   fix. **Closed in milestone 8, task 5:** clusters, drawn as kitty draws
   them.
4. Docs: real `MANUAL.md`, finished `README.md`, `ROADMAP.md` current,
   `HANDOFF.md` ready for the next builder. **Done 2026-10-11.** `MANUAL.md`
   describes every key, command, overlay, setting and rendering rule, and
   `tests/manual.rs` fails if a command in `Command::TABLE`, a key the table
   lists, a highlighted language or a command-line flag has no line in it -
   which is what "the manual matches the binary" can mean mechanically.
   Written from the dispatchers rather than from memory, which caught one
   thing worth writing down: in the picker and the cross-file search, letters
   are filter text, so `j` and `k` do not move there and only the arrows do.
5. Release profile and a `cargo install` path that works from a clean
   machine. **Done 2026-10-11.** `[profile.release]` turns on LTO, one
   codegen unit and symbol stripping: 3.49MB to 2.17MB, and a panic still
   says its file and line through the hook, which does not need a symbol
   table. Panics keep unwinding so the terminal guard's `Drop` runs as well.
   `make install` no longer depends on `build`: it copies the binary and
   refuses, with a message, if there is none. `sudo make install` used to
   compile as root and leave a `target/` the user could not write to, which
   is how this repository's own came to be root-owned for two milestones.
   The clean-machine path is `git clone` then `cargo install --path .`,
   verified against a fresh clone of the committed tree.
6. **Done when:** the manual matches the binary, the test gate is green from
   a clean build, and a fresh `cargo install` runs. **Met 2026-10-11:** the
   manual is checked against the command table by a test; CI builds and runs
   the gate from a clean checkout on every push; and `cargo install --path .`
   from a fresh clone of `a254f27` produced a 2.17MB binary that opened a file.

### Milestone 8 - Deferred features, a dependency refresh, hardening

**Complete, and approved by Shawn on 2026-10-11.** The pictures were
looked at in a kitty window on 2026-10-12, over `samples/photo.md`, and
draw correctly.

**Started 2026-10-11**, the day milestone 7 was approved. The handoff offered
four directions and Shawn took three: the features the plan deferred, the
hardening the open items describe, and the ratatui upgrade the parser note
has carried since milestone 1. More languages were offered and not taken.
Order is risk order: the upgrade first, while the goldens are a clean
baseline and before any new code is written against the old API; then the
two small features; then the one large one; then the hunt.

1. Dependency refresh: ratatui 0.29 to 0.30. The 0.30 line rebuilt the crate
   around `ratatui-core`; what reaches emi is a `Backend::Error` associated
   type (`TestBackend` is now infallible, the crossterm backend still `io`),
   `Style` no longer being `Styled`, and `unicode-width` no longer pinned to
   exactly 0.2.0 by ratatui itself, which is the only reason emi pins it.
   Loosen the pin if the goldens hold under 0.2.2 and keep it if they move:
   a width table is a rendering decision and changing one is its own commit.
   crossterm stays at 0.29, the newest, and signal-hook stays on crossterm's
   0.3. **The gate is the goldens unchanged**; an upgrade that moves a
   screen has changed something it was not asked to.
   **Done 2026-10-11.** Nothing in emi needed changing: it uses `Rect`,
   `Buffer`, `Terminal`, the style types and `TestBackend`, none of which
   moved. With `default-features = false` and only `crossterm` on, which is
   all emi uses, 85 crates compile where 83 did, and the upgrade removed
   two duplicates 0.29 had carried: a second crossterm (0.28, ratatui's
   own, beside emi's 0.29) and a second unicode-width (0.1 beside 0.2).
   The pin is loosened to `0.2`; every golden holds under 0.2.2.
2. Regex in-file search. `/` takes a regular expression, case-insensitive as
   the literal search was; `regex-lite`, which is one crate with no
   dependencies and leaves out backreferences and look-around, neither of
   which a document search needs. A pattern that does not compile - which is
   every pattern between typing `(` and typing `)` - is searched literally
   and the status line says so, so the incremental highlight keeps working
   while the pattern is half-typed. The cross-file search stays literal: it
   is a live filter over every file in the tree, a half-typed `.*` over five
   thousand files is a different cost, and its hits are listed rather than
   highlighted. `R` replace stays literal for the same reason it was: the
   preview shows what will change, and a regex replacement with captures is
   a feature in its own right rather than a flag on this one.
   **Done 2026-10-11.** One `search::Pattern` serves both matchers - the one
   over the source lines that counts and jumps, and the one over each drawn
   row that highlights, which used to be a second copy of the substring
   search inside the painter. The literal fallback is the query escaped and
   compiled by the same engine. Empty matches are dropped: `a*` matches
   nothing at every position, and nothing is not a match anyone can see.
   One thing regex-lite does not do: fold case outside ASCII, so `école`
   no longer finds `École` where the substring search did. Measured before
   deciding: the full `regex` crate with `unicode-case` is 570KB and two
   more crates on a 2.1MB binary, and 1MB with its `perf` features;
   regex-lite is 78KB and no crates. A test records the limit so the swap,
   if ever wanted, is one dependency line and one `use`.
3. Spellcheck, in the diagnostics. The checker is a program on `PATH`, the
   way the PDF converter is: `hunspell -l` first, then `aspell list`, each
   reading words on stdin and printing the ones it does not know; a
   `spell_command` in the config replaces the probe and, like `pdf_command`,
   is an error if it is not installed; `spell = false` turns the pass off.
   Only prose is checked - plain, emphasized, strong, struck and linked text,
   headings, quotes, callouts, list and table text, footnotes - and never
   code, math, a URL, frontmatter, or the inside of an embed, whose problems
   belong to its own file. Each misspelling is a diagnostic naming the line
   and the word, so `D` lists them and `Enter` jumps, with the structural
   problems and broken links in line order as before. The checker is spawned
   over the words emi has not asked about yet, with the answers kept per
   word, so the first pass over a document costs one process and a freshen
   that adds no new word costs nothing. A word list at
   `~/.config/emi/words`, one per line, is read at startup and `a` in the
   diagnostics overlay appends the selected word to it. No squiggles, no
   suggestions: the question deferred was "which words are wrong", and that
   is what is answered.
   **Done 2026-10-11.** `core::spell`: a tokenizer, a probe, a per-word
   cache and the word list. Measured first: hunspell spawns in 13ms and
   answers twenty thousand words in 52ms, so the cache is for the edit loop
   rather than for the first pass. The tokenizer's skips are the design:
   a whitespace chunk holding a digit, `/`, `\`, `@`, `:`, `_`, `#`, `&`,
   `=` or a `.` with a letter after it is a path, a URL, a version, an
   email or an identifier and is skipped whole; a word of one letter, all
   capitals, or with a capital inside it is an acronym or a name and is
   skipped too. The checker is asked about words, one per line, never
   text, so what it reports is a word emi sent and can place on a line.
   The problems list's title names the checker, or says `no hunspell or
   aspell on PATH`, or carries the error a configured one produced: a
   list with no spelling problems reads the same whether the words are
   right or nothing looked at them. A checker that fails is reported once
   and not asked again. Checked in a pty against the real hunspell: ten
   problems on a planted file with the code, the URL, the math, the
   acronym and the camel-cased name all left alone; `a` writing the word
   list; `spell = false`; a `spell_command` that is not installed; a
   dictionary that is (`-d en_GB`) and one that is not (`-d xx_YY`, whose
   hunspell error lands in the title); and an empty `PATH`.
4. Inline images, over the kitty graphics protocol. **Shawn's terminal
   speaks kitty's protocol**, settled 2026-10-11, so that is the one built;
   sixel and iTerm2 are a different transport behind the same reservation
   and can follow if wanted. `images = "auto"` (the default), `"kitty"` or
   `"off"`: auto means `TERM=xterm-kitty`, `KITTY_WINDOW_ID`, a
   `TERM_PROGRAM` of WezTerm or ghostty, or `KONSOLE_VERSION`, and never
   under tmux, which does not pass the sequences through without a
   configuration emi cannot see. The layout keeps the placeholder row as the
   caption, so `M` and the alt text still work, and reserves rows under it
   sized from the file's pixel dimensions and the terminal's cell size,
   capped at half the pane's height and its full width; a terminal that
   reports no pixel size gets the placeholder alone. After ratatui draws a
   frame, every placement is deleted and each visible reservation is placed
   by image id with the protocol's column and row count, so the terminal
   scales, and a crop for the rows the scroll has taken off the top. An
   image is transmitted once per path and again if the file's mtime moves.
   PNG and JPEG, decoded by the `image` crate with only those two decoders
   on; a file that is missing or will not decode stays a placeholder that
   says why, as an embed failure does. The goldens freeze the reservation
   rows and a unit test freezes the escape bytes; the picture itself can
   only be checked by eye in a kitty window, and was.
   **Built 2026-10-11; the picture itself is for Shawn's kitty window to
   confirm.** Three pieces. `core::images` decodes each file once, keyed by
   path and mtime, to at most 1024 pixels a side; a PNG that needed no
   scaling is kept as the file and sent as one, a quarter of the bytes of
   its pixels. `core::layout::ImagePlan` is what the layout needs to
   reserve rows - the cell size, a row cap, and each picture's pixel size
   by target - and `Layout::build_with_images` puts empty `fixed` rows
   under the placeholder, claiming its logical row and source line, so
   every row below a picture is placed relative to it and the scroll
   math, the search and the task toggle need nothing. `ui::kitty` is the
   bytes: transmit by id in 4096-byte base64 chunks, place by id into a
   column-and-row box the terminal scales into, crop by pixel rectangle
   for the rows the scroll has taken, delete all placements and place
   again only when the set of them changed. Base64 is twenty lines rather
   than a crate.
   The app reads the cell size from the window size before the layouts
   that depend on it, which it did not at first: read after, the first
   frame had no picture and the second did. A placement is skipped under
   an overlay and cropped above a prompt row; the editor shows the source
   and has none. The cost: the `image` crate with only its PNG and JPEG
   decoders on, sixteen crates, and 480KB on the release binary
   (2.29MB to 2.76MB) once the decoders are linked. Driven in a pty with
   a pixel size set on the window: the first frame transmits and places,
   a scroll re-places without re-sending, `D` deletes the placement and
   `Esc` restores it, a split places the same id in both panes.
5. Hardening. The three open items: a ZWJ emoji sequence occupies one
   cluster's width rather than one cell per member, by grapheme
   segmentation - `unicode-segmentation` is already in the tree through
   ratatui - with the editor's cursor moving by cluster to match; the
   embedded files are cached by path and mtime across renders; links inside
   embedded content stay uncollected, deliberately, as recorded. Then the
   corpus over everything on the machine and a pty session over real files,
   with each defect found committed on its own.
   **Done 2026-10-11.** The ZWJ fix is three loops that counted characters
   now counting grapheme clusters: the painter writes a cluster into one
   cell, the word breaker cuts between clusters, and the editor's column
   math and `h`/`l` step over a cluster rather than into it. The width
   table had the answer all along - unicode-width gives a ZWJ sequence
   the width of one emoji, but only when asked about the whole string -
   so the fix needed no table of its own, and `unicode-segmentation`
   was already compiled for ratatui. The two wide goldens that reach the
   new fixture line moved, as meant. Terminals still disagree; emi draws
   what kitty draws, and the pty's emulator, which draws six columns,
   shows the tail of a family overwritten - which is what such a
   terminal would show.
   The embed cache was measured and not built: twenty embeds of two
   thousand lines render in 9.7ms, the same text flat in 12.1ms, and
   reading the twenty files takes 89 microseconds, under one percent of
   the render. A cache would save nothing anyone could notice and would
   need an mtime check that costs about what the read does. The
   measurement stays in `md.rs` as an ignored test.
   The corpus, with two stages added for this milestone (the spelling
   tokenizer over every document, and the picture reservation over every
   document naming an image), ran clean over 3555 files and 43MB in 16
   seconds. The pty session: the regex search and its literal fallback
   over the README, `D` over the README with the real hunspell (thirty
   words, every one a term the README uses and the dictionary lacks),
   the family emoji under the editor's caret, and the pictures as task 4
   describes.
   **One defect found by the pty and fixed on its own, 2026-10-11:** the
   editor's `G` read its count as a distance. The motion table gave every
   motion a default count of one, so a bare `G` went down one line and
   `16G` went down sixteen, landing on line 17. `gg` had always read its
   count as a line number; `G` now does the same - the last line with no
   count, line N with one - and the operators pass the raw count through,
   so `dG` deletes to the end and `d3G` to line 3. Only `G` could tell a
   typed count from the default, so only `G` changed; every repeating
   motion already treated zero as one.
6. Docs: `MANUAL.md` for the new keys, commands and settings (the manual test
   enforces the command and flag half), `README.md`, `CONFIG_EXAMPLES.md`,
   `HANDOFF.md` rewritten, this file closed.
7. **Done when:** the gate is green, the goldens moved only where a task
   meant them to, the corpus is clean, and each of the four features has
   been seen working in a terminal rather than only in a test.
   **Met 2026-10-11.** The gate: 562 unit tests, 33 golden functions over
   110 snapshots, 4 manual checks. The goldens that moved: `images.*`,
   new, and `wide.60x20` and `wide.80x30`, for the fixture line the
   grapheme fix added. The corpus: 3555 files, clean. Seen working in a
   terminal: the regex search, the spelling, the family emoji, the `G`
   fix - and the pictures as escape sequences in a pty, which is as far
   as a pty can see; the picture itself is for Shawn's kitty.

Keys and settings added in Milestone 8:

| Key / setting | Action |
| --- | --- |
| `/` | now a regular expression; a pattern that does not compile is searched literally |
| `a` (diagnostics) | add the selected misspelling to `~/.config/emi/words` |
| `spell`, `spell_command` | spellcheck on or off; a checker command replacing the probe |
| `images` | `auto`, `kitty` or `off` |

### Milestone 9 - One keymap: no modes, no vim

**Started 2026-10-11.** Shawn, on using the binary: "the keybinds aren't
sane. I think that's due to the VI motions and the modal editor mode. Let's
rip that out and stick cursor keys, sane CTRL keys, etc." The vim keymap,
the three editor modes, the counts and operators, `--keymap`, `EMI_KEYMAP`
and the `keymap` setting all go. What is left is one keymap, chosen by
Shawn from two offered the same day: chords and the cursor keys only, with
no letter shortcuts anywhere - not even in the reader, which never takes
typing. The alternative, letters as reader-only extras, was declined.

The table. Everywhere: `Ctrl-Q` quit (asking about unsaved changes),
`Ctrl-S` save, `F1` or `Ctrl-P` the palette, `:` the command line, `Ctrl-O`
the file picker, `Ctrl-B` the browser, `Ctrl-PgDn`/`Ctrl-PgUp` next and
previous tab, `Alt-1`..`Alt-9` that tab, `Ctrl-W` close the window,
`Alt-S`/`Alt-V` split below and to the right, `F6`/`Shift-F6` next and
previous window, `Esc` close whatever is open. In the reader: the arrows,
`PgUp`/`PgDn`, `Home`/`End` scroll and `Left`/`Right` pan; `Tab`/`Shift-Tab`
also switch tabs; `Enter`, `F2` or `Ctrl-E` edit the source at this line;
`Ctrl-F` find, `F3`/`Shift-F3` next and previous; `Ctrl-G` search every
file; `Ctrl-R` find and replace; `Ctrl-T` the outline; `Ctrl-L` the links;
`Ctrl-D` the problems; `Alt-Up`/`Alt-Down` previous and next heading;
`Alt-W` wrap; `Alt-F` frontmatter; `Alt-I` image path; `Space` ticks the
first checkbox in view. In the editor, which has one state: typing inserts;
`Enter`, `Tab`, `Backspace`, `Delete`; the arrows, `Ctrl-Left`/`Ctrl-Right`
by word, `Home`/`End`, `Ctrl-Home`/`Ctrl-End`, `PgUp`/`PgDn`; `Shift` with
any of those selects; `Ctrl-A` selects all; `Ctrl-C`, `Ctrl-X`, `Ctrl-V`
copy, cut, paste (the line, with nothing selected); `Ctrl-K` deletes the
line; `Ctrl-Z`, `Ctrl-Y` undo, redo; `Ctrl-F` finds in the source and moves
the cursor; `Esc`, `F2` or `Ctrl-E` return to the reader. Statistics, the
footnote jump, export, copy-rendered and window resizing are palette and
`:` commands, and a `[keys.reader]` or `[keys.editor]` table can put any
of them on a key.

Two collisions in the first draft, resolved here rather than discovered
in a terminal: `Alt-Down` was both "split below" and "next heading" (the
splits moved to `Alt-S`/`Alt-V`), and `Tab` was both "next tab" and "insert
a tab" (in the editor it inserts; `Ctrl-PgDn` switches from anywhere).
Chords that terminals cannot send reliably - `Ctrl-Shift-anything`,
`Ctrl-digit`, `Ctrl-Tab` - are not used. `Ctrl-Z` is used: raw mode turns
off `ISIG`, so the terminal delivers it as a key rather than a suspend,
which the earlier worry about it did not account for. `Ctrl-H`, `Ctrl-I`,
`Ctrl-J` and `Ctrl-M` are Backspace, Tab, Enter and Enter to a terminal and
are not used either.

1. The editor has one state. `Mode` is `Reading` or `Edit`; a selection is
   an anchor, grown by `Shift` with a movement key and dropped by a movement
   without it; typing, `Backspace`, `Delete` and paste replace a selection,
   as every CUA editor does. The vim dispatchers, `Pending`, the counts and
   the operators go, with the tests that drove them rewritten for the keys
   that replace them or dropped where the thing they tested is gone.
   `Ctrl-F` in the editor is new: the search bar, over the source lines,
   moving the cursor to each match.
2. The reader's keys, the global chords, and `Esc` meaning "close this",
   never "quit". The `Ctrl-W` prefix goes; `Ctrl-W` closes the window.
   The window resize keys become commands (`taller`, `shorter`, `wider`,
   `narrower`), reachable from the palette and by rebinding.
3. The config and the command line: `keymap`, `--keymap`, `EMI_KEYMAP`,
   `:keymap-*`, `:yank-line` and `:paste-before` go; `cut`, `select-all`,
   `delete-line`, `find-next`, `find-previous` and the resize commands
   arrive; `[keys.normal]`/`[keys.insert]` become `[keys.reader]`/
   `[keys.editor]`, with the old names accepted as aliases so a config file
   written for milestone 5 still loads. (A saved session never recorded
   the editing mode, so nothing there needed migrating.)
4. The goldens: the editor's status line says `EDIT`, or `SELECT` with a
   selection; `edit.visual*` become `edit.select*`; `edit.normal` goes.
5. Docs: MANUAL, README, CONFIG_EXAMPLES, `usage()`, HANDOFF, this file.
   The manual test's flag list drops `--keymap` and `EMI_KEYMAP`.
6. **Done when:** the gate is green, every key in the table above does what
   it says in a pty, and nothing in the binary answers to a bare letter
   outside a text field.

**Built 2026-10-11, the same day it was asked for, and approved by Shawn
as built on 2026-10-12.** What the build settled, beyond the table:

- **A selection is CUA-shaped**: from the anchor to the cursor, stopping
  short of the character under the cursor, which is what a selection drawn
  with Shift and an arrow is everywhere else; vim's inclusive selection
  went with vim. Typing, Backspace, Delete and paste over a selection
  replace it, in one undo step. The status line says `SELECT` while one
  exists.
- **Esc closes, never quits.** In the reader with nothing open it does
  nothing at all. `Ctrl-Q` is the only quit key and asks; the prompt takes
  `s` to save all and leave, `q` to leave anyway, anything else to stay.
- **In the editor a colon is a colon.** The command line is the reader's
  and the palette's. The chords that work everywhere work in the editor
  too, so an overlay can be opened over the source.
- **A closed search bar keeps its search**, so `F3` carries on; the
  highlight goes with the bar. In the editor a match is where the cursor
  goes; in the reader, where the window scrolls.
- **`Ctrl-C` and `Ctrl-X` with nothing selected take the line**, and a
  line copied that way pastes as a line.
- **Only `G` had read its count as a distance**, and `G` is gone; nothing
  else in the editor ever took a count.
- **The chords a terminal cannot send reliably are not used**, and one
  that is used turned out not to arrive either: `Shift-F3`, which a
  terminal without the kitty keyboard protocol encodes as the same
  sequence as a cursor-position report, and crossterm reads as the
  report. So emi now asks the terminal for the kitty keyboard protocol
  at startup when it has it (kitty, Ghostty, WezTerm, foot), under which
  every modified key is unambiguous - `Shift-F3`, `Shift-Tab`, a lone
  `Esc` - and says in the manual that `:find-previous` is the fallback
  elsewhere.
- **The pty driver sent an escape sequence a byte at a time** with a
  pause between, and crossterm read a lone `Esc` and then typed brackets:
  every arrow, `End` and function key in every earlier pty session had
  been that. Fixed in `tools/pty_screen.py`, which also learned `S-`,
  `A-` and `C-` prefixes and the function keys. The milestone 8 caret walk
  over the family emoji was redone with the fixed driver and held.
- **A help key, asked for by Shawn after the first build: `Ctrl-?`.**
  The overlay shows the same key tables `--help` prints, from one
  constant, and a test holds every key in the command table to it. The
  chord is `?` under the kitty keyboard protocol; a terminal without it
  encodes `Ctrl-?` as Backspace and `Ctrl-/` as the control byte 0x1f,
  which crossterm reports as `Ctrl-7`, so all three open it.
  `samples/photo.md`, with a real photograph beside it, was added at the
  same time for Shawn's look at the pictures.
- Checked in the pty, with the fixed driver: a run of letters in the
  reader moving nothing; `Down`, `End`, `Home`; `Enter`, typing, `Esc` and
  the rendered result; `Shift-Left` three times, `SELECT`, `Ctrl-X`,
  `Ctrl-V`; `Ctrl-Q`, the prompt, `Esc` and `s`; `Ctrl-F`, `Esc`, `F3`;
  `F1`, `Alt-W`, `Alt-Down`; two files with `Ctrl-PgUp` and `Alt-1`;
  `Alt-V`, `F6`, `Ctrl-W`; `Ctrl-Right`, `Ctrl-End`, `Ctrl-A`, `Delete`,
  `Ctrl-Z`; and every overlay chord.

### Milestone 10 - The mouse selects text

**Started 2026-10-12**, the day milestones 8 and 9 were approved. The
handoff's first item after the keymap: the editor has one state and a
selection is an anchor, and a mouse that can place the cursor but not drag
one out is the obvious gap. Nothing else moves in this milestone; it is
small by design, so it can be approved the day it is built.

What the mouse does in the editor when this is done: a press places the
cursor and drops any selection, as it does now; a drag from that press
selects from where the press landed to wherever the pointer is, scrolling
the pane when the pointer is pulled past its top or bottom row; releasing
ends the drag and leaves the selection standing, so `Ctrl-C` and `Ctrl-X`
take it and typing replaces it; a press and a release on the same cell
select nothing; a double-click selects the word under the pointer, and a
third click the line; a click with `Shift` held extends the selection to
the click, as `Shift` with an arrow does. In the reader nothing changes:
there is no cursor to drag, a click still follows a link, ticks a checkbox
or moves the focus, and a drag on prose still does nothing. The border drag
from milestone 7 keeps working beside the new one.

1. The drag. `App::drag_border` becomes a `Drag` with two arms, a border
   and a text drag; the text arm records the view and the cursor the press
   landed on. `dispatch_mouse`'s press arm starts one when the click was in
   an editor, the drag arm moves the cursor to the pointer - through the
   same `char_at_column` arithmetic the click uses, clamped to the pane's
   rows and the line's end - and sets the anchor at the press cursor the
   first time the pointer moves off it, so a press that never moves selects
   nothing. A pointer above the pane means the row above the scroll, below
   it the row below the last, and `ensure_cursor_visible` turns that into a
   scroll, so the pane follows a drag past its edge as long as the pointer
   keeps moving, which is when a terminal sends drag events. The release
   arm ends either kind of drag; an overlay opening mid-drag ends it too,
   as it already does the border's.
   A defect found while reading for this: `click_in_editor` calls
   `set_cursor`, which leaves the anchor alone, so a plain click with a
   selection standing moved the cursor and kept the anchor - it extended
   the selection rather than dropping it, which no editor does. The click
   drops it, and `Shift` with the click is what keeps it.
2. Clicks that count. `App::register_click(column, row, now)` returns how
   many presses have landed on the same cell within the double-click
   interval, since crossterm reports presses and not counts; it takes the
   time as an argument so a test can hand it one. Two select the word under
   the pointer - the run of the same `word_class` around the click, so a
   double-click on whitespace takes the whitespace, and one on `.` takes
   the punctuation run, as `Ctrl-Left` and `Ctrl-Right` would carve it -
   through a new `edit::word_bounds`; three select the line, newline
   included, so that `Ctrl-X` on a triple-click takes the line out whole.
   A fourth press starts over at one. A drag that follows a double-click
   extends from the word's anchor by character, not by word: the by-word
   extension is a refinement that costs state for a gesture nobody has
   asked for.
3. `Shift` with a press extends. The anchor is set where the cursor is if
   there is none, and the cursor goes to the click. This arrives only where
   the terminal passes a shifted click through: kitty, Ghostty and most
   others keep `Shift` for their own selection, which is the escape hatch
   the manual already documents, so the feature is one arm and a sentence,
   not a promise.
4. The pty driver learns the mouse: `M:<kind>:<col>:<row>` tokens, where
   the kind is `press`, `drag`, `release` or `shift`, written as SGR 1006
   sequences the way a terminal writes them, so a drag can be checked on a
   screen and not only in a unit test.
5. Docs: MANUAL's mouse section and the editor's key table gain the
   gestures; README's mouse paragraph and CONFIG_EXAMPLES' note on
   `mouse = false` are reworded, since the reason that note gave for turning
   the mouse off - selecting text with it - is now a reason to leave it on;
   this file's feature list; HANDOFF.
6. **Done when:** the gate is green, and in a pty a drag selects, a drag
   past the bottom scrolls, a double-click selects a word, a triple-click
   a line, a plain click drops a selection, and a border still drags.

Left out, deliberately: the X11 primary selection (emi's clipboard is OSC 52
and a select-to-copy would write it on every drag event); a drag in the
reader (nothing to select; the reader renders, the editor holds the text);
a right or middle button (nothing for them to do).

**Built 2026-10-12, the day it was planned, and approved by Shawn on
2026-10-12.** What the build settled:

- **The anchor is set when the pointer leaves the press cell and dropped
  if it comes back.** So a press that never moves is a click, a drag out
  and back is a click, and the status line never says `SELECT` over an
  empty span - which also matters because `Ctrl-C` over an empty selection
  would copy nothing where it should copy the line. An anchor that was
  already somewhere else, from a `Shift` press or a double-click, is kept
  and extended from, so a drag after a double-click grows from the word's
  start.
- **The click sets the goal column to the click.** `set_cursor` keeps the
  goal at least as far right as the cursor had been, which is right after a
  clamp and wrong after a click: `Down` from a click at column 7 should aim
  at column 7, not at wherever the cursor had been furthest.
- **A text drag goes with the window it focused.** A key between the press
  and the next report can open an overlay, move the focus or close the
  editor; the drag arm checks that the view is still the focused editor and
  drops the drag otherwise, rather than selecting in whatever now has that
  index.
- **The clock is an argument.** `dispatch_mouse` dates the press itself;
  `dispatch_mouse_at` takes the time, so a test can make two presses a
  double-click or not. The test helper that presses dates each press ten
  seconds after the last, because two real presses in one test are always
  inside the 400ms interval - which the first run of the tests found.
- **The pty driver's `M:` token counts cells from zero**, as emi and its
  unit tests do, and adds the one SGR 1006 wants.
- Checked in the pty, with the driver: a drag across two lines and `SELECT`
  in the status line; a double-click on `second` and the seven marked
  cells; a triple-click and `Ctrl-X` taking `second.word here` out whole
  with `copied selection (1 line(s))`; a drag to the row below the pane
  three times over a forty-line file, scrolling it to line 13; `Shift-Right`
  three times, a plain click dropping the selection, and a `Shift` press
  extending from the click; `Alt-V` and a press on the border at column 30
  dragged to 15. The unit tests: 552, from 545.
- **Found in the docs on the way**: README's config example still said `z`
  toggles wrap, a vim key milestone 9 removed. It says `Alt-W`.

### Milestone 11 - The help is a window, and the browser leaves Ctrl-B

**Started 2026-10-12**, from Shawn, on using the binary with milestone 10
in it: "the shortcuts/help screen (CTRL-?) is a complete mess. It needs to
be a modal thing that pops up centered in the middle of the screen as its
own window. Fix that. Also the 'Browse' hotkey conflicts with herdr's prefix
key - let's find some other way to do that. Maybe we need an ALT-based menu
system for this app." Offered four ways to take the second half, he chose
the browser on `Alt-B` now and an Alt menu bar as the next milestone;
offered the modal as a bordered box centered on the screen, titled, sized
to its text, scrolling when the terminal is short, closed by `Esc` or
`Ctrl-?`, he took it as described.

What was wrong: the help was the key tables painted as plain rows from the
top of the focused window, full width, no border, a title row that read
`Help  (Esc closes, arrows and PgUp/PgDn scroll)`, and the document showing
through under the last line. It was the stats overlay's painter with a
longer text.

1. The modal. `ui::help_box(screen, text)` is the geometry: a box centered
   in the whole screen, tab bar included, as wide as the longest line plus
   a column of padding each side and the border, cut to the screen less a
   two-column margin and to 84 columns; as tall as the text plus the border,
   cut to the screen less a row above and below. `ui::paint_help` takes that
   box: clears it, draws a single-line border with the title `Help` set into
   the top edge, the text from `scroll` inside the padding, and a hint in
   the bottom edge - `Esc closes` when it all fits, `arrows and PgUp/PgDn
   scroll · Esc closes` when it does not. The border takes the theme's
   `OutlineItem` style (the accent), the title `StatusLine`; no new theme
   slot, since the three palettes are positional and a slot is a change in
   every one.
   `App::help_rows` records the rows the box shows, set before `draw` the
   way every overlay's geometry is precomputed, so `dispatch_help` clamps
   the scroll to the last page rather than to the last line.
   `image_placements` skips every window while the help is open, not only
   the focused one: the box spans windows, and a picture draws above text.
   `Ctrl-?` (and `Ctrl-/`, `Ctrl-7`) with the help open closes it.
   Two goldens: `help.80x24`, which fits, and `help.60x16`, which scrolls.
2. The browser on `Alt-B`. `Ctrl-B` is the prefix of herdr, the multiplexer
   Shawn runs emi under, so it never reaches emi there. One arm moves from
   the `Ctrl` match to the `Alt` match in `global_chord`; the command
   table, `KEYS_HELP`, MANUAL, README and the rebinding test follow. `Ctrl-B`
   does nothing afterwards, as a key the multiplexer will eat should not.
3. Docs: MANUAL's help and browser rows, README, HANDOFF, this file.
4. **Done when:** the gate is green, and in a pty the help opens as a box
   in the middle of a 100x30 screen and scrolls in a 60x16 one, `Ctrl-?`
   closes it, and `Alt-B` opens the browser.
5. **Added 2026-10-12 after Shawn saw the window:** "Clean up the formatting
   and arrangement of the help screen, it's still messy and written more
   as paragraphs of text rather than as a clean reference. Window itself
   looks good, though. Your idea of adding tabs for each of the types of
   hotkeys makes sense." So: the help is pages - Everywhere, Reading,
   Editing, Commands - with a tab strip under the title, `Left`/`Right`
   (and `Tab`/`Shift-Tab`) switching, the scroll per page. Each page is
   rows of one key (or a few that do one thing) in a column, and what it
   does in the next, the key column padded to the page's widest key so the
   two line up. One row, one meaning; no prose, no `;`-joined lists. The
   Commands page is generated from the command table - every command with
   no chord, `:name` and its description - so a command added there is in
   the help without anyone remembering. `--help` prints the same pages as
   text, one heading per page, the same columns. `KEYS_HELP` the constant
   becomes `keys_help()` the function and `HELP_PAGES` the data; the test
   that holds the table to the help holds it to the function.

**Built 2026-10-12, the day it was asked for, and approved by Shawn on
2026-10-12.** What the build settled:

- **The box borrows two theme roles rather than adding one.** The border
  and the hint are `OutlineItem`, the accent colour in every palette; the
  title is `StatusLine`. A new slot would be a line in `SLOTS` and in all
  three palettes, for one window.
- **The scroll clamps to the last page**, through `App::help_rows`, which
  the frame sets from `help_box` before drawing. Before a first frame it is
  zero and the clamp is the last line, which is what the older test expects
  and what no one will see.
- **No picture under the help**, in any window. The other overlays only
  blank the focused window's pictures; the help spans windows.
- **`Ctrl-B` now does nothing.** Not rebound to anything else: a key the
  multiplexer takes should not have a second meaning that appears only
  outside it.
- Three goldens: `help.80x24` (the tables do not fit; the bottom edge says
  how to scroll), `help.80x24.s10` (scrolled) and `help.100x40` (they fit;
  the edge says only `Esc closes`), each over a document so the box is
  seen covering it.
- Checked in the pty: the box centered in 100x30 with the hint in its
  bottom edge; 60x16 scrolled to the end with `End`; `Ctrl-?` twice leaving
  the document; `Alt-B` opening the browser.
- **Task 5, the same day.** The pages are `HELP_PAGES`, three by hand,
  and the Commands page from `Command::table()`: every spec with no chord,
  as `:name` and its description, after four alias rows (`:w`, `:wall`,
  `:q`, `:q!`); `save-all` is skipped because `:wall` is its row. The
  test that held the table to the help now also holds every chordless
  command to the Commands page. `ui::HelpPage` carries a page and lays
  its columns out (`lines()`), so `--help` and the window print the same
  text. **One box for every page**: `help_box` takes the widest row and
  the longest page over all four, so turning a page moves nothing; the
  shorter pages end in blank rows, which is the price. `Left`/`Right` and
  `Tab`/`Shift-Tab` turn the pages, wrapping, each from its top. Three
  goldens replace the three: `help.80x24` (Everywhere), `help.commands`
  at 60x16 scrolled, `help.editing` at 100x40. Checked in the pty: the
  Editing page at 100x30, the Commands page at 60x16 scrolled with `End`.

### Milestone 12 - Less, and a frame on everything

**Started 2026-10-12**, from Shawn after milestone 11: "the command pallet
seems like a lot of overhead for nothing. get rid of it and make those
features hotkeys instead. also the 'problems' feature is unnecessary bloat,
kill that too. And put a window border around all windows - the outline
window, the file browsing window, and the editor window itself. the outline
window should be on the right side and always showing by default (with the
hotkey toggling)." Four asks; the menu bar planned as milestone 12 moves to
13 and waits behind them.

The reading of the second ask that this milestone takes: the problems list
is where spelling lives - milestone 8 put misspellings in it and nowhere
else - so spelling goes with the list, and `spell`, `spell_command` and the
words file with it. Spelling shown some other way, inline say, would be a
new feature, and nothing here asks for one. Said plainly in the handoff so
Shawn can say otherwise.

1. The palette goes. `PaletteState`, `open_palette`, `refresh_palette`,
   `palette_move`, `close_palette`, `palette_command`, `dispatch_palette`,
   `ui::paint_palette`, the `palette` command, `F1`/`Ctrl-P`, five goldens,
   the palette tests. `F1` becomes a second chord for the help, where
   every terminal program puts it; `Ctrl-P` means nothing. The `:` line
   stays: it is one row and the long tail of commands lives there.
2. The problems list goes, and spelling with it. `core::diag`,
   `core::spell`, `Diagnostic`, `Buffer::diagnostics`,
   `rebuild_diagnostics`, `diag_open`, `diag_selection`, `Ctrl-D`, the
   `diagnostics` command, `ui::paint_diagnostics`, two goldens, the corpus
   stages, `spell` and `spell_command` in the config (an old config file
   naming them is an error, as any unknown key is; CONFIG_EXAMPLES loses
   them), the words file. `Role::Diagnostic` stays: an embed that cannot be
   read is still painted as `[message]` in it. The broken-link pass was in
   `diag.rs` and goes; following a link still says when the file is
   missing, which is the moment it matters.
3. What the palette reached gets a key. One meaning per key, none of the
   six `Alt` letters the menu bar will want (`F E V G W H`), nothing a
   terminal cannot send:

   | Key | Was | Does |
   | --- | --- | --- |
   | `F1` | palette | help, with `Ctrl-?` |
   | `F4` | `:stats` | reading statistics |
   | `F7`, `F8` | `:export-html`, `:export-pdf` | export |
   | `F9` | `:save-session` | save the session |
   | `Ctrl-C` in the reader | `:copy-plain` | copy the rendered view as text |
   | `Alt-C` | `:copy-source` | copy the raw source |
   | `Alt-T` | `:theme-*` | the next theme: default, light, minimal, round again |
   | `Alt-J` | `:footnote-jump` | between a footnote and its definition |
   | `Alt-O` | `:keep-only` | close every other window |
   | `Alt-=`, `Alt--` | `:taller`, `:shorter` | the window's height |
   | `Alt-.`, `Alt-,` | `:wider`, `:narrower` | its width |
   | `Alt-0` | `:equalize` | every window the same size |

   `:copy ansi`, `:wall`, `:q!`, `:clear-session` and the three named
   themes stay on the `:` line only: a key each would be keys for things
   done once a month. `theme-next` is a new command so `Alt-T` is
   rebindable like everything else.
4. The outline on the right, open from the start. A `outline` config key,
   `true` by default, sets `outline_open` at startup; the panel takes the
   right edge and the window tree what is left. Since it is always there,
   the arrows cannot be its while a document is being read: the panel is
   **a window in the focus cycle** - `F6`/`Shift-F6` reach it, `Up`/`Down`
   and `Enter` work in it when focused, `Esc` returns the focus to the
   document, and a click on an entry jumps. `Ctrl-T` shows and hides it;
   hiding it while it is focused focuses the document. The selection
   follows the document's scroll as it does now.
5. A frame on every window. Each pane is drawn inside a single-line box:
   the file name in the top edge (with `[+]` when modified), the status
   text - `Ln`, `%`, `wrap`, `EDIT`/`SELECT` - in the bottom edge, the
   focused window's box in a new `BorderFocus` theme role and the others
   in `Border`. The content is the pane less one cell each side;
   `content_rect` is the one function that knows it, and the painter, the
   mouse, the scroll heights and the overlays all go through it. The
   side-by-side gap column goes - the two boxes' edges separate the
   panes - and the drag handle is the right-hand pane's left edge. Stacked
   panes meet edge to edge. The outline panel is a box titled `Outline`;
   every overlay that is a list - the browser, the picker, the links, the
   cross-file search, the replace list, the statistics - is a box over the
   focused pane with its title in the top edge, through one `paint_box`,
   the way the help already is. A pane under three cells in either
   direction draws only what fits of its box.
   Nearly every golden moves. Regenerate, then **read the diff**.
6. Docs: MANUAL (the palette and problems sections go; the key tables,
   the mouse, the outline, configuration), README, CONFIG_EXAMPLES, the
   help pages, this file's feature list, HANDOFF.
7. **Done when:** the gate is green; `cargo tree` shows no crate that only
   the palette or the diagnostics used; and in a pty every window is boxed,
   the outline is on the right at startup and `Ctrl-T` hides it, `F6`
   reaches it and `Enter` jumps, `F1` opens the help, `F4` the statistics,
   `Alt-T` turns the theme, `Alt-B` the browser in a box, and a side-by-side
   split drags at the shared edge.

**Built 2026-10-12, the day it was asked for, and approved by Shawn on
2026-10-12.** Six commits, one a task, plus a defect found on the way. What
the build settled:

- **Spelling went with the problems list**, as the plan said it would, and
  the handoff says so where Shawn will read it. `Role::Diagnostic` stayed
  for the one thing still painted in it, an embed that cannot be read.
- **`:q` with unsaved changes used to quit.** `Command::Quit` called
  `request_quit`, which raises the prompt and answers no, and returned
  `Outcome::Quit` regardless, so the loop broke with the prompt on screen
  for no one. `Ctrl-Q` read the answer; the colon line and the palette did
  not. Found by the test that moved from the palette to the colon line;
  fixed in its own commit, `01cf84b`.
- **`freshen_all` is what `rebuild_diagnostics` was without the
  diagnostics**: the four callers still wanted every buffer rendered.
- **The chords run the command table** (`chord(app, Command::X)`), not a
  second copy of each action, so a rebinding and the `:` line and the key
  cannot drift.
- **`theme-next` cycles by the config's theme**, so `Alt-T` after
  `--theme light` goes to minimal, which is what the status line said it
  would.
- **The outline needed a focus model** the moment it was always on screen:
  `outline_focused`, the last stop in `focus_window`'s cycle, with `Enter`
  and `Esc` giving the keys back and `Ctrl-T` dropping focus with the
  panel. The panel marks `current_heading()` - the last heading at or
  above the top of the window - while the keys are the document's, and
  starts there when `F6` enters it. It is no longer an overlay, so the
  mouse works while it is open, and a click on an entry jumps.
- **`ui::inner` is the frame's thickness**, and nothing else knows it.
  `paint_box` returns it. The side-by-side gap column went: the two boxes'
  edges separate the panes, and the drag handle is the right-hand pane's
  left edge, which `Window::layout` still reports as a border rect so the
  mouse code did not change shape.
- **The status moved into the bottom edge and the name into the top.**
  `status_text` and `edit_status_text` are the texts; `pane_title` the
  name with `[+]`. A one-row box is a bottom edge, which is what the
  editor goldens paint under their content.
- **`BorderFocus` is a new theme slot**, the accent in both coloured
  palettes and bold in the minimal one. The focused box's title is
  `StatusLine`, as the help's is.
- **The tests speak in content columns.** The mouse tests' panes are
  outer rects whose boxes leave the old content rects inside, and the
  press, drag and release helpers add the box's column.
- 28 goldens moved: every box, every edge, every overlay; read one by one.
  523 unit tests, 31 golden functions over 108 snapshots, 4 manual checks.
- Checked in the pty: every window boxed at startup with the outline on
  the right; `F6`, `Down`, `Down`, `Enter` jumping to the third heading;
  `Ctrl-T` hiding the panel; `Alt-V` and `Alt-B` giving a boxed browser
  beside a boxed document; the editor with a selection and `SELECT` in
  the bottom edge; the outline's box lit by `F6`.

### Milestone 13 - An Alt menu bar

**Chosen by Shawn on 2026-10-12** with milestone 11, "maybe we need an
ALT-based menu system for this app", and **started 2026-10-12** once
milestones 10-12 were approved. Two questions settled with him first, both
by the recommended answer: the menus win their `Alt` letters, so the three
commands on them move (`Alt-F` frontmatter to `Alt-M`, `Alt-V` split-right
to `Alt-R`, `Alt-W` wrap to `Alt-Z`; `Alt-S` stays split-below); and the
bar takes a row of its own above the tabs, which `menu = false` in the
config takes back. With the palette gone and every command on a key, the
bar is for finding the keys, not for reaching the commands: every item
shows its key.

1. The bar and the menus. Row 0 is `File  Edit  View  Go  Window  Help`,
   each name with its mnemonic letter underlined; the tab bar moves to row
   1 and the windows below it (`MENU_HEIGHT`, 1 or 0 by the config). A
   menu is a list of command names from the table, in `MENUS` in `app.rs`,
   so an item is `spec.description` and `spec.keys` and the manual test
   can hold every item to the table:
   - File: picker, browser, save, save-all, export-html, export-pdf,
     save-session, clear-session, quit.
   - Edit: edit, undo, redo, cut, copy, paste, select-all, delete-line,
     search, find-next, find-previous, replace.
   - View: toggle-wrap, toggle-frontmatter, outline, links, stats,
     image-path, theme-next.
   - Go: next-heading, previous-heading, footnote-jump, top, bottom,
     next-view, previous-view, cross-file-search.
   - Window: split-below, split-right, close-window, keep-only,
     next-window, previous-window, taller, shorter, wider, narrower,
     equalize.
   - Help: help.
   `App::menu: Option<MenuState { index, selection }>`. `Alt-<letter>`
   opens that menu from anywhere, `F10` (a `menu` command, so rebindable)
   the first; `Left`/`Right` move between menus, `Up`/`Down` (`Home`/`End`)
   within one, `Enter` runs the item through `run_command` and closes,
   `Esc` closes, another `Alt` letter switches. A letter does nothing, as
   nowhere else. A menu is checked first in `dispatch` after the
   confirmations: it is on top of everything.
2. Painting. The bar in `Tab`/`TabActive` with the mnemonic underlined;
   the open menu a `paint_box` dropdown under its name, items as
   `description` padded and `keys` right-aligned, the selection in
   `PickerActive`, clipped to the screen. Painted last, over everything;
   no picture draws while a menu is open. A golden of the bar with the
   File menu open, and one of the bar closed.
3. The mouse: a press on a name opens that menu (or closes it if open),
   on an item runs it, anywhere else closes the menu and is otherwise
   ignored. The tab row is row 1 now; `Frame` learns the bar.
4. The moves: `Alt-M` frontmatter, `Alt-R` split-right, `Alt-Z` wrap, in
   the table, the dispatchers (the links list's `Alt-V` follows into a
   split becomes `Alt-R` too), the help pages, the docs, the tests.
5. Docs: MANUAL (the screen, a menu section, every moved key), README,
   CONFIG_EXAMPLES (`menu`), HANDOFF, this file.
6. **Done when:** the gate is green, every menu item names a command the
   table has, and in a pty the bar is row 0, `Alt-F` drops the File menu
   with keys beside the items, `Right` moves to Edit, `Down` and `Enter`
   run an item, `Esc` closes, `F10` opens, `menu = false` loses the row,
   and `Alt-Z` toggles wrap.

**Built 2026-10-12, the day it was settled, and approved by Shawn on
2026-10-12.** What the build settled:

- **The menus are names, the table is the truth.** `MENUS` holds command
  names; `menu_rows` reads the description and key from the table, so a
  renamed key shows in the menu without anyone remembering, and
  `every_menu_item_is_a_command_the_table_has` holds the names.
- **A menu is checked first in `dispatch`** after the confirmations and
  the user's rebindings, and first in `dispatch_mouse_at`: it is on top of
  everything, overlays included, and no picture draws while one is open.
- **`open_menu(i)` toggles**: the letter that opened a menu closes it.
- **The dropdown covers the tab row**, by design: it hangs from the bar.
  `ui::menu_box` is the one arithmetic, used by the frame and carried to
  the mouse in `Frame::menu`.
- **`menu = false` keeps the keys.** The row goes, the dropdown hangs from
  row 0 over the tabs.
- **The tests open without the bar** (`open_one`, `open_app` set
  `config.menu = false`), so the mouse tests' geometry from milestone 7
  stands; the menu tests set it back.
- **The pty driver did not know `F10`**, which typed `F`, `1`, `0`; it
  knows `F9`..`F12` now.
- Checked in the pty: the bar on row 0; `Alt-F` dropping File with the
  keys at the right edge of the rows; `Alt-W` the Window menu with `Down`
  twice; `F10` and five `Right`s and `Enter` opening the help; `menu =
  false` losing the row with `Alt-G` still dropping Go.

### Milestone 14 - The mouse reaches everything

**Chosen by Shawn on 2026-10-12**, the recommended option when asked what
milestone 14 should be, the day milestone 13 was approved. It is the
handoff's mouse items gathered into one milestone: every one is a place the
pointer lands and nothing happens. Nothing else moves. What the mouse does
when this is done: a click on a row in any list overlay selects it and a
second click on the selected row does what `Enter` does there; a click on a
help tab opens that page; a click outside an overlay's box closes it as
`Esc` would; the wheel over an overlay scrolls or moves it; a click below
the last line of the editor puts the cursor at the end of the text; a drag
held past the top or bottom of the editor keeps scrolling while the pointer
stands still; a drag after a double-click grows by words and after a
triple-click by lines.

1. The overlays take clicks. `Frame` gains `overlay: Option<Rect>`, the box
   the open overlay was painted in: the active pane for the five lists (the
   picker, the file search, the replace list, the browser, the links) and
   the stats, `help_box` for the help. `dispatch_mouse_at`'s "an overlay
   swallows everything" arm becomes a routing arm. A press on a list row
   selects it; a press on the row already selected activates it: opens the
   file or the link, enters the directory, jumps to the hit; in the replace
   list it ticks the row, since `Enter` there runs the whole replacement and
   no click should. A press in the replace list also hands the keys to the
   list, as `Enter` from a field does. The row under the pointer comes from
   `ui::list_start(selection, height)`, extracted from `paint_list_overlay`
   so the painter and the click share one arithmetic, as `outline_start`
   already is for the outline. A press outside the overlay's box closes it,
   as a press outside a menu closes the menu; the stats close on any press,
   as on any key. The confirmations and the `:` line keep ignoring the
   mouse: a question needs an answer, and a line of text has no rows.
2. The help takes the mouse. A press on a tab in the strip opens that page
   from its top; the wheel scrolls the page a row per notch, within the
   same bounds as `Up` and `Down`; a press outside the box closes it. Over
   a list overlay the wheel moves the selection a row per notch, stopping
   at the ends rather than wrapping as the arrow keys do, because a wheel
   that jumps from the last row to the first has lost the user.
3. A click below the last line of the editor puts the cursor at the end of
   the last line, where every editor puts it, and the drag that may follow
   starts there. `click_in_editor` stops returning `None` for a row with no
   line under it.
4. A drag held past the edge keeps scrolling. The event loop blocks in
   `event::read`, so a drag scrolls one row per report and a terminal
   reports a drag only while the pointer moves. `Drag::Text` gains the
   pointer's last position while it is above or below the pane; while one
   is held the loop polls with `DRAG_TICK` (60ms) instead of blocking, and
   on each tick re-applies `drag_text` at that position, so the pane rolls
   at about sixteen rows a second until the pointer comes back or the
   button is released. A pointer inside the pane, or a border drag, keeps
   the blocking read.
5. A drag after a double-click grows by words, and after a triple-click by
   lines; milestone 10 left both out as "a refinement that costs state for
   a gesture nobody has asked for", and the state arrives with task 4
   anyway. `Drag::Text` records the unit the press chose. By word, the
   selection runs from the origin word's start to the pointer word's end,
   or from the origin word's end to the pointer word's start when the
   pointer is before the origin; by line, the same with whole lines, the
   newline included as the triple-click already includes it. The pointer
   back inside the origin word or line leaves that word or line selected,
   which is the by-word reading of milestone 10's "dropped if it comes
   back".
6. Docs: MANUAL's mouse section loses "While an overlay is open the mouse
   does nothing at all" and gains the overlay gestures; the help's mouse
   rows if it has any; README's mouse paragraph; this file's feature list;
   HANDOFF.
7. **Done when:** the gate is green, and in a pty a click on a picker row
   selects it and a second click opens the file, a click outside the picker
   closes it, a click on a help tab changes the page, a click below the
   last line of the editor puts the caret at the end of the text, a drag
   held below the pane through a pause scrolls further than one row, and a
   double-click followed by a drag selects whole words.

Left out, deliberately: a right or middle button (still nothing for them to
do); the mouse in a confirmation or on the `:` line; a drag in the reader;
dragging a list overlay's selection (a drag over a list is a slower click).

**Built 2026-10-12, the day it was planned**, in three commits after the
plan's, plus one for a defect found on the way. What the build settled:

- **The drag's origin is where the press landed, not the cursor it left.**
  `click_in_editor` returned the cursor, which after a double-click is the
  word's end, and a by-word drag from there grew from the space after the
  word. It returns the press's own cell now; for one click and for a
  `Shift` click the two are the same cell.
- **A triple-click on the last line of a file without a trailing newline
  selected nothing**, found while writing the by-line drag: the line's end
  was `Cursor::new(line + 1, 0).clamp(text)`, which on the last line is
  column zero of that same line. `edit::line_span` is the one arithmetic
  for a whole line now, the end of the text standing in for the newline
  the last line has not got; its own commit, `b1a600a`.
- **The wheel over an overlay works wherever the pointer is**, over the
  tab row or another window included: the overlay has the keys, so it has
  the wheel. A row per notch, not `WHEEL_STEP`, because a list selection
  is a cursor, not a scroll.
- **A click in the replace list hands the keys to the list** before it
  selects, so the arrow keys after it move the selection rather than
  typing into the find field.
- **`Frame::overlay`** is the box the overlay was painted in, from the same
  values the draw closure used, as `Frame::menu` is for the menu; the
  `Frame` is built once per iteration now, since the drag tick needs it
  too.
- **`DRAG_TICK` is 60ms**, about sixteen rows a second. `Drag::Text`
  carries the pointer only while it is above or below the pane, so a drag
  inside the pane and a border drag keep the blocking read and cost
  nothing.
- **The old by-character expectation moved.** The milestone 10 test said a
  drag after a double-click on `.` reaches `.word h`; it reaches `.word
  here` now, and the test says so.
- Checked in the pty: a click on the picker's second row selecting it and
  a second click opening `b.md`; a click in the other window closing the
  links; `Enter` then a click on an empty row below a two-line file
  reporting `Ln 2/2 | 10/10`; a drag to the row under the pane held
  through a half-second pause scrolling a forty-line file to line 19 with
  `SELECT` where a single report scrolled it one; a double-click on `beta`
  and a drag into `gamma` marking `beta gamma`. The unit tests: 537, from
  527.

### Milestone 15 - Small things

**Started 2026-10-12**, on Shawn's "keep it rolling" after the milestone 14
report, which is taken as that milestone's approval and as leave to pick
the next from the handoff's list without asking. The taste items on that
list - the menu covering or pushing the tabs, a shared edge between boxes,
whether the tab row is wanted at all - are his to call and wait for him.
What is left is small and each item is a thing that does nothing or shows
nothing where it should, so they are one milestone.

1. The help wraps. On a screen narrower than its widest row the help
   window cut every row at its border, so a narrow terminal lost the end
   of each action. `HelpPage::wrapped(width)` lays a page out for a text
   width: the key column padded as before, the action column wrapped at
   what is left and its continuation rows indented under it, so the two
   columns stay two columns. `lines()` is `wrapped` at no width, for
   `--help`. `help_box` sizes the window by the wrapped count at the width
   it has chosen, so a wrapped page is as tall as it needs to be up to the
   screen; `help_last_row` and the painter read the same count, from the
   same width, so `End` reaches the last wrapped row and no further. A
   text width too narrow to hold the key column and ten columns of action
   cuts as before: there is nothing to wrap into.
2. A status message shows while an overlay is open. Every overlay is a
   box, and a box has a bottom edge with nothing in it: the message goes
   there - `Copied: ...` under the links when `Ctrl-C` copies one, `wrote
   ...` under whatever is up when `Ctrl-S` saves behind it. The help's
   bottom edge shows the message in place of its hint while one stands.
   The list painters, the stats and the help take the hint as an argument;
   the frame hands them the message or nothing. It clears on the next key,
   as it does everywhere.
3. The wheel over an open menu moves its highlight, a row per notch,
   stopping at the ends as it does over a list. It did nothing.
4. A drag over a list overlay moves its selection to the row under the
   pointer, so a press that slides down the picker lands where it is
   released; releasing activates nothing, as a release never does. The
   help and the stats ignore a drag.
5. Docs: MANUAL's help paragraph and mouse section, HANDOFF, this file.
6. **Done when:** the gate is green with the help goldens re-blessed where
   the Commands page at 60 columns now wraps, and in a pty the help at 40
   columns shows every action whole over more rows, `Alt-L` then `Ctrl-C`
   shows `Copied: ...` in the links box's bottom edge, the wheel over the
   File menu moves its highlight, and a press on the picker's second row
   dragged to its third leaves the third selected.

Left out, deliberately: wrapping the key column (a key is short by
construction); a message row of its own under an overlay (the edge is
there); the search bar, which is a row and not a box and shows its own
text.

**Built 2026-10-12, the day it was planned**, in one commit after the
plan's plus the docs. What the build settled:

- **The wrap is by the text width the box chose**, and the box is chosen
  before the height: `help_box` picks its width from the widest unwrapped
  row as before, then counts wrapped rows at that width for the height,
  so there is no circularity. `help_last_row` builds the same box from
  `screen_width` and `screen_height` to count the same rows; before the
  first frame those are zero, the width is too narrow to wrap, and the
  count is the unwrapped one, as it always was.
- **Nothing wraps at 60 columns.** The Commands page golden at 60x16
  stood: its widest row fits the 52 columns a 56-wide box shows. The wrap
  shows from about 50 columns down; the pty check was at 40.
- **`HELP_MIN_WRAP` is 10**: below ten columns of action there is nothing
  to wrap into, and the row is cut as before rather than wrapped into a
  column of single words.
- **A press on the selected row still activates on the press**, as a menu
  item does, so a slide has to start on a row that is not selected; the
  done-when was reworded from the first row to the second when the pty
  showed the first opening the file. The alternative, activating on the
  release, would have made every click in every list a press-and-release
  pair and was not worth it for a gesture nobody has asked for.
- **The status goes through every overlay painter as an argument**, not
  through a global: the goldens pass `""` and the frame passes the
  message or nothing. `paint_browser` crossed clippy's seven-argument
  line and carries the same allow the others do.
- Checked in the pty: the help at 40 columns showing `:wall  write every /
  changed file` over two rows with the second under the first's action
  column; `Ctrl-L` then `Ctrl-C` putting `Copied: b.md` in the links
  box's bottom edge; `Alt-F` and two notches down lighting the File
  menu's third row; a press on the picker's second row dragged to its
  third lighting `c.md` with the picker still open. The unit tests: 542,
  from 537.

### Milestone 16 - Less frame

**Started 2026-10-12**, on Shawn's second "keep it rolling", after the
milestone 15 report said the items left on the handoff's list were his
taste calls. Taken as leave to call them by the taste he has shown - less
chrome, in every round of feedback since milestone 9 - and to let him
object to the result rather than answer questions first. Three calls, each
recorded with its reason so he can reverse any one:

- **Two side-by-side boxes share one edge.** `││` between two windows is a
  double line that says nothing twice; one `│` with `┬` above and `┴`
  below is what a frame around two rooms looks like. The stacked case
  keeps two edges: the upper box's bottom edge carries its status and the
  lower's top edge its title, and one row cannot carry both.
- **The tab row shows only when there is something to choose between.**
  With one tab open the row repeats the name already in the box's top
  edge; with two or more it is the one place that lists them.
- **The menu keeps covering the tab row, and the status stays in the
  bottom edge**, as built; neither has drawn a word from Shawn and each
  is the less-chrome reading already.

1. The shared edge. `Window::collect` lays the second pane of a
   side-by-side split one column to the left, over the first pane's right
   edge, so the two boxes draw into one column; the drag handle is that
   column. `place_border` moves the ratio by the same column, so a drag
   still leaves the edge under the pointer. The outline panel overlaps
   the tree's last column the same way. `paint_box` joins its frame onto
   whatever box glyph a cell already holds - `┐` under `┌` is `┬`, `┘`
   under `└` is `┴`, `│` beside a stacked pair's `└` and `┌` is `├` - by
   the union of the glyphs' arms, and lets the focused box's style win
   the shared cells whichever painted last. An overlay clears its cells
   first, so it never joins onto the window under it. Every leaf gains
   nothing or one column; nothing else in the layout moves.
2. The tab row. `App::tab_height()` is one with two or more views and
   zero with one; the frame, the mouse and the tests read it where they
   read `TAB_HEIGHT`. Opening a second file brings the row in and the
   windows move down a row, as a second tab in any editor with this rule
   does; closing back to one takes it away.
3. Docs: MANUAL's screen diagram and the windows and tabs passages;
   README; the goldens that show a split or the outline, re-blessed and
   read; this file's feature list; HANDOFF.
4. **Done when:** the gate is green with the moved goldens read, and in a
   pty a side-by-side split shows one edge between the windows with `┬`
   and `┴` at its ends, the edge is lit for the focused window, a drag on
   it still moves it, the outline shares the tree's edge, a single file
   opens with no tab row and `Ctrl-O` to a second brings it in.

Left out, deliberately: sharing a stacked pair's horizontal edge (the
title and the status would fight for it); dropping the tab row entirely
(with three tabs open, nothing else lists them); a `Window` menu entry per
tab (more chrome, and the row already does it).

**Built 2026-10-12, the day it was planned**, in one commit after the
plan's plus the docs. What the build settled:

- **The join is in `paint_box`, by the arms of the glyphs.** `box_arms`
  reads a light box glyph as a set of up, down, left and right arms;
  `box_glyph` writes one back; `join_frame_cell` draws the union when the
  cell already holds a box glyph and this box's glyph differs or this box
  is not focused. So the layout only has to overlap the rects and every
  meeting of frames comes out right: `┬` and `┴` where two boxes share a
  column, `├` where a stacked pair's corners meet a tall neighbour's
  edge, `┤` on the far side. The focused box's style wins the shared cell
  whichever painted last, and only the box that owns the cell marks its
  role for the goldens.
- **The overlap is one column and nothing else moves.** `side_by_side`
  still returns `(first, second)`; `side_by_side_rects` puts the second
  pane at `first - 1` with `second + 1` columns. The right pane gains one
  content column, which the split golden shows as a reflowed paragraph.
  `place_border` adds one to the pointer's column so the edge lands under
  it.
- **The outline panel overlaps the tree's last column the same way**, in
  the frame, by one line of arithmetic; the panel golden paints the panel
  alone and did not move.
- **`TAB_HEIGHT` stays as the row's height; `App::tab_height()` is that
  or zero.** The mouse reads it where it read the constant, so with one
  tab a press on the top row reaches whatever is there, which is the
  window.
- **One golden moved**, `split.sidebyside.60x10`, and was read: the two
  edges became `┬ │ ┴`, the right pane's prose reflowed one column wider,
  the shared edge carries the focused pane's attribute.
- Checked in the pty: a single file with no tab row, the box under the
  menu bar; `Alt-R` giving `┌─ a.md ─┬─ a.md ─┬─ Outline ─┐` with `┴` on
  the bottom row, the outline sharing the tree's edge; a press on the
  shared edge at column 22 dragged to 12 leaving `┬` at column 12;
  `Ctrl-O`, `Down`, `Enter` opening `b.md` with the tab row arriving above
  the box. The unit tests: 545, from 542.

### Milestone 17 - Hardening

**Started 2026-10-12**, on Shawn's third "keep it rolling", with the
handoff's list empty of features. HANDOFF said a third go-ahead with
nothing new from him should get a short reply, not an invented milestone;
his reaffirmation outranks that note, and this milestone invents nothing:
it adds no feature and moves no pixel. It asks the program the questions
nobody has asked it yet - what does it do under ten thousand random keys,
under ten thousand random clicks, on a file of two hundred thousand lines,
over every markdown file on the machine - and fixes what falls out, each
defect in its own commit.

1. The corpus, again. `EMI_CORPUS` over `~`, `~/.cargo/registry/src` (a
   few thousand READMEs nobody wrote for emi) and `/usr/share/doc`, in
   release. Milestone 8 ran 5040 files; the pile has changed since.
2. Random keys. A test drives `dispatch` with a few hundred random editor
   keys per seed over a few hundred seeds - letters, tabs, wide
   characters, an emoji, the arrows with every modifier, `Home`/`End`,
   the page keys, `Backspace`, `Delete`, `Enter`, `Tab`, `Ctrl-A`,
   `Ctrl-K`, `Ctrl-Z`, `Ctrl-Y` - on a buffer that already holds tabs,
   wide text and empty lines, under `catch_unwind` so a failure names the
   seed and the keys. After every key the cursor is inside the text and
   the anchor, if any, is too; after the run, undo all the way back gives
   the text the file opened with. The keys that reach the disk or the
   clipboard - save, export, cut, copy, paste, quit - are left out: a fuzz
   that writes files is a different test. The RNG is a xorshift in the
   test, since a dependency for forty bits of noise is not worth its
   build.
3. Random clicks. The same over `dispatch_mouse_at`: presses, drags,
   releases and both wheels at random cells of an 80x24 screen against a
   frame with two windows, a border and the outline, while random keys
   open and close the overlays between them. After every event the focus
   is a view that exists, every view's cursor is inside its text, and the
   drag, if any, names a view that exists.
4. A large file. An ignored timing test, run in release like the embed
   timing, builds a two-hundred-thousand-line document of headings, prose
   and code, opens it, lays it out at 100 columns, pages down fifty times,
   enters the editor, types fifty characters at the top and undoes them,
   and prints each phase's time. Anything over a second for a phase a user
   waits on is a defect for this milestone; anything under is recorded.
5. Fix what falls out, one commit each, with a test that would have
   caught it.
6. Docs: HANDOFF's gotchas and testing sections; this file.
7. **Done when:** the gate is green with the new tests in it, the corpus
   over the three roots reports no failure, and the timings are recorded
   here with the machine they were taken on.

Left out, deliberately: a fuzz that writes files or the clipboard; a fuzz
over the pty driver (slow, and the dispatchers are the surface); property
tests for the parser (comrak's, not emi's).

**Built 2026-10-12, the day it was planned**, in one commit after the
plan's plus the docs. What the build found and settled:

- **The corpus is clean**: 118 files under `~`, 2031 under
  `~/.cargo/registry/src`, 603 under `/usr/share/doc`, 2752 in all, no
  failure at any stage, the slowest file 39ms (this repository's embed
  fixture).
- **The key fuzz found one defect on its first seed**: `Shift-Up` then
  `Ctrl-Z` left the anchor on a column the restored line no longer had.
  Reading `restore` and `commit_edit` for it found the same family in a
  second window on the file, whose cursor nobody clamped after an edit in
  the first. `settle_views` now clamps every view of an edited buffer and
  drops an anchor that lands on its cursor; undo and redo drop the
  selection, as every editor does. 150 seeds of 300 keys are clean.
- **The mouse fuzz found three.** A press then `Ctrl-W` left `Drag::Text`
  naming the closed window's index (`close_active` ends the drag). The
  Window menu's `close` on the last window, by mouse, emptied the views
  and the loop went on: `Command::CloseWindow` dropped `close_active`'s
  quit, so `:close-window` and the menu by keyboard had it too, and
  `dispatch_mouse` dropped `run_command`'s, so a mouse could never quit
  through a menu; both report it and the loop stops. And reading
  `close_active` for that found the worst: it dropped a modified buffer's
  edits without a word, on the last window or on the only window of a
  file. The last window now goes through `request_quit`, the quit prompt
  and all; the only window on a modified buffer stays, with `x.md has
  unsaved changes: Ctrl-S saves them, Ctrl-Q quits` in the status. A
  prompt of its own (save and close, close anyway, cancel) was the
  alternative and would be a reasonable ask; refusing is the smaller
  change and loses nothing. 100 seeds of 300 events are clean.
- **The four fixes went in one commit with the fuzzers**, against the
  convention of one commit per defect, because each was made against the
  running fuzz in one working tree and the close fixes share a function;
  the commit message names each. Recorded so the convention is bent
  knowingly and not forgotten.
- **The 220,000-line file**, in release, on an AMD Ryzen AI MAX+ 395:
  open 272ms; layout at 100 columns 131ms; fifty `PgDn` 4µs; entering the
  editor 0.7ms; fifty typed characters 1.41s; fifty undos 1.30s; back to
  the reader 260ms. Nothing a user waits a second on, so nothing is a
  defect by the plan's rule; but **28ms a keystroke** on a file that size
  is the cost of the history's design, which snapshots the whole text
  before every step (`History::push`, capped at `limit` steps) and
  rebuilds the source layout of every window on the buffer
  (`rederive_buffer`). On a 4MB file that is two copies of 4MB and a
  220,000-row layout per keystroke; the cap bounds the memory at `limit`
  copies. A diff-based history would be the fix if a file that size is
  ever edited in emi; nobody has asked, and a note is a reader first.
- **`Ctrl-K` writes the clipboard**, as a cut does, so the key fuzz prints
  an OSC 52 escape into the test output. Harmless, and the line stays in
  the fuzz because deleting lines through wide text is worth more than a
  clean log.
- The gate: 551 unit tests (from 545), 32 golden functions, 4 manual
  checks, three ignored (the corpus, the embed timing, the large file).

### Milestone 18 - Headings that look like headings, lists that sit in

**Asked by Shawn on 2026-10-12**, after using the binary: "one thing that
bothers me is the headings rendering - there's nothing that indicates a
heading relative to other text. and I feel like bulleted lists should be
indented a slight bit." Milestones 16 and 17 were not approved in words
before this arrived; the ask is taken as the next brief and their
approval as still open.

What the reader shows today: a heading is its text alone, in a bold
colour per level, and a list's markers start at the margin. Bold and
colour are all a terminal and its font may not make much of, and the
outline knows the heading's level while the page does not say it.

1. A heading carries its marks. The row is `# Title`, `## Section`,
   `### Sub` - the marks and a space in the heading's own role before the
   text - so the level is on the page and a heading reads as one even
   where bold is faint. The outline's entries, the `![[note#Heading]]`
   sections, the search for `^## ` and the HTML export are from the
   heading's text or the source and do not change; a search hit in a
   heading row lands one span later, which the painter already handles.
2. A top-level list sits two columns in. `LIST_INDENT` (2) is added to the
   indent of a list at depth zero, so `• item`, `1. item` and `☐ task`
   start at column 2 and their text at 4; a nested list hangs under its
   parent's text as it does now, two columns deeper only because its
   parent moved. Inside a blockquote or a callout the two columns come
   after the `> ` or `▌` marker. `Ctx` gains a `list_depth`.
3. The goldens: nearly every one has a heading, and several have a list.
   Regenerate, then **read the diff**: marks on every heading row, two
   columns on every top-level marker, nothing else.
4. Docs: MANUAL's reading section says what a heading and a list look
   like; the screen diagram; this file's feature list; HANDOFF.
5. **Done when:** the gate is green with the goldens re-blessed and read,
   and in a pty `# A` stands over `  • item` with `     • nested` under
   it.

Considered and held back: a rule under level-one and level-two headings,
as setext headings draw them. Marks alone may be enough; if Shawn still
finds a heading hard to spot, the rule is the next step and is one row in
`render_one`'s heading arm.

**Built 2026-10-12, the day it was asked for**, in one commit after the
plan's plus the docs. What the build settled:

- **The marks are a span of their own**, in the heading's role, before the
  text span. The ANSI copy and the screen show them; the plain copy
  (`:copy plain`, `render_out::plain`) skips a span that is nothing but
  marks and a space in a heading role, because the plain copy is the words
  without the markup and the marks are markup. The outline entry, the
  `![[note#Heading]]` match and the HTML export were from the bare text
  and the source already and did not move.
- **The render now looks like the source for a heading**, which one test
  had leaned on: `pane_layout_is_the_render_while_reading...` told the
  render from the source by the absence of `#`, and tells it by the
  absence of `**` now. The copy-plain test's "no `#`" still holds, through
  the skip above.
- **`LIST_INDENT` is 2 and applies at depth zero only**, through
  `Ctx::list_depth`: a nested list hangs under its parent's text as before
  and lands two columns further right only because its parent did. Inside
  a callout or a quote the two columns come after the marker, so `▌   •`.
- **A click on a task box moved two columns**, and so did the test for it;
  the box is at columns 2 and 3 of the content now.
- **63 goldens moved** and were read with a classifier over the diff: 86
  heading-mark lines, 69 indent lines, 153 attribute rows under them, and
  the rest a bullet's text wrapping two columns earlier, the help golden's
  heading marks showing beside the box, and the six level markers `#`
  through `######` in the heading-levels golden. Nothing else.
- Checked in the pty at 60x18: `# A`, `## Second`, `  • item`, `    •
  nested`, `  1. one`, `  ☐ task`, the outline still `A` and `  Second`.
  The unit tests: 551, unchanged in number.

### Milestone 19 - Headings, again: the text stands out, no marks

**Asked by Shawn on 2026-10-12**, on seeing milestone 18: "well, no,
that's not a good solution. I don't want the tags rendered, I want
something like a color or some other way for the heading text to stand
out." The marks go; the list indent, which he did not mention, stays.

Why the headings did not stand out before milestone 18, found by reading
the default theme against its body text: Plain is `cdd6f4`, a near-white
lavender; Heading 2 was `a6adc8`, a grey a shade off it; Heading 3 was
`b4befe`, a lavender a shade off it; Heading 1 was `89b4fa`, a soft blue.
Bold was the only thing left to tell a level-two heading from its
paragraph, and a font that draws bold faintly leaves nothing. Colour was
the right idea and the wrong colours.

1. The marks come out of `render_one`'s heading arm, `is_heading_marks`
   out of `render_out`, and the row tests and goldens of milestone 18 go
   back to the bare text; the list indent and its tests and goldens stay.
2. Every heading, in every theme, is a colour the body never uses, and
   bold; level one is underlined as well. Default (Mocha): levels one and
   two peach `fab387`, three to six yellow `f9e2af`. Light (Latte): one
   and two peach `fe640b`, three to six yellow `df8e1d`. Minimal: one
   white bold underlined, the rest bold, as now. Two warm hues against a
   cool body, both far from it; the level beyond two is the outline's to
   say, and a heading's job on the page is to be seen as one.
3. A theme test holds every theme to it: each heading level's foreground
   differs from Plain's and from every other body role's, every level is
   bold, level one is underlined.
4. Docs: MANUAL's reading paragraph and diagram from milestone 18 are
   rewritten; this file's feature list; HANDOFF.
5. **Done when:** the gate is green, the goldens show no marks and the
   indents, and the ANSI of a heading row in the default theme carries
   `38;2;250;179;135` and, for level one, `4`.

Considered and held back: a rule row under a heading (a row of chrome
Shawn did not ask for), a background band (loud), and the marks in a
dimmer colour (he said no marks).

**Built 2026-10-12, the day it was asked for**, in two commits after the
plan's plus the docs. What the build settled:

- **Peach `fab387` for levels one and two, mauve `cba6f7` below**, in
  the default theme. Yellow was the first thought for the lower levels
  and is `Strong`'s colour, which the new test caught before it shipped:
  a heading must not look like bold prose. Peach is `CodeNumber`'s colour
  inside code blocks, which is not prose. The light theme takes mauve
  `8839ef` and pink `ea76cb`, because its `Strong` is an orange.
- **One hue for levels three to six.** The outline says the level; a
  heading's job on the page is to be seen as a heading, and six hues
  would be a rainbow.
- **`Spec::fg_bold_underlined`** joined the constructors for level one.
- **Three theme tests pinned the old blue** (`89b4fa`): the default-theme
  test, the depth-reduction test and the exported stylesheet's `h1`. Each
  now pins the peach; the stylesheet test pins the light theme's mauve.
- **The ANSI copy test** asserts the heading's `38;2;250;179;135` (or its
  256-colour reduction where the test terminal has no truecolor) and the
  underline before `Title`.
- **59 goldens moved back**: the 86 heading-mark lines of milestone 18 and
  their attribute rows, and the help golden's edge; the list indents and
  their reflow stayed. Read with the same classifier as before.
- Checked in the pty: `A` and `Second` bare on the page with the list two
  columns in. The driver cannot show colour or weight, so the theme test
  and the ANSI test are the evidence; Shawn's terminal is the check that
  matters. The unit tests: 553, from 551.

### Milestone 20 - Menus that say what everyone else's say

**Asked by Shawn on 2026-12-22**: "my biggest issue is the menu system - it
uses ridiculous names for the menu items. should just be open / save / save
as, and other sane things like molly has. Take a look"

The cause: a menu row was the command table's description, a sentence
written for the help, so File read "Fuzzy file picker", "Write this file",
"Leave, asking about unsaved changes". And two of the names he expects had
nothing behind them: emi had no Save As and no New.

1. **Labels.** A menu item carries its own label, one to three words, the
   conventional one where there is one; `…` marks an item that asks for
   something first, as in Molly. The descriptions stay where sentences
   belong, in the help and the manual.
2. **Groups.** A rule between groups of items, joined to the box's edge.
   The keys, the wheel and a click step over it. A menu taller than the
   screen scrolls with its selection.
3. **Save as** (`save-as`, `F12`): a small box with the file's full path in
   it to edit. A bare name lands beside the current file and `~/` is the
   home directory. An existing file is asked about before it is replaced; a
   file open in another tab, a folder or a missing folder is refused with
   the reason, and what was typed stays.
4. **New** (`new`, `Ctrl-N`): an empty file in the editor, called
   `untitled.md` until its first save, which is a Save As. Nothing is
   written before that. Quitting with "save all" asks for its name and
   then quits.
5. Find in files moves from Go to Edit, beside Find and Replace.
6. **Done when:** the gate is green, a test holds every label to being
   short, and the pty shows each menu, a Save As and a New from end to end.

**Built 2026-12-22**, after Shawn saw a mockup of every menu and said "well
done, build as shown and go fast". What the build settled:

- **`MENUS` holds `MenuItem::Run(command, label)` and `MenuItem::Rule`.** A
  test holds every label to three words and sixteen columns.
- **Ticks** in View beside soft wrap, frontmatter and outline when they are
  on, from the mockup; `App::menu_rows` fills them in.
- **`Buffer::named`** is false for a new file until its first save, and
  `save_buffer` opens the Save As box instead of writing. The two other
  places that write a file, ticking a task and replace-all, leave a new
  file edited and unsaved.
- **The Save As box has every key and the mouse**, a user's own bindings
  included: the buffer it names must still be there when it writes.
- **A defect found on the way:** the mouse fuzz of milestone 17 clicks every
  row of the File menu, and its "Save session" and "Clear session" were the
  real ones, so running the tests replaced the session saved on the machine.
  Under test the session is a file of the run's own now.
- The unit tests: 561, from 552; one golden function and four goldens more.

**Added the same day**, asked by Shawn: "let's make it so emi actually opens
when typed by itself on a line. default: new file."

- **`emi` with no file is a new file in the editor** (`App::start_new`),
  where it used to print the usage. A saved session still wins; one whose
  files have all gone gives the new file and names them. `--theme` alone
  does the same.
- **An untouched new file gives its window to the next file opened**, so it
  is not left behind as an empty tab. One with text in it, or in a second
  window, stays.

### Milestone 21 - Title strips, and arrows between windows

**Asked by Shawn on 2026-12-22**, with a screenshot of an empty file beside
the outline: "I do not like the way the windows look - propose something that
looks better, and also a sane keybind for switching panes. F6 as a pane
switcher is random and stupid", then "redo the keybinds if there isn't a sane
one available". He was shown today's look beside two others, one keeping the
borders and one without, and said "B is the winner, roll with that". This
replaces the frame of milestone 12 and the shared edges of milestone 16.

- **A window is a title strip and its text** (`ui::paint_pane`), with a
  margin of two columns and a row that gives way in a small window
  (`ui::pane_inner`). The focused strip is lit and starts with a mark. A
  divider has a column of its own between two windows side by side.
- **One status bar** along the bottom, for the window that has the keys. The
  messages, the search bar, the `:` line and the questions moved there from
  the window's last row, where they covered the text.
- **`Alt` and an arrow** went to the nearest window that way at first (see
  below for what replaced it). `Alt-Shift` and an arrow moves the window's
  edge that way.
  Headings moved to `Ctrl-Up` and `Ctrl-Down` to make room. `F6`, `Alt-=`,
  `Alt--`, `Alt-.` and `Alt-,` are free.
- **The commands follow the keys**: `resize-*` replace `taller`, `shorter`,
  `wider` and `narrower`. A config that names an old one is refused with its
  name.
- **Overlays and menus keep a box**, since they lie over the text; their
  titles moved to the left to match.
- **`install.sh`**, as Olly and Molly have, also asked for that day.
- **`Tab` and `Shift-Tab` go between windows**, settled the same evening on
  the third try. `Alt` and an arrow "is used by other things apart from emi".
  `Ctrl-Left` and `Ctrl-Right` came next, and in his terminal `Ctrl-Right`
  opened the File menu, most likely because it arrives as `Esc f`, the old
  word-forward code, which is also `Alt-F`. So: no window key on an arrow. He chose `Tab` over `Ctrl-P` and `Ctrl-Space`.
  In the editor `Tab` is typed and `Shift-Tab` leaves. File tabs keep
  `Ctrl-PgDn` and `Ctrl-PgUp`. The commands are `next-window` and
  `previous-window` again (`App::step_window`).
- **`Ctrl-Left` and `Ctrl-Right` no longer move by word** ("I don't use that
  anyway"); with `Shift` they still select by word.

### Milestone 22 - The page renders while it is written

Shawn, 2026-12-22: "when I'm editing and typing markdown, it should render in
real time. I just tried to use the heading tags in a new file and when I hit
enter, it didn't render as it would if I loaded a file."

Until now the editor painted the raw source and only the reader rendered.

- [x] `core/live.rs` lays the document out a source line at a time: each line
      as the reader shows it, the cursor's own as typed, in the colors of what
      it renders to. Every source line keeps at least one row.
- [x] A place in the text and a cell on the screen are turned into each other
      in one module, for the caret, clicks, drags and the selection. A click on
      rendered text finds the character it came from.
- [x] Long lines wrap in the editor, and `Up`/`Down` go by screen rows. With
      wrap off it pans, as it did.
- [x] The outline marks and jumps to headings while editing, and follows what
      is typed.
- [x] Up to 4,000 lines the whole page renders on every key, about 4 ms at the
      most. Past that only the cursor's line does until the cursor leaves it:
      a 48,000-line file takes about 80 ms to render whole and under 1 ms a key.
- [x] The corpus run checks the editor on every file, wrapped and not.

### Milestone 23 - A file manager, and panels that swap sides

Shawn, 2026-12-22: "I want a proper file manager panel for the left or right
side. Basically I want the current right (headings) and (future) left file
manager panels to be swappable. SHIFT TAB to move between them." Built from a
mockup approved the same evening.

- [x] `core/tree.rs`: the tree of one folder, and making, renaming, copying,
      moving and deleting what is in it. Nothing writes over a file: a name
      that is taken is refused, and a copy gets one of its own. Deleting is a
      move to the desktop's trash, on whichever disk the file is on.
- [x] `app/panel.rs`: the panel's keys, its menu and the mouse. A file that is
      open goes on being open, with its unsaved changes, when it or a folder
      around it is renamed or moved. One that is deleted gives up its window
      unless it held changes.
- [x] The panel takes the place of the "Browse folders" box, with its key. The
      command is `files`; `browser` still works in a config file.
- [x] `Alt-P` trades the sides and emi remembers, in a state file of its own:
      the config file is the user's and emi never writes it.
- [x] `Tab` and `Shift-Tab` go across the screen as it is laid out, panels
      included. While a panel has the keys the status bar names it.
- [x] Under ninety columns one panel shows at a time, the last one used.
- [x] Files is hidden when emi starts. Shawn, 2026-12-23, after using it:
      "The files panel should be 'off' when the app is opened". `files = true`
      in the config file starts with it.

### Milestone 24 - Four things a day of use turned up

Shawn, 2026-12-22, from a list of what was next: "do 1 through 4".

- [x] `emi plan.md` starts a file that is not there. It opens empty in the
      editor, the first save makes it, and never over one that turned up in
      the meantime. A folder that is not there is still an error.
- [x] Pictures stay drawn while editing. `core/live.rs` gives each its rows
      under the line that names it, on the cursor's line too.
- [x] A picture keeps its shape to within two parts in a hundred. The box was
      rounded up to whole rows, which drew 640 by 480 at 640 by 504; the
      nearest box in shape, up to a seventh narrower, is taken now.
- [x] A review of both milestones for ways to lose a file, and a test for each
      it found: links that move, a deleted file with changes not saved, and a
      started file whose name turned up on disk.
- [x] `Enter` goes on with a list: the same bullet, the next number, an empty
      checkbox. On an empty item it ends the list or steps out of an inner one.

### Milestone 25 - Themes that change when asked

Shawn, 2026-12-23: "themes don't seem to function."

- [x] `Alt-T`, the menu and `:theme-light` change the screen. The loop drew
      with a copy of the theme made at startup, so only the config file and
      `--theme` ever did anything, and the status bar said otherwise.
- [x] `light` paints its own page: on a dark terminal it was dark on dark. Its
      prompt line and its selection can be read.
- [x] `minimal` has no color at all, as it always said. It named white for
      headings and links, which a light terminal and an exported page do not
      show.

## Open items

- Parser: **comrak, settled during Milestone 1.** comrak 0.56.0 with `default-features = false` (the default features drag in a CLI, syntect-onig — a C regex build — and bon; none needed). Its AST has source positions on every node plus alerts/callouts, wiki links and math nodes that later milestones use. ratatui pinned to the 0.29 series for its stable, classic API; the 0.30 rewrite (no_std core, Termina) is a future upgrade item.
- Config format and location: **settled 2026-10-10** - TOML at
  `$XDG_CONFIG_HOME/emi/config.toml` falling back to `~/.config/emi/`, session
  file beside it as `session.toml`. See Milestone 5 for the reasoning and the
  precedence order.
- ~~Still needing human confirmation: the PDF export backend and the v1
  syntax-highlighting language set.~~ **Both settled 2026-10-10,** see
  milestone 6 tasks 6 and 7. Nothing in the plan now waits on a decision.
- ~~Every edit re-renders the buffer, and a buffer with embeds re-reads the
  embedded files from disk each time.~~ **Fixed 2026-10-11** by not
  rendering on an edit at all; see milestone 7 task 2. The embedded files
  are still re-read whenever the render does run, which is once per return
  to the reader rather than once per keystroke. **Measured in milestone 8
  and left alone:** the reads are under one percent of the render.
- ~~Panning a fixed row erased its head instead of revealing its tail.~~
  **Fixed 2026-10-11.** `draw_row` skipped the row's first `x_scroll`
  characters and then painted the rest at the column they already had, so
  `h`/`l` on a wide table blanked the left of each row and left the right of
  it exactly as clipped as before: the pan could hide text but never reach
  any. A row's own column and the screen column are now separate values.
  Found while checking that a code row still pans now that it holds many
  spans rather than one. The same fix lines a visual selection up with the
  text it selects, because `paint_selection` had always subtracted the pan
  and so was highlighting the blanked cells.
- ~~`root` in the config file does not expand `~`.~~ **Fixed 2026-10-11.**
  `load_from` expands a leading `~` or `~/` against `$HOME`, and only that: a
  config file is exactly where someone writes a tilde, and nothing else
  expands one because there is no shell between the file and emi. The
  examples still show an absolute path, which works everywhere, and
  CONFIG_EXAMPLES says `~/notes` does too.
- ~~A tab inside a fenced code block is dropped rather than expanded.~~
  **Fixed 2026-10-11.** The layout expands it to `tab_width` columns where
  document rows become screen rows, with the same flat rule the editor's
  caret uses, so a tab is the same width on both sides of `i`. `tab_width`
  now reaches `Layout::build`. `:copy plain` reads the document rows, not the
  layout, and still carries the tab, which is the better copy.
- ~~Rust is not in the v1 highlighting set.~~ **Settled 2026-10-11:** Shawn
  asked for Rust, shell, JSON, TOML and YAML, so emi highlights eleven
  languages. Rust because emi is written in it and its own documentation was
  reading as plain text; the shell and the three data formats because a
  markdown file that documents a program is mostly made of them. Three
  scanner features came with them, each for one language that could not be
  described without it: a character literal that holds exactly one character
  (Rust's lifetimes share the quote), a line comment that only opens at the
  start of a word (the shell's `${#array}`), and a word before a colon
  reading as a key (YAML is nothing else).
- ~~A `0` followed by a multibyte character panicked the lexer.~~ **Fixed
  2026-10-11.** The radix check sliced the byte after the zero to look for
  `x`, `b` or `o`, and in `0–1` that byte is the middle of an en dash. Found
  by the new corpus test on three copies of one file; every other one of
  5040 markdown files on the machine survived every stage.
- ~~The reader did not bind `G` or `gg`.~~ **Fixed 2026-10-11.** This file,
  `keys.rs` and the README all said the reader bound `G`, and it did not:
  the key lived only in the editor's normal mode, so `G` on a long file in
  the reader did nothing. The vim reader now has `G` for the end and `gg`
  for the top, like less and vim; a `g` followed by any other key, Esc
  included, cancels and swallows it. No counts, because the digits select
  views. Found by driving the binary in a pty with a 2236-line changelog.
- ~~The modeless editor could not type a capital letter.~~ **Fixed
  2026-10-11.** A terminal reports `X` as the letter plus SHIFT, and
  `dispatch_modeless_edit` had an arm, left from an unbuilt shift-selection
  idea, that matched any character with SHIFT and did nothing with it. The
  unit tests feed keys with no modifiers, so they typed capitals fine; the
  pty did not. The arm is gone. The vim insert path never had it.
- ~~`Ctrl-C` then `Ctrl-V` in the modeless editor needed a clipboard
  helper.~~ **Fixed 2026-10-11.** The vim keymap's `p` already fell back to
  the copy emi holds itself; the modeless paste read only the system
  clipboard and said "no clipboard available" in a pty with no helper. It
  now tries the system clipboard first, so a copy made in another program
  is not shadowed by a stale one from inside emi, and falls back to emi's
  own copy.
- ~~The file picker matched the root's own name, and took the leftmost
  alignment.~~ **Fixed 2026-10-11.** Candidates were absolute paths, so a
  letter anywhere in the root let every file match it, and a scratch root
  with a hex name made `brow` list `overview.md` above `browser.md`. The
  picker now matches what it shows, the path under the root, and the
  matcher scores every place the query could start and keeps the best,
  so `browser` beats a `b` in a directory name. The palette shares the
  matcher and only gains from it.
- Links inside embedded content are not collected, so `L` and the broken-link
  diagnostics only see the host document's own links. Deliberate for now: a
  link list that mixes two files' links has no way to say which is which.
- ~~The paragraphs inside one list item run together with no spacer, even in
  a loose list.~~ **Fixed 2026-10-11.** `render_item` now knows whether its
  list is tight: spacing is off for the item's first block either way, and
  in a loose list comes back on for the blocks after it, which are
  paragraphs in their own right. The list loop was already spacing the items
  themselves.
- ~~A wrapped row loses its container marker.~~ **Fixed 2026-10-10.**
  `split_prefix` already repeated a leading whitespace indent on every wrapped
  line; it now counts a blockquote's `> ` and a callout's `▌` as part of that
  prefix, and their width comes off the wrap width. A list bullet deliberately
  does not repeat: a bullet names one item, and repeating it would invent list
  items the document does not contain.
- **Two things the wrap fix walked past, both pre-existing.** Neither is urgent
  and both change rendering everywhere, so they are recorded rather than
  bundled into a fix that was meant to be reviewable:
  - ~~`fill` overstates a line's width by one column.~~ **Fixed 2026-10-10.**
    It read `!line.is_empty()` after pushing the word, where that is always
    true, so the first word on a line was charged for a separator it does not
    have. Every pane now wraps at its real width; five snapshots moved.
  - ~~**Unwrapped prose cannot be panned.**~~ **Fixed 2026-10-11.** `fixed`
    means "this row does not wrap, so it pans"; a code row is that by nature
    and, with wrap off, every row is. The layout now marks them so, and the
    painter and the mouse, which both already read the flag, needed nothing.
    `z` pans.
  - ~~A wrapped list item's continuation rows start at column zero instead of
    hanging under the item's text.~~ **Fixed 2026-10-10.** A marker that opens
    a block - a bullet, an ordered number, a task checkbox, a footnote's
    number - is now drawn once and stood in for by its own width on every row
    after it, both for a soft wrap and for a row the source broke itself. The
    quote and callout markers still repeat verbatim, so a quoted list item
    gets `> ` on every row and the bullet's column only once. Footnotes made
    this a third affected construct and settled the design question: a note
    whose text starts back at the margin reads as a new note.
- **The overlay goldens prove less than they look like they do.** They paint
  onto an empty buffer, which is why three overlays shipped writing only their
  own characters and letting the document show through beside every short
  line. `golden_overlays_cover_the_document_under_them` paints the document
  first. Anything new that draws over a pane needs a golden of that second
  kind, not the first.
- **The golden harness cannot see app-level mistakes at all.** It calls
  `paint` with a layout the test chooses, so it proved the renderer correct
  for five milestones while the program painted raw source in the reader. Live
  checks over a pty are the only cover for the draw loop, and they need a
  driver that reconstructs the screen rather than stripping the escapes and
  printing what is left.
- ~~`--keymap cua` and `--theme catppuccin` were accepted on the command line
  and rejected in the config file.~~ **Fixed 2026-10-11** with a serde alias
  on each variant, so the file takes the same words the flag does. One
  spelling that works in one place and not the other was a trap, and the fix
  was two attributes rather than a second parser.
- Risk callout, flagged not buried: tabs and splits plus two keymaps is an ambitious first build; if the pair proves heavy, splits can follow tabs in a later milestone without changing the rest.
- Remote: `git@github.com:locodarwin/emi.git` (HTTPS in use), **private**, created 2026-10-10 at the end of Milestone 3. `main` tracks `origin/main`; CI (`.github/workflows/test.yml`) runs make build + make test on push.
# emi

A CLI TUI for reading and writing markdown files, in the family of [olly] and
[molly] and named after a human. By default emi renders a markdown file the way
[Ekphos](https://github.com/hanebox/ekphos) does - rich terminal rendering of
headings, emphasis, lists, blockquotes, code, tables and task lists - and a
view/edit toggle drops into the raw source for writing.

**Status: milestone 6 complete - extended rendering.** `emi a.md
b.md` opens several files at once; `emi` on its own reopens the last session.
Reading is the milestone 1 renderer plus the milestone 2 aids (soft wrap `z`,
horizontal pan `h`/`l`, outline `o`, heading jumps `[`/`]`, in-file search `/`,
frontmatter collapse `f`, stats `S`, diagnostics `D`) and the milestone 3
navigation (tabs, Vim-style splits with `Ctrl-W`, file browser `Ctrl-B`, fuzzy
picker `Ctrl-P`, link resolution with `L`, cross-file search `Ctrl-F`, replace
all `R`).

Writing arrived in milestone 4. `i` drops into the source; typing, `Esc`, and
Vim motions and operators (`h j k l`, `w b e`, `d`/`c` plus a motion, `yy`,
`x`) work over it; `v`/`V` select. `u` and `Ctrl-R` undo and redo per buffer.
Saving is explicit - `Ctrl-S`, or `:w` / `:wall` - with a `[+]` marker while a
file holds unsaved edits and a quit that names the files it would discard.
Copy is in-band over OSC 52 (`y` yanks, `p`/`P` paste, `:copy plain|ansi|source`
for the rendered view), and `Space` in the reader ticks a task checkbox and
writes the file.

Both keymaps ship and vim is the default; `emi --keymap=modeless` switches to
the modeless set (`e` or `F2` toggles the editor, `Ctrl-U`/`Ctrl-R` undo and
redo).

Milestone 5 made the behaviour settable. `$XDG_CONFIG_HOME/emi/config.toml`
(falling back to `~/.config/emi/`) holds the keymap, the theme, the wrap
default, the tab width, the browser's start directory and per-mode keybinding
overrides; a flag beats the environment beats the file. Three themes ship -
dark, light and a minimal one that uses weight instead of colour - resolved at
the terminal's colour depth. Every action is a record in one command table, so
the `:` line and the palette (`F1`, or `Ctrl-Shift-P`) reach the same set.
`:save-session` remembers the open files, the window layout and each view's
cursor; `emi` with no arguments puts them back and `:clear-session` forgets
them. [`CONFIG_EXAMPLES.md`](CONFIG_EXAMPLES.md) is the configuration
reference.

Milestone 6 added the rest of the markdown emi reads. `> [!NOTE]`
callouts render with a tinted bar and a title; `$x$` and `$$...$$` render as
styled math, display math on its own fixed rows; footnotes render at the end
of the document and `F` jumps between a reference and its definition; `M`
walks the images and names what each placeholder points at; and `![[note]]`
on a line of its own transcludes that file behind a gutter, with
`![[note#Heading]]` for one section, a depth cap and a cycle guard.

A fenced block whose info string names AutoIt (`au3`), C, C++, C#, Python or
Markdown is syntax highlighted by a lexer built from a table per language.
More languages are a table each. A fence naming anything else keeps the
plain look rather than being lexed by the nearest guess.

`:export-html` writes the document as one standalone HTML file, styles
included and nothing to fetch. `:export-pdf` hands that HTML to the first
converter it finds on `PATH` - weasyprint, a headless chromium, wkhtmltopdf
or pandoc - and keeps the HTML if there is none. `export.pdf_command` in the
config file replaces the probe.

Rendering and the overlays are locked by golden screens in `tests/golden`;
`make test` (fmt check, clippy with `-D warnings`, tests) is green. The
decided feature set and the full plan are in [`ROADMAP.md`](ROADMAP.md);
`HANDOFF.md` is the briefing for the next agent.

Run it with `cargo run -- README.md`, quit with `q`.

[olly]: https://github.com/locodarwin/olly
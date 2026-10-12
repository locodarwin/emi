# emi

**Read and write markdown in your terminal.**

emi renders a markdown file the way it is meant to be read - headings,
emphasis, lists, tables, callouts, math, footnotes, syntax-highlighted code -
and `i` drops you straight into the raw source to edit it. It is a reader
first: what fills the screen is your document, not a frame around it.

[![tests](https://github.com/locodarwin/emi/actions/workflows/test.yml/badge.svg)](https://github.com/locodarwin/emi/actions/workflows/test.yml)

```text
+------------------------------------------------------------------------+
| notes.md                                                               |
|Project notes                                                           |
|                                                                        |
|A paragraph with emphasis, strong, inline code and a link,              |
|and a footnote[1].                                                      |
|                                                                        |
|▌ Tip                                                                   |
|▌ Callouts render with a tinted bar and a title row.                    |
|                                                                        |
|☑ read a file                                                           |
|☐ write one, then export it                                             |
|                                                                        |
|| key | does    |                                                       |
|| --- | ------- |                                                       |
|| o   | outline |                                                       |
|| /   | search  |                                                       |
|                                                                        |
|int main(void) {                                                        |
|    printf("highlighted by a table per language\n");                    |
|    return 0;                                                           |
|}                                                                       |
|                                                                        |
|────────────────────────────────────────────────────────────────────────|
|notes.md  |  Ln 1/24  |  0%  |  wrap                                    |
+------------------------------------------------------------------------+
```

In a real terminal it is in color, in whichever of the three themes you
prefer.

## What's in it

- **Rendering** of headings, emphasis, inline and fenced code, blockquotes,
  tables, task lists, strikethrough, autolinks, frontmatter, `> [!NOTE]`
  callouts, `$x$` math, footnotes and images, drawn inline in a terminal
  that speaks the kitty graphics protocol and as placeholders elsewhere.
- **Syntax highlighting** for AutoIt, C, C++, C#, Markdown, Python, Rust,
  shell, JSON, TOML and YAML, from a table per language. A fence naming
  anything else is left alone rather than lexed by the nearest guess.
- **Wikilinks and transclusion.** `L` follows a link; `![[note]]` on a line of
  its own pulls that file in behind a gutter, and `![[note#Heading]]` pulls in
  one section.
- **Editing** in the raw source, with the Vim motions and operators you would
  reach for, or a modeless keymap if you would not. Undo and redo per file,
  explicit saves.
- **Getting around**: tabs, splits, an outline panel, a fuzzy file picker, a
  file browser, regex search in one file or literal search across all of
  them, and replace-all.
- **Problems**: unclosed fences, ragged tables, broken links and, with
  hunspell or aspell installed, misspelled prose, in one jumpable list.
- **Export** to one standalone HTML file, or to PDF through whichever
  converter your machine already has.
- **Configurable** keymap, theme, wrap, tab width, spelling, pictures and
  keybindings, in one
  TOML file. Sessions remember your files, windows and cursors.

## Install

You need Rust 1.88 or newer (emi is edition 2024 and uses let-chains).

```sh
git clone https://github.com/locodarwin/emi.git
cd emi
cargo install --path .
```

Or build and install with make, which honors `PREFIX` (`/usr/local` by
default):

```sh
make build                       # as yourself
sudo make install                # copies one file; the only step that may need root
```

`make install` only copies the binary and refuses if there is none, so a
`sudo make install` can never leave you with a `target/` owned by root.

## Quick start

```sh
emi notes.md             # open a file
emi a.md b.md c.md       # one tab each
emi                      # reopen the session you last saved
emi --help               # every key and every command
```

`q` quits, `i` starts editing, `:` opens the command line, and `F1` (or
`Ctrl-Shift-P`) opens a palette of every command with its key, for when you
would rather look than remember. [`MANUAL.md`](MANUAL.md) has all of it.

## Reading

| Key | Does |
| --- | --- |
| `j` `k`, arrows, `PgUp` `PgDn`, `Home` `End`, `gg` `G` | scroll |
| `h` `l` | pan code and tables sideways |
| `z` | soft wrap on or off |
| `o` | outline panel |
| `[` `]` | previous or next heading |
| `/` | search this file |
| `L` | follow a link |
| `F` | footnote: reference to definition, and back |
| `M` | reveal the next image's path |
| `f` | collapse or expand the frontmatter |
| `S` | reading stats |
| `D` | problems found in the document |
| `R` | replace across every open file |
| `Space` | tick the first task checkbox in view, and save |
| `i` | edit the source |
| `q` or `Esc` | quit |

The mouse works too: the wheel scrolls whatever the pointer is over, a click
follows a link or ticks a checkbox, a click on a window or a tab focuses it,
and the border between two side-by-side windows can be dragged. `mouse =
false` in the config gives the terminal its own text selection back.

## Tabs, splits and files

| Key | Does |
| --- | --- |
| `Tab` `Shift-Tab` | next or previous tab |
| `1`-`9` | go to that tab |
| `Ctrl-W s` / `Ctrl-W v` | split below / to the right |
| `Ctrl-W w` / `Ctrl-W p` | focus the next / previous window |
| `Ctrl-W q` / `Ctrl-W o` | close this window / keep only this one |
| `Ctrl-W + - < >` / `Ctrl-W =` | resize / equalize |
| `Ctrl-P` | fuzzy file picker |
| `Ctrl-B` | file browser |
| `Ctrl-F` | search every open file |

## Writing

`i`, `a`, `I`, `A`, `O`, `v` and `V` all take you from the reader into the
source at the line you were looking at. `Esc` brings you back.

| Key | Does |
| --- | --- |
| `h j k l`, `0`, `$`, `w b e`, `gg`, `G` | motions, with counts |
| `d` `c` `y` + a motion, `dd` `cc` `yy` | delete, change, yank |
| `x` | delete a character |
| `i a I A o O` | insert |
| `v` `V` | select, by character or by line |
| `p` `P` | paste after or before |
| `u` / `Ctrl-R` | undo / redo |
| `Ctrl-S` | save |

Saving is always something you asked for. A file with unsaved edits wears a
`[+]`, and quitting names every file it would discard before it does.

Prefer arrow keys and `Ctrl-C`? `emi --keymap=modeless` gives you `e` or `F2`
to enter and leave the editor, arrows to move, `Ctrl-U`/`Ctrl-R` to undo and
redo, and `Ctrl-C`/`Ctrl-V` to copy and paste.

## Commands

Type `:` and the name, or pick it out of the palette.

| Command | Does |
| --- | --- |
| `:w` `:wall` | write this file, or every changed file |
| `:q` `:q!` | quit, asking about changes or not |
| `:copy plain\|ansi\|source` | copy the rendered view, or the raw source |
| `:export-html` | write the document as one standalone HTML file |
| `:export-pdf` | convert that HTML to a PDF |
| `:save-session` `:clear-session` | remember or forget these files and windows |
| `:theme-default` `:theme-light` `:theme-minimal` | switch theme for this run |
| `:keymap-vim` `:keymap-modeless` | switch keymap for this run |

Copying goes out over OSC 52, which means your own desktop clipboard even
over ssh - and under tmux with `set-clipboard on`. Pasting is the one thing
emi runs another program for, because no escape sequence can read a clipboard
back.

## Configuration

`$XDG_CONFIG_HOME/emi/config.toml`, or `~/.config/emi/config.toml`. Every key
is optional.

```toml
keymap    = "vim"                # or "modeless"
theme     = "default"            # or "light", or "minimal" (weight, no color)
wrap      = true                 # soft wrap new views; `z` still toggles one
mouse     = true                 # wheel scrolls; click focuses a window
tab_width = 4
root      = "/home/you/notes"    # where the picker and browser start

[export]
pdf_command = "weasyprint {html} {pdf}"   # optional; emi probes for one itself

[keys.normal]
Z = "stats"                      # any key, any command name from the palette
```

A flag beats the environment beats the file. A missing config file is fine; a
wrong one is an error that names the file and the line, because a typo that
silently keeps the default is indistinguishable from not having tried.

[`CONFIG_EXAMPLES.md`](CONFIG_EXAMPLES.md) is the full reference.

## Exporting

`:export-html` writes `notes.html` beside `notes.md` - one file, styles
included, nothing fetched from anywhere, in whichever theme you are reading
in.

`:export-pdf` hands that HTML to the first converter it finds on your `PATH`:
`weasyprint`, a headless `chromium`, `wkhtmltopdf`, then `pandoc`. With none
of them installed it keeps the HTML and tells you which four it looked for.
Set `export.pdf_command` to choose for yourself.

## Status

All seven milestones are complete: emi reads, writes, is configurable,
exports, works with the mouse, stays responsive on large files, handles wide
characters, and hands the terminal back however it leaves.

[`MANUAL.md`](MANUAL.md) describes every key and command, and a test fails if
a command in emi's table is missing from it.

[`ROADMAP.md`](ROADMAP.md) has the whole plan, including what emi has
deliberately decided not to do. [`HANDOFF.md`](HANDOFF.md) is the briefing a
new contributor - or a new agent - should read first.

## Development

```sh
make test     # cargo fmt --check, clippy with -D warnings, then the tests
```

Rendering and every overlay are locked by golden-screen tests: each fixture
is painted at four terminal sizes and compared against a snapshot of the
characters *and* of the semantic role behind every cell, so a style change
shows up as a diff too. Regenerate them with `EMI_UPDATE_GOLDEN=1 cargo test
--test golden`, and read the diff before you commit it.

## About

Named after a human, and a sibling to [olly] and [molly]. The rendering takes
its lead from [Ekphos](https://github.com/hanebox/ekphos).

MIT licensed. See [LICENSE](LICENSE).

[olly]: https://github.com/locodarwin/olly
[molly]: https://github.com/locodarwin/molly

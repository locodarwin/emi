# emi

**Read and write markdown in your terminal.**

emi renders a markdown file the way it is meant to be read - headings,
emphasis, lists, tables, callouts, math, footnotes, syntax-highlighted code -
and goes on rendering while you edit it: only the line you are typing shows
its markdown. It is a reader first: what fills the screen is your document,
not a frame around it.

[![tests](https://github.com/locodarwin/emi/actions/workflows/test.yml/badge.svg)](https://github.com/locodarwin/emi/actions/workflows/test.yml)

```text
+------------------------------------------------------------------------+
|▌ notes.md                                                              |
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
|| key    | does    |                                                    |
|| ------ | ------- |                                                    |
|| Ctrl-T | outline |                                                    |
|| Ctrl-F | search  |                                                    |
|                                                                        |
|int main(void) {                                                        |
|    printf("highlighted by a table per language\n");                    |
|    return 0;                                                           |
|}                                                                       |
|                                                                        |
|────────────────────────────────────────────────────────────────────────|
| READ  notes.md                             wrap    Ln 1 of 24    Top   |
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
- **Wikilinks and transclusion.** `Ctrl-L` lists the links to follow; `![[note]]` on a line of
  its own pulls that file in behind a gutter, and `![[note#Heading]]` pulls in
  one section.
- **Editing** with the page rendered around you, live: press `Enter` after
  `# Title` and it is a heading. The keys are the ones every editor has: arrows,
  `Shift` to select, `Ctrl-C`/`X`/`V`, `Ctrl-Z`. No modes. Undo and redo per
  file, explicit saves.
- **Getting around**: tabs, splits with `Tab` to move between them, an
  outline on the right, a fuzzy file picker, a file browser, regex search in
  one file or literal search across all of them, and replace-all.
- **Export** to one standalone HTML file, or to PDF through whichever
  converter your machine already has.
- **Configurable** theme, wrap, tab width, outline, pictures and
  keybindings, in one TOML file. Sessions remember your files, windows and cursors.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/locodarwin/emi/main/install.sh | sh
```

It downloads the source, compiles it, installs `emi` to `~/.local/bin` and puts
that directory on your `PATH` if it isn't there already. It needs a C compiler
and never runs `sudo`; if your machine has no Rust, or an older one, it uses a
temporary copy and removes it afterwards. Run it again to update. To remove
emi, delete `~/.local/bin/emi`.

### From a clone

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
emi                      # a new file, or the session you last saved
emi --help               # every key and every command
```

`Ctrl-Q` quits, `Enter` starts editing, `Esc` comes back, the menu bar on the
top row shows every command with its key (`Alt` and a menu's letter, or
`F10`), and `F1` or `Ctrl-?` opens the help, every key on four pages. There are
no modes and no letter shortcuts: the cursor keys, the function keys and the
usual chords. [`MANUAL.md`](MANUAL.md) has all of it.

## Reading

| Key | Does |
| --- | --- |
| arrows, `PgUp` `PgDn`, `Home` `End` | scroll; `Left` `Right` pan code and tables |
| `Ctrl-F` | find; `F3` `Shift-F3` next and previous |
| `Ctrl-T` | hide or show the outline panel, on the right from the start; `Tab` puts the keys in it; `Ctrl-Up` `Ctrl-Down` step through headings |
| `Ctrl-L` | the document's links |
| `Ctrl-R` | replace across every open file |
| `Ctrl-N`, `Ctrl-O`, `Ctrl-S`, `F12` | new file, open, save, save as |
| `Alt-Z` `Alt-M` `Alt-I` | wrap, frontmatter, reveal the next image's path |
| `F10`, `Alt-F`..`Alt-H` | the menus: File Edit View Go Window Help |
| `Space` | tick the first task checkbox in view, and save |
| `Enter` `F2` `Ctrl-E` | edit the file |
| `Ctrl-?` | help: every key and command, in a window of four pages |
| `Ctrl-Q` | quit |

The mouse works too: the wheel scrolls whatever the pointer is over, a click
follows a link or ticks a checkbox, a click on a window or a tab focuses it,
the line between two side-by-side windows can be dragged, a click picks a
row in any list and a page in the help, and in the editor a drag selects
text, a double-click a word and a triple-click a line. `mouse =
false` in the config gives the terminal its own text selection back.

## Tabs, splits and files

| Key | Does |
| --- | --- |
| `Ctrl-PgDn` `Ctrl-PgUp` | next or previous tab |
| `Alt-1`..`Alt-9` | go to that tab |
| `Alt-S` / `Alt-R` | split below / to the right |
| `Tab` / `Shift-Tab` | next / previous window, the outline included; while editing, only `Shift-Tab` |
| `Alt-Shift` + an arrow | move the window's edge that way |
| `Ctrl-W` | close this window |
| `Ctrl-O` | open a file by typing part of its name |
| `Alt-B` | open a file by walking the folders |
| `F4` | reading statistics |
| `F7`, `F8` | export as HTML, as PDF |
| `Alt-T` | the next theme |
| `Ctrl-G` | search every file under the root |

## Writing

`Enter` starts editing at the line you were looking at. `Esc` brings you back.
There is nothing to learn first: type.

The page stays rendered as you go. The line the cursor is on shows its
markdown, `# Title` or `**bold**`, and renders as soon as you leave it, with
`Enter`, an arrow or a click. The outline keeps up with the headings you type.
Long lines wrap to the window.

| Key | Does |
| --- | --- |
| arrows, `Home` `End`, `PgUp` `PgDn` | move; `Ctrl-Home` `Ctrl-End` by file |
| `Shift` + a movement | select |
| `Ctrl-A` | select all |
| `Ctrl-C` `Ctrl-X` `Ctrl-V` | copy, cut, paste (the line, with nothing selected) |
| `Ctrl-K` | delete the line |
| `Ctrl-Z` `Ctrl-Y` | undo, redo |
| `Ctrl-F` | find, moving the cursor; `F3` next |
| `Ctrl-Shift-Left` `Ctrl-Shift-Right` | select by word |
| `Alt-Z` | wrap on or off |
| `Shift-Tab` | go to the previous window |
| `Ctrl-S` | save |

Saving is always something you asked for. A file with unsaved edits wears a
`[+]`, and quitting names every file it would discard before it does.

## Commands

Type `:` and the name; most have a key too, which the help lists.

| Command | Does |
| --- | --- |
| `:w` `:wall` | write this file, or every changed file |
| `:q` `:q!` | quit, asking about changes or not |
| `:copy plain\|ansi\|source` | copy the rendered view, or the raw source |
| `:export-html` | write the document as one standalone HTML file |
| `:export-pdf` | convert that HTML to a PDF |
| `:save-session` `:clear-session` | remember or forget these files and windows |
| `:theme-default` `:theme-light` `:theme-minimal` | switch theme for this run |

Copying goes out over OSC 52, which means your own desktop clipboard even
over ssh - and under tmux with `set-clipboard on`. Pasting is the one thing
emi runs another program for, because no escape sequence can read a clipboard
back.

## Configuration

`$XDG_CONFIG_HOME/emi/config.toml`, or `~/.config/emi/config.toml`. Every key
is optional.

```toml
theme     = "default"            # or "light", or "minimal" (weight, no color)
wrap      = true                 # soft wrap new views; Alt-Z still toggles one
menu      = true                 # the menu bar on the top row
mouse     = true                 # wheel scrolls; click focuses; drag selects in the editor
outline   = true                 # the heading outline is showing at startup
tab_width = 4
root      = "/home/you/notes"    # where the picker and browser start

[export]
pdf_command = "weasyprint {html} {pdf}"   # optional; emi probes for one itself

[keys.reader]
Z = "stats"                      # any key, any command name from the table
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

emi reads, writes and renders as you write, is configurable, exports, works
with the mouse, stays responsive on large files, handles wide characters, and
hands the terminal back however it leaves.

[`MANUAL.md`](MANUAL.md) describes every key and command, and a test fails if
a command in emi's table is missing from it.

[`ROADMAP.md`](ROADMAP.md) has the whole plan, including what emi has
deliberately decided not to do.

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
